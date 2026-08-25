//! Serial port open + macOS/Linux autodetection for the dumper.

use anyhow::{anyhow, bail, Context, Result};
use serialport::{ClearBuffer, SerialPort};
use std::io::{Read, Write};
#[cfg(target_os = "linux")]
use std::path::Path;
use std::time::Duration;

pub const BAUDRATE: u32 = 250_000;
pub const DEFAULT_TIMEOUT_MS: u64 = 10_000;

const DEVICE_NAMES: &[&str] = &["Famicom Dumper/Programmer", "Famicom Dumper/Writer"];

pub struct SerialLink {
    port: Box<dyn SerialPort>,
    pub max_read_packet_size: u16,
    pub max_write_packet_size: u16,
    timeout: Duration,
}

impl SerialLink {
    pub fn open(port_name: Option<&str>) -> Result<Self> {
        let timeout = Duration::from_millis(DEFAULT_TIMEOUT_MS);
        let path = match port_name {
            None | Some("") | Some("auto") => autodetect_port()?,
            Some(p) => p.to_string(),
        };
        println!("Opening serial port: {path}");
        let port = open_named(&path, timeout)?;
        Ok(Self {
            port,
            max_read_packet_size: 1024,
            max_write_packet_size: 1024,
            timeout,
        })
    }

    pub fn set_timeout(&mut self, timeout: Duration) -> Result<()> {
        self.timeout = timeout;
        self.port
            .set_timeout(timeout)
            .context("failed to set serial timeout")?;
        Ok(())
    }

    pub fn timeout(&self) -> Duration {
        self.timeout
    }

    pub fn flush_input(&mut self) {
        let _ = self.port.clear(ClearBuffer::Input);
        let mut buf = [0u8; 256];
        // Drain anything already buffered with a short timeout.
        let old = self.timeout;
        let _ = self.port.set_timeout(Duration::from_millis(20));
        while self.port.read(&mut buf).is_ok() {}
        let _ = self.port.set_timeout(old);
    }

    pub fn send_command(&mut self, command: crate::protocol::Command, data: &[u8]) -> Result<()> {
        let packet = crate::protocol::encode_packet(command, data);
        self.port
            .write_all(&packet)
            .context("failed to write serial packet")?;
        self.port.flush().ok();
        Ok(())
    }

    pub fn recv_command(&mut self) -> Result<(u8, Vec<u8>)> {
        let mut recv_pos = 0usize;
        let mut command = 0u8;
        let mut length = 0usize;
        let mut buffer = Vec::new();
        let mut byte = [0u8; 1];

        loop {
            match self.port.read(&mut byte) {
                Ok(0) => continue,
                Ok(_) => {}
                Err(e) if e.kind() == std::io::ErrorKind::TimedOut => {
                    bail!("Serial read timeout");
                }
                Err(e) => return Err(e).context("serial read failed"),
            }
            let b = byte[0];
            buffer.push(b);
            match recv_pos {
                0 => {
                    if b == crate::protocol::MAGIC {
                        recv_pos = 1;
                    } else {
                        buffer.clear();
                    }
                }
                1 => {
                    command = b;
                    recv_pos = 2;
                }
                2 => {
                    length = b as usize;
                    recv_pos = 3;
                }
                3 => {
                    length |= (b as usize) << 8;
                    recv_pos = 4;
                }
                _ => {
                    if buffer.len() == length + 5 {
                        if crate::protocol::crc8(&buffer) != 0 {
                            bail!("Received data CRC error");
                        }
                        let data = buffer[4..4 + length].to_vec();
                        return Ok((command, data));
                    }
                }
            }
        }
    }
}

fn open_named(path: &str, timeout: Duration) -> Result<Box<dyn SerialPort>> {
    let is_cdc_acm = path.contains("ttyACM") || path.contains("cu.usbmodem");

    let mut builder = serialport::new(path, BAUDRATE).timeout(timeout);
    // USB CDC ACM ignores baud/parity; toggling DTR can also reset some boards.
    // Match the C# client: only configure line settings for non-ACM ports.
    if !is_cdc_acm {
        builder = builder
            .data_bits(serialport::DataBits::Eight)
            .parity(serialport::Parity::None)
            .stop_bits(serialport::StopBits::One)
            .flow_control(serialport::FlowControl::None);
    }

    let mut port = builder
        .open()
        .with_context(|| format!("failed to open serial port {path}"))?;

    if !is_cdc_acm {
        let _ = port.write_data_terminal_ready(false);
        let _ = port.write_request_to_send(false);
    }
    Ok(port)
}

/// Prefer USB serial callout devices; skip Bluetooth / debug-console noise.
pub fn list_candidate_ports() -> Vec<String> {
    let mut ports = Vec::new();

    #[cfg(target_os = "macos")]
    {
        if let Ok(entries) = std::fs::read_dir("/dev") {
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().into_owned();
                if !(name.starts_with("cu.usb")
                    || name.starts_with("cu.wchusbserial")
                    || name.starts_with("cu.SLAB_USB")
                    || name.starts_with("cu.usbserial")
                    || name.starts_with("cu.usbmodem"))
                {
                    continue;
                }
                ports.push(format!("/dev/{name}"));
            }
        }
        ports.sort();
    }

    #[cfg(target_os = "linux")]
    {
        // Prefer USB product name match via sysfs, then fall back to ttyUSB/ttyACM.
        if let Ok(usb_devices) = std::fs::read_dir("/sys/bus/usb/devices") {
            for entry in usb_devices.flatten() {
                let product_path = entry.path().join("product");
                let Ok(product) = std::fs::read_to_string(&product_path) else {
                    continue;
                };
                let product = product.trim();
                if !DEVICE_NAMES.iter().any(|n| *n == product) {
                    continue;
                }
                if let Some(port) = linux_device_to_port(&entry.path()) {
                    ports.push(port);
                }
            }
        }
        if ports.is_empty() {
            if let Ok(entries) = std::fs::read_dir("/dev") {
                for entry in entries.flatten() {
                    let name = entry.file_name().to_string_lossy().into_owned();
                    if name.starts_with("ttyUSB") || name.starts_with("ttyACM") {
                        ports.push(format!("/dev/{name}"));
                    }
                }
            }
            ports.sort();
        }
    }

    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        if let Ok(available) = serialport::available_ports() {
            for p in available {
                ports.push(p.port_name);
            }
        }
    }

    let _ = DEVICE_NAMES; // used on Linux
    ports
}

fn autodetect_port() -> Result<String> {
    let candidates = list_candidate_ports();
    if candidates.is_empty() {
        bail!(
            "Can't autodetect serial port, try --port /dev/cu.usbmodemXXXX (macOS) or /dev/ttyACM0 (Linux)"
        );
    }

    // Probe each candidate with a quick PRG_INIT.
    for path in &candidates {
        println!("Probing {path}...");
        if probe_port(path).is_ok() {
            println!("Autodetected serial port: {path}");
            return Ok(path.clone());
        }
    }

    Err(anyhow!(
        "Found candidate ports {:?} but none responded as a Famicom Dumper. Specify --port manually.",
        candidates
    ))
}

fn probe_port(path: &str) -> Result<()> {
    let timeout = Duration::from_millis(300);
    let mut port = open_named(path, timeout)?;
    let _ = port.clear(ClearBuffer::All);
    let packet = crate::protocol::encode_packet(crate::protocol::Command::PrgInit, &[]);
    port.write_all(&packet)?;
    port.flush().ok();

    // Read until we get STARTED or timeout.
    let mut link = SerialLink {
        port,
        max_read_packet_size: 1024,
        max_write_packet_size: 1024,
        timeout,
    };
    let (cmd, _) = link.recv_command()?;
    if cmd == crate::protocol::Command::Started as u8 {
        Ok(())
    } else {
        bail!("unexpected response {cmd}");
    }
}

#[cfg(target_os = "linux")]
fn linux_device_to_port(device: &Path) -> Option<String> {
    let Ok(subdirs) = std::fs::read_dir(device) else {
        return None;
    };
    for sub in subdirs.flatten() {
        let subpath = sub.path();
        if let Ok(children) = std::fs::read_dir(&subpath) {
            for child in children.flatten() {
                let name = child.file_name().to_string_lossy().into_owned();
                if name.starts_with("tty") && name.len() > 3 {
                    return Some(format!("/dev/{name}"));
                }
            }
        }
        let tty_dir = subpath.join("tty");
        if tty_dir.is_dir() {
            if let Ok(children) = std::fs::read_dir(&tty_dir) {
                for child in children.flatten() {
                    let name = child.file_name().to_string_lossy().into_owned();
                    if name.starts_with("tty") && name.len() > 3 {
                        return Some(format!("/dev/{name}"));
                    }
                }
            }
        }
    }
    None
}

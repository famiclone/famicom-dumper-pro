//! High-level Famicom Dumper connection over the serial protocol.

use crate::protocol::Command;
use crate::serial::SerialLink;
use anyhow::{bail, Context, Result};
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Bus {
    Cpu,
    Ppu,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mirroring {
    Horizontal,
    Vertical,
    OneScreenA,
    OneScreenB,
    FourScreenVram,
    MapperControlled,
    Unknown,
}

impl std::fmt::Display for Mirroring {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Horizontal => write!(f, "Horizontal"),
            Self::Vertical => write!(f, "Vertical"),
            Self::OneScreenA => write!(f, "OneScreenA"),
            Self::OneScreenB => write!(f, "OneScreenB"),
            Self::FourScreenVram => write!(f, "FourScreenVram"),
            Self::MapperControlled => write!(f, "MapperControlled"),
            Self::Unknown => write!(f, "Unknown"),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Version {
    pub major: u16,
    pub minor: u8,
    pub build: u8,
}

impl std::fmt::Display for Version {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}.{}", self.major, self.minor)?;
        if self.build != 0 {
            write!(f, "{}", self.build as char)?;
        }
        Ok(())
    }
}

pub struct FdsBlock {
    pub data: Vec<u8>,
    pub crc_ok: bool,
    #[allow(dead_code)]
    pub end_of_head: bool,
}

pub struct Dumper {
    link: SerialLink,
    pub protocol_version: u8,
    pub firmware_version: Option<Version>,
    pub hardware_version: Option<Version>,
}

#[allow(dead_code)] // flash / FDS write APIs kept for upcoming writers
impl Dumper {
    pub fn open(port: Option<&str>) -> Result<Self> {
        let link = SerialLink::open(port)?;
        Ok(Self {
            link,
            protocol_version: 0,
            firmware_version: None,
            hardware_version: None,
        })
    }

    pub fn max_read_packet_size(&self) -> u16 {
        self.link.max_read_packet_size
    }

    pub fn max_write_packet_size(&self) -> u16 {
        self.link.max_write_packet_size
    }

    pub fn set_timeout_ms(&mut self, ms: u64) -> Result<()> {
        self.link.set_timeout(Duration::from_millis(ms))
    }

    pub fn timeout_ms(&self) -> u64 {
        self.link.timeout().as_millis() as u64
    }

    fn send(&mut self, command: Command, data: &[u8]) -> Result<()> {
        self.link.send_command(command, data)
    }

    fn recv(&mut self) -> Result<(Command, Vec<u8>)> {
        loop {
            let (raw, data) = self.link.recv_command()?;
            if raw == Command::Debug as u8 {
                continue;
            }
            let Some(cmd) = Command::from_u8(raw) else {
                bail!("Unknown command byte from dumper: 0x{raw:02X}");
            };
            return Ok((cmd, data));
        }
    }

    /// Init dumper (flush queued data, check connection).
    pub fn init(&mut self) -> Result<bool> {
        let old = self.timeout_ms();
        self.set_timeout_ms(250)?;
        self.link.flush_input();

        // Drain leftover frames.
        loop {
            match self.link.recv_command() {
                Ok(_) => {}
                Err(_) => break,
            }
        }

        let mut ok = false;
        for _ in 0..300 {
            if self.send(Command::PrgInit, &[]).is_err() {
                continue;
            }
            match self.recv() {
                Ok((Command::Started, data)) => {
                    if !data.is_empty() {
                        self.protocol_version = data[0];
                    }
                    if data.len() >= 3 {
                        // Firmware may advertise up to 65535; keep chunks modest for
                        // reliable macOS CDC transfers (matches historical client default).
                        let advertised = u16::from_le_bytes([data[1], data[2]]);
                        self.link.max_read_packet_size = advertised.clamp(64, 256);
                    }
                    if data.len() >= 5 {
                        let advertised = u16::from_le_bytes([data[3], data[4]]);
                        self.link.max_write_packet_size = advertised.clamp(64, 256);
                    }
                    if data.len() >= 9 {
                        self.firmware_version = Some(Version {
                            major: u16::from_le_bytes([data[5], data[6]]),
                            minor: data[7],
                            build: data[8],
                        });
                    }
                    if data.len() >= 13 {
                        self.hardware_version = Some(Version {
                            major: u16::from_le_bytes([data[9], data[10]]),
                            minor: data[11],
                            build: data[12],
                        });
                    }
                    ok = true;
                    break;
                }
                _ => continue,
            }
        }

        self.set_timeout_ms(old)?;
        Ok(ok)
    }

    pub fn reset(&mut self) -> Result<()> {
        self.send(Command::Reset, &[])?;
        let (cmd, _) = self.recv()?;
        if cmd != Command::ResetAck {
            bail!("Invalid data received: {cmd:?}");
        }
        Ok(())
    }

    pub fn read_cpu_byte(&mut self, address: u16) -> Result<u8> {
        Ok(self.read_cpu(address, 1)?[0])
    }

    /// Single raw CPU read without majority voting (for probing).
    pub fn read_cpu_raw(&mut self, address: u16, length: usize) -> Result<Vec<u8>> {
        self.read_block_raw(Bus::Cpu, address, length)
    }

    pub fn read_cpu(&mut self, address: u16, length: usize) -> Result<Vec<u8>> {
        let start = address as usize;
        let end = start + length; // may be up to 0x10000 for a 32K dump from $8000
        const HIGH: usize = 0xF000;

        if start < HIGH && end > HIGH {
            let before = HIGH - start;
            let mut out = Vec::with_capacity(length);
            out.extend(self.read_cpu_range(address, before)?);
            out.extend(self.read_cpu_high(HIGH as u16, length - before)?);
            return Ok(out);
        }
        if start >= HIGH {
            return self.read_cpu_high(address, length);
        }
        self.read_cpu_range(address, length)
    }

    fn read_cpu_range(&mut self, mut address: u16, mut length: usize) -> Result<Vec<u8>> {
        let mut result = Vec::with_capacity(length);
        while length > 0 {
            let chunk = length.min(self.link.max_read_packet_size as usize);
            result.extend(self.read_block_majority(Bus::Cpu, address, chunk)?);
            address = address.wrapping_add(chunk as u16);
            length -= chunk;
        }
        Ok(result)
    }

    /// Dump $F000+ using whole-page clustering; prefer pages with a sane RESET vector.
    fn read_cpu_high(&mut self, address: u16, length: usize) -> Result<Vec<u8>> {
        let mut out = Vec::with_capacity(length);
        let mut pos = address as usize;
        let end = pos + length;
        while pos < end {
            let page_start = pos & !0xFF;
            let page = self.read_prg_page_clustered(page_start as u16)?;
            let from = pos - page_start;
            let take = (end - pos).min(0x100 - from);
            out.extend_from_slice(&page[from..from + take]);
            pos += take;
        }
        Ok(out)
    }

    fn read_prg_page_clustered(&mut self, page_addr: u16) -> Result<Vec<u8>> {
        const SAMPLES: usize = 21;
        let mut clusters: Vec<(Vec<u8>, usize)> = Vec::new();
        for _ in 0..SAMPLES {
            let sample = self.read_block_raw(Bus::Cpu, page_addr, 0x100)?;
            if let Some((_, n)) = clusters.iter_mut().find(|(v, _)| *v == sample) {
                *n += 1;
            } else {
                clusters.push((sample, 1));
            }
        }
        clusters.sort_by(|a, b| b.1.cmp(&a.1));

        // For the vector page, prefer a candidate with RESET in PRG ROM.
        if page_addr == 0xFF00 {
            let mut best_sane: Option<(Vec<u8>, usize)> = None;
            for (page, n) in &clusters {
                let reset = u16::from_le_bytes([page[0xFC], page[0xFD]]);
                if reset >= 0x8000 {
                    let take = match &best_sane {
                        Some((_, c)) if *c >= *n => false,
                        _ => true,
                    };
                    if take {
                        best_sane = Some((page.clone(), *n));
                    }
                }
            }
            if let Some((page, n)) = best_sane {
                let reset = u16::from_le_bytes([page[0xFC], page[0xFD]]);
                let nmi = u16::from_le_bytes([page[0xFA], page[0xFB]]);
                let irq = u16::from_le_bytes([page[0xFE], page[0xFF]]);
                eprintln!(
                    "  [vector page] chose sane candidate ({n}/{SAMPLES}): NMI=${nmi:04X} RESET=${reset:04X} IRQ=${irq:04X}"
                );
                return Ok(page);
            }
            eprintln!(
                "  [vector page] WARNING: no sample had RESET>=$8000; using plurality"
            );
        }

        Ok(clusters.into_iter().next().map(|(p, _)| p).unwrap())
    }

    fn read_cpu_block(&mut self, address: u16, length: usize) -> Result<Vec<u8>> {
        self.read_block_raw(Bus::Cpu, address, length)
    }

    pub fn write_cpu(&mut self, mut address: u16, data: &[u8]) -> Result<()> {
        let mut pos = 0;
        while pos < data.len() {
            let chunk = (data.len() - pos).min(self.link.max_write_packet_size as usize);
            self.write_cpu_block(address, &data[pos..pos + chunk])?;
            address = address.wrapping_add(chunk as u16);
            pos += chunk;
        }
        Ok(())
    }

    fn write_cpu_block(&mut self, address: u16, data: &[u8]) -> Result<()> {
        let mut buffer = Vec::with_capacity(4 + data.len());
        buffer.push((address & 0xFF) as u8);
        buffer.push((address >> 8) as u8);
        buffer.push((data.len() & 0xFF) as u8);
        buffer.push((data.len() >> 8) as u8);
        buffer.extend_from_slice(data);
        self.send(Command::PrgWriteRequest, &buffer)?;
        let (cmd, _) = self.recv()?;
        if cmd != Command::PrgWriteDone {
            bail!("Invalid data received: {cmd:?}");
        }
        Ok(())
    }

    pub fn read_ppu(&mut self, mut address: u16, mut length: usize) -> Result<Vec<u8>> {
        let mut result = Vec::with_capacity(length);
        while length > 0 {
            let chunk = length.min(self.link.max_read_packet_size as usize);
            result.extend(self.read_block_majority(Bus::Ppu, address, chunk)?);
            address = address.wrapping_add(chunk as u16);
            length -= chunk;
        }
        Ok(result)
    }

    fn read_ppu_block(&mut self, address: u16, length: usize) -> Result<Vec<u8>> {
        self.read_block_raw(Bus::Ppu, address, length)
    }

    /// Read a block several times and keep a per-byte majority.
    /// Whole-block majority is unsafe: a mostly-correct page with one glitch
    /// loses to a fully-wrong but internally-consistent page.
    fn read_block_majority(&mut self, bus: Bus, address: u16, length: usize) -> Result<Vec<u8>> {
        // Fewer samples on normal banks; NROM $FFxx uses clustered page reads instead.
        const SAMPLES: usize = 3;
        let mut samples = Vec::with_capacity(SAMPLES);
        for _ in 0..SAMPLES {
            samples.push(self.read_block_raw(bus, address, length)?);
        }

        let mut out = vec![0u8; length];
        for i in 0..length {
            let mut counts = [0u8; 256];
            for sample in &samples {
                counts[sample[i] as usize] = counts[sample[i] as usize].saturating_add(1);
            }
            out[i] = counts
                .iter()
                .enumerate()
                .max_by_key(|(_, n)| *n)
                .map(|(b, _)| b as u8)
                .unwrap();
        }

        // If samples disagreed a lot, take two more passes.
        let disagree = samples.iter().any(|s| s.as_slice() != out.as_slice());
        if disagree {
            for _ in 0..4 {
                let extra = self.read_block_raw(bus, address, length)?;
                for i in 0..length {
                    let mut counts = [0u8; 256];
                    for sample in samples.iter().chain(std::iter::once(&extra)) {
                        counts[sample[i] as usize] = counts[sample[i] as usize].saturating_add(1);
                    }
                    out[i] = counts
                        .iter()
                        .enumerate()
                        .max_by_key(|(_, n)| *n)
                        .map(|(b, _)| b as u8)
                        .unwrap();
                }
                samples.push(extra);
            }
        }

        Ok(out)
    }

    fn read_block_raw(&mut self, bus: Bus, address: u16, length: usize) -> Result<Vec<u8>> {
        let mut buffer = [0u8; 4];
        buffer[0] = (address & 0xFF) as u8;
        buffer[1] = (address >> 8) as u8;
        buffer[2] = (length & 0xFF) as u8;
        buffer[3] = (length >> 8) as u8;
        let (req, expect) = match bus {
            Bus::Cpu => (Command::PrgReadRequest, Command::PrgReadResult),
            Bus::Ppu => (Command::ChrReadRequest, Command::ChrReadResult),
        };
        self.send(req, &buffer)?;
        let (cmd, data) = self.recv()?;
        if cmd != expect {
            bail!("Invalid data received: {cmd:?}");
        }
        if data.len() != length {
            bail!(
                "{bus:?} read length mismatch at ${address:04X}: expected {length}, got {}",
                data.len()
            );
        }
        Ok(data)
    }

    /// Read interrupt vectors at $FFFA-$FFFF with many small samples.
    /// Large $FFxx page reads often stick to a bad alternate bus image after
    /// dumping neighbouring pages; 6-byte probes stay reliable.
    pub fn read_interrupt_vectors_reliable(&mut self) -> Result<[u8; 6]> {
        const SAMPLES: usize = 61;
        let mut samples = Vec::with_capacity(SAMPLES);
        for _ in 0..SAMPLES {
            samples.push(self.read_block_raw(Bus::Cpu, 0xFFFA, 6)?);
        }

        // Prefer a full sample that already looks sane.
        let mut counts: Vec<(Vec<u8>, usize)> = Vec::new();
        for s in &samples {
            if let Some((_, n)) = counts.iter_mut().find(|(v, _)| *v == *s) {
                *n += 1;
            } else {
                counts.push((s.clone(), 1));
            }
        }
        counts.sort_by(|a, b| b.1.cmp(&a.1));

        let mut best: Option<(Vec<u8>, usize, u8)> = None;
        for (sample, n) in &counts {
            let nmi = u16::from_le_bytes([sample[0], sample[1]]);
            let reset = u16::from_le_bytes([sample[2], sample[3]]);
            let irq = u16::from_le_bytes([sample[4], sample[5]]);
            // Score: all three in PRG space is best; RESET in PRG is required.
            let mut score = 0u8;
            if reset >= 0x8000 {
                score += 2;
            }
            if nmi >= 0x8000 {
                score += 1;
            }
            if irq >= 0x8000 {
                score += 1;
            }
            // Prefer classic NROM entry at $8000 when seen.
            if reset == 0x8000 {
                score += 2;
            }
            let take = match &best {
                None => score > 0,
                Some((_, bn, bscore)) => {
                    score > *bscore || (score == *bscore && *n > *bn)
                }
            };
            if take && score > 0 {
                best = Some((sample.clone(), *n, score));
            }
        }

        let (bytes, n, score) = best.ok_or_else(|| {
            anyhow::anyhow!("no sane interrupt vectors found — reseat cartridge / clean contacts")
        })?;
        let nmi = u16::from_le_bytes([bytes[0], bytes[1]]);
        let reset = u16::from_le_bytes([bytes[2], bytes[3]]);
        let irq = u16::from_le_bytes([bytes[4], bytes[5]]);
        eprintln!(
            "  [vectors] score={score} ({n}/{SAMPLES}): NMI=${nmi:04X} RESET=${reset:04X} IRQ=${irq:04X}"
        );
        let mut out = [0u8; 6];
        out.copy_from_slice(&bytes);
        Ok(out)
    }

    /// Overlay trusted interrupt vectors onto the end of a PRG image.
    pub fn patch_prg_vectors(prg: &mut [u8], vectors: &[u8; 6]) {
        if prg.len() >= 6 {
            let n = prg.len();
            prg[n - 6..].copy_from_slice(vectors);
        }
    }

    pub fn write_ppu(&mut self, mut address: u16, data: &[u8]) -> Result<()> {
        let mut pos = 0;
        while pos < data.len() {
            let chunk = (data.len() - pos).min(self.link.max_write_packet_size as usize);
            self.write_ppu_block(address, &data[pos..pos + chunk])?;
            address = address.wrapping_add(chunk as u16);
            pos += chunk;
        }
        Ok(())
    }

    fn write_ppu_block(&mut self, address: u16, data: &[u8]) -> Result<()> {
        let mut buffer = Vec::with_capacity(4 + data.len());
        buffer.push((address & 0xFF) as u8);
        buffer.push((address >> 8) as u8);
        buffer.push((data.len() & 0xFF) as u8);
        buffer.push((data.len() >> 8) as u8);
        buffer.extend_from_slice(data);
        self.send(Command::ChrWriteRequest, &buffer)?;
        let (cmd, _) = self.recv()?;
        if cmd != Command::ChrWriteDone {
            bail!("Invalid data received: {cmd:?}");
        }
        Ok(())
    }

    pub fn get_mirroring_raw(&mut self) -> Result<Vec<bool>> {
        self.send(Command::MirroringRequest, &[])?;
        let (cmd, data) = self.recv()?;
        if cmd != Command::MirroringResult {
            bail!("Invalid data received: {cmd:?}");
        }
        Ok(data.into_iter().map(|v| v != 0).collect())
    }

    pub fn get_mirroring(&mut self) -> Result<Mirroring> {
        let raw = self.get_mirroring_raw()?;
        if raw.len() == 1 {
            return Ok(if raw[0] {
                Mirroring::Vertical
            } else {
                Mirroring::Horizontal
            });
        }
        if raw.len() == 4 {
            let key = format!(
                "{}{}{}{}",
                raw[0] as u8, raw[1] as u8, raw[2] as u8, raw[3] as u8
            );
            return Ok(match key.as_str() {
                "0011" => Mirroring::Horizontal,
                "0101" => Mirroring::Vertical,
                "0000" => Mirroring::OneScreenA,
                "1111" => Mirroring::OneScreenB,
                _ => Mirroring::Unknown,
            });
        }
        Ok(Mirroring::Unknown)
    }

    pub fn set_coolboy_gpio_mode(&mut self, enabled: bool) -> Result<()> {
        if self.protocol_version < 4 {
            if enabled {
                bail!("Dumper firmware version is too old");
            }
            return Ok(());
        }
        if let Some(hw) = &self.hardware_version {
            if hw.major < 3 && enabled {
                bail!("Not supported by this dumper hardware");
            }
        } else if enabled {
            bail!("Not supported by this dumper hardware");
        }
        self.send(Command::CoolboyGpioMode, &[u8::from(enabled)])?;
        let (cmd, _) = self.recv()?;
        if cmd != Command::SetValueDone {
            bail!("Invalid data received: {cmd:?}");
        }
        Ok(())
    }

    pub fn erase_flash_sector(&mut self) -> Result<()> {
        self.send(Command::FlashEraseSectorRequest, &[])?;
        let (cmd, data) = self.recv()?;
        match cmd {
            Command::PrgWriteDone => Ok(()),
            Command::FlashEraseError => {
                bail!("Flash erase error (0x{:02X})", data.first().copied().unwrap_or(0))
            }
            Command::FlashEraseTimeout => bail!("Flash erase timeout"),
            other => bail!("Invalid data received: {other:?}"),
        }
    }

    pub fn write_flash(&mut self, mut address: u16, data: &[u8]) -> Result<()> {
        let mut pos = 0;
        while pos < data.len() {
            let chunk = (data.len() - pos).min(self.link.max_write_packet_size as usize);
            let slice = &data[pos..pos + chunk];
            if slice.iter().any(|&b| b != 0xFF) {
                self.write_flash_block(address, slice)?;
            }
            address = address.wrapping_add(chunk as u16);
            pos += chunk;
        }
        Ok(())
    }

    fn write_flash_block(&mut self, address: u16, data: &[u8]) -> Result<()> {
        let mut buffer = Vec::with_capacity(4 + data.len());
        buffer.push((address & 0xFF) as u8);
        buffer.push((address >> 8) as u8);
        buffer.push((data.len() & 0xFF) as u8);
        buffer.push((data.len() >> 8) as u8);
        buffer.extend_from_slice(data);
        self.send(Command::FlashWriteRequest, &buffer)?;
        let (cmd, _) = self.recv()?;
        match cmd {
            Command::PrgWriteDone => Ok(()),
            Command::FlashWriteError => bail!("Flash write error"),
            Command::FlashWriteTimeout => bail!("Flash write timeout"),
            other => bail!("Invalid data received: {other:?}"),
        }
    }

    pub fn read_fds_blocks(
        &mut self,
        start_block: u8,
        max_block_count: u8,
    ) -> Result<Vec<FdsBlock>> {
        if self.protocol_version < 3 {
            bail!("Dumper firmware version is too old, update it to read/write FDS cards");
        }
        self.send(Command::FdsReadRequest, &[start_block, max_block_count])?;
        let mut blocks = Vec::new();
        loop {
            let (cmd, data) = self.recv()?;
            match cmd {
                Command::FdsReadResultBlock => {
                    if data.len() < 2 {
                        bail!("Truncated FDS block");
                    }
                    let end_of_head = data[data.len() - 1] != 0;
                    let crc_ok = data[data.len() - 2] != 0;
                    let payload = data[..data.len() - 2].to_vec();
                    blocks.push(FdsBlock {
                        data: payload,
                        crc_ok,
                        end_of_head,
                    });
                }
                Command::FdsReadResultEnd => break,
                Command::FdsNotConnected => bail!("RAM adapter IO error, is it connected?"),
                Command::FdsDiskNotInserted => bail!("Disk card is not set"),
                Command::FdsBatteryLow => {
                    bail!("Battery voltage is low or power supply is not connected")
                }
                Command::FdsTimeout => bail!("FDS read timeout"),
                Command::FdsEndOfHead => bail!("End of head"),
                Command::FdsBlockCrcError => bail!("Block CRC error"),
                other => bail!("Invalid data received: {other:?}"),
            }
        }
        Ok(blocks)
    }

    pub fn write_fds_blocks(&mut self, block_numbers: &[u8], blocks: &[&[u8]]) -> Result<()> {
        if self.protocol_version < 3 {
            bail!("Dumper firmware version is too old, update it to read/write FDS cards");
        }
        if block_numbers.len() != blocks.len() {
            bail!("block_numbers.len() != blocks.len()");
        }
        let total_data: usize = blocks.iter().map(|b| b.len()).sum();
        let mut buffer =
            Vec::with_capacity(1 + blocks.len() + blocks.len() * 2 + total_data);
        buffer.push(blocks.len() as u8);
        buffer.extend_from_slice(block_numbers);
        for block in blocks {
            buffer.push((block.len() & 0xFF) as u8);
            buffer.push((block.len() >> 8) as u8);
        }
        for block in blocks {
            buffer.extend_from_slice(block);
        }
        self.send(Command::FdsWriteRequest, &buffer)?;
        let (cmd, _) = self.recv()?;
        match cmd {
            Command::FdsWriteDone => Ok(()),
            Command::FdsNotConnected => bail!("RAM adapter IO error, is it connected?"),
            Command::FdsDiskNotInserted => bail!("Disk card is not set"),
            Command::FdsDiskWriteProtected => bail!("Disk card is write protected"),
            Command::FdsBatteryLow => {
                bail!("Battery voltage is low or power supply is not connected")
            }
            Command::FdsTimeout => bail!("FDS read timeout"),
            Command::FdsEndOfHead => bail!("End of head"),
            Command::FdsBlockCrcError => bail!("Block CRC error"),
            Command::FdsReadResultEnd => bail!("Unexpected end of data"),
            other => bail!("Invalid data received: {other:?}"),
        }
    }

    pub fn set_maximum_number_of_bytes_in_multi_program(&mut self, page_size: u16) -> Result<()> {
        if self.protocol_version < 3 {
            bail!("Dumper firmware version is too old");
        }
        let buffer = page_size.to_le_bytes();
        self.send(Command::SetFlashBufferSize, &buffer)?;
        let (cmd, _) = self.recv()?;
        if cmd != Command::SetValueDone {
            bail!("Invalid data received: {cmd:?}");
        }
        Ok(())
    }
}

pub fn connect(port: Option<&str>) -> Result<Dumper> {
    connect_with_log(port, &mut |msg| println!("{msg}"))
}

pub fn connect_with_log(
    port: Option<&str>,
    log: &mut dyn FnMut(String),
) -> Result<Dumper> {
    let mut dumper = Dumper::open(port).context("failed to open dumper")?;
    log("Dumper initialization...".into());
    let ok = dumper.init()?;
    if !ok {
        bail!("Can't init dumper");
    }
    log("Dumper initialization OK".into());
    if let Some(hw) = &dumper.hardware_version {
        log(format!("Dumper hardware version: {hw}"));
    }
    if let Some(fw) = &dumper.firmware_version {
        log(format!("Dumper firmware version: {fw}"));
    }
    log(format!(
        "Protocol v{}, max read/write packet: {}/{}",
        dumper.protocol_version,
        dumper.max_read_packet_size(),
        dumper.max_write_packet_size()
    ));
    if dumper.protocol_version >= 4 {
        dumper.set_coolboy_gpio_mode(false)?;
    }
    Ok(dumper)
}

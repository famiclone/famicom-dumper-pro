//! Minimal FDS dump helper (raw block stream → .fds with optional header).

use crate::dumper::Dumper;
use anyhow::{bail, Result};
use std::path::Path;
use std::thread;
use std::time::Duration;

pub fn check_ram_adapter(dumper: &mut Dumper) -> Result<()> {
    dumper.write_cpu(0x4023, &[0x01])?; // enable disk registers
    dumper.write_cpu(0x4026, &[0x00])?;
    dumper.write_cpu(0x4025, &[0b0010_0110])?; // reset
    dumper.write_cpu(0x0000, &[0xFF])?; // prevent open bus
    let ext = dumper.read_cpu_byte(0x4033)?;
    if ext & 0x7F != 0x00 {
        bail!("RAM adapter IO error, is it connected?");
    }
    dumper.write_cpu(0x4026, &[0xFF])?;
    dumper.write_cpu(0x0000, &[0x00])?;
    let ext = dumper.read_cpu_byte(0x4033)?;
    if ext & 0x7F != 0x7F {
        bail!("RAM adapter IO error, is it connected?");
    }
    Ok(())
}

fn wait_disk_inserted(dumper: &mut Dumper, side: usize) -> Result<()> {
    let mut status = dumper.read_cpu_byte(0x4032)?;
    if status & 1 != 0 {
        print!("Please set disk card, side #{side}... ");
        while status & 1 != 0 {
            thread::sleep(Duration::from_millis(100));
            status = dumper.read_cpu_byte(0x4032)?;
        }
        println!("OK");
    }
    Ok(())
}

fn wait_disk_removed(dumper: &mut Dumper) -> Result<()> {
    let mut status = dumper.read_cpu_byte(0x4032)?;
    if status & 1 == 0 {
        print!("Please remove disk card... ");
        while status & 1 == 0 {
            thread::sleep(Duration::from_millis(100));
            status = dumper.read_cpu_byte(0x4032)?;
        }
        println!("OK");
    }
    Ok(())
}

/// Dump FDS sides into a simple .fds file (16-byte header + concatenated side images).
///
/// Side images are rebuilt from firmware block payloads. This matches the common
/// raw-block dump path; full FdsFile container parity with the C# client is WIP.
pub fn dump_fds(
    dumper: &mut Dumper,
    path: &Path,
    sides: u8,
    _dump_hidden: bool,
    use_header: bool,
) -> Result<()> {
    if dumper.protocol_version < 3 {
        bail!("Dumper firmware version is too old, update it to read/write FDS cards");
    }
    check_ram_adapter(dumper)?;

    let old = dumper.timeout_ms();
    dumper.set_timeout_ms(30_000)?;

    let mut side_images: Vec<Vec<u8>> = Vec::new();
    for side in 1..=sides {
        wait_disk_inserted(dumper, side as usize)?;
        println!("Dumping FDS side #{side}...");
        let blocks = dumper.read_fds_blocks(0, u8::MAX)?;
        let mut image = Vec::new();
        for (i, block) in blocks.iter().enumerate() {
            if !block.crc_ok {
                eprintln!("Warning: block #{i} CRC failed");
            }
            image.extend_from_slice(&block.data);
            // Pad each side to 65500 bytes like classic FDS images when possible.
        }
        if image.len() < 65500 {
            image.resize(65500, 0);
        } else if image.len() > 65500 {
            image.truncate(65500);
        }
        side_images.push(image);
        if side < sides {
            wait_disk_removed(dumper)?;
        }
    }

    dumper.set_timeout_ms(old)?;

    print!("Saving to {}... ", path.display());
    let mut out = Vec::new();
    if use_header {
        let mut header = [0u8; 16];
        header[0..4].copy_from_slice(b"FDS\x1A");
        header[4] = sides;
        out.extend_from_slice(&header);
    }
    for side in side_images {
        out.extend_from_slice(&side);
    }
    std::fs::write(path, out)?;
    println!("OK");
    Ok(())
}

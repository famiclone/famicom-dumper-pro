//! iNES / NES 2.0 ROM container writer.

use crate::dumper::Mirroring;
use anyhow::{bail, Result};
use std::fs::File;
use std::io::Write;
use std::path::Path;

pub struct NesRom {
    pub mapper: u16,
    pub submapper: u8,
    pub mirroring: Mirroring,
    pub battery: bool,
    pub prg: Vec<u8>,
    pub chr: Vec<u8>,
    pub prg_ram_size: u32,
    pub prg_nvram_size: u32,
    pub chr_ram_size: u32,
    pub chr_nvram_size: u32,
    pub nes20: bool,
}

impl NesRom {
    pub fn save(&self, path: &Path) -> Result<()> {
        let mut header = [0u8; 16];
        header[0..4].copy_from_slice(b"NES\x1A");

        let prg_banks_16k = (self.prg.len() / 0x4000) as u16;
        let chr_banks_8k = (self.chr.len() / 0x2000) as u16;

        if self.nes20 {
            header[4] = (prg_banks_16k & 0xFF) as u8;
            header[5] = (chr_banks_8k & 0xFF) as u8;
        } else {
            header[4] = prg_banks_16k.min(255) as u8;
            header[5] = chr_banks_8k.min(255) as u8;
        }

        let mut flags6 = ((self.mapper as u8) & 0x0F) << 4;
        match self.mirroring {
            Mirroring::Vertical => flags6 |= 0x01,
            Mirroring::FourScreenVram => flags6 |= 0x08,
            _ => {}
        }
        if self.battery {
            flags6 |= 0x02;
        }
        header[6] = flags6;

        let mut flags7 = (self.mapper as u8) & 0xF0;
        if self.nes20 {
            flags7 |= 0x08; // NES 2.0 identifier
        }
        header[7] = flags7;

        if self.nes20 {
            header[8] = ((self.submapper & 0x0F) << 4) | (((self.mapper >> 8) as u8) & 0x0F);
            header[9] = ((((chr_banks_8k >> 8) as u8) & 0x0F) << 4)
                | (((prg_banks_16k >> 8) as u8) & 0x0F);
            header[10] = encode_shift(self.prg_nvram_size) << 4 | encode_shift(self.prg_ram_size);
            header[11] = encode_shift(self.chr_nvram_size) << 4 | encode_shift(self.chr_ram_size);
        }

        let mut file = File::create(path)?;
        file.write_all(&header)?;
        file.write_all(&self.prg)?;
        file.write_all(&self.chr)?;
        Ok(())
    }
}

/// NES 2.0 shift-count encoding: size = 64 << n (n=0 means none for RAM fields).
fn encode_shift(size: u32) -> u8 {
    if size == 0 {
        return 0;
    }
    let mut n = 0u8;
    let mut v = 64u32;
    while v < size && n < 15 {
        v <<= 1;
        n += 1;
    }
    n
}

pub fn save_rom(
    path: &Path,
    mapper: i32,
    submapper: u8,
    mirroring: Mirroring,
    battery: bool,
    mut prg: Vec<u8>,
    mut chr: Vec<u8>,
    prg_ram_size: i32,
    prg_nvram_size: i32,
    chr_ram_size: i32,
    chr_nvram_size: i32,
) -> Result<()> {
    while prg.len() % 0x4000 != 0 {
        prg.push(0);
    }
    while !chr.is_empty() && chr.len() % 0x2000 != 0 {
        chr.push(0);
    }

    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();

    match ext.as_str() {
        "nes" => {
            if mapper < 0 {
                bail!("Can't save ROM as .nes file: mapper number unknown");
            }
            let prg_ram = prg_ram_size.max(0) as u32;
            let prg_nvram = prg_nvram_size.max(0) as u32;
            let chr_ram = chr_ram_size.max(0) as u32;
            let chr_nvram = chr_nvram_size.max(0) as u32;
            let nes20 = mapper > 255
                || submapper > 0
                || prg_ram_size >= 0
                || prg_nvram_size >= 0
                || chr_ram_size >= 0
                || chr_nvram_size >= 0;
            let header_mirroring = match mirroring {
                Mirroring::Horizontal => Mirroring::Horizontal,
                Mirroring::Vertical => Mirroring::Vertical,
                Mirroring::FourScreenVram => Mirroring::FourScreenVram,
                _ => Mirroring::Horizontal,
            };
            let battery_flag = battery || prg_nvram > 0 || chr_nvram > 0;
            let label = if nes20 { "NES 2.0" } else { "iNES" };
            print!("Saving ROM as {label} file: {}... ", path.display());
            NesRom {
                mapper: mapper as u16,
                submapper,
                mirroring: header_mirroring,
                battery: battery_flag,
                prg,
                chr,
                prg_ram_size: prg_ram,
                prg_nvram_size: prg_nvram,
                chr_ram_size: chr_ram,
                chr_nvram_size: chr_nvram,
                nes20,
            }
            .save(path)?;
            println!("OK");
        }
        "bin" => {
            print!("Saving as raw binary file: {}... ", path.display());
            std::fs::write(path, &prg)?;
            if !chr.is_empty() {
                print!("WARNING! CHR is not saved! PRG only. ");
            }
            println!("OK");
        }
        "unf" | "unif" => {
            bail!("UNIF output is not implemented yet; use .nes or .bin");
        }
        other => bail!("Unknown extension .{other}, can't determine container type"),
    }
    Ok(())
}

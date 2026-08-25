use super::Mapper;
use crate::dumper::{Dumper, Mirroring};
use anyhow::{bail, Result};
use std::io::{self, Write};
use std::sync::Mutex;

fn progress(kind: &str, bank: usize, banks: usize) {
    print!("Reading {kind} bank #{bank}/{banks}... ");
    let _ = io::stdout().flush();
}

fn cpu_banks(
    dumper: &mut Dumper,
    size: usize,
    bank_size: usize,
    write_address: u16,
    read_address: u16,
    value: fn(usize) -> u8,
) -> Result<Vec<u8>> {
    let banks = size / bank_size;
    let mut data = Vec::with_capacity(size);
    for bank in 0..banks {
        progress("PRG", bank, banks);
        dumper.write_cpu(write_address, &[value(bank)])?;
        data.extend(dumper.read_cpu(read_address, bank_size)?);
        println!("OK");
    }
    Ok(data)
}

fn ppu_banks(
    dumper: &mut Dumper,
    size: usize,
    bank_size: usize,
    write_address: u16,
    read_address: u16,
    value: fn(usize) -> u8,
) -> Result<Vec<u8>> {
    let banks = size / bank_size;
    let mut data = Vec::with_capacity(size);
    for bank in 0..banks {
        progress("CHR", bank, banks);
        dumper.write_cpu(write_address, &[value(bank)])?;
        data.extend(dumper.read_ppu(read_address, bank_size)?);
        println!("OK");
    }
    Ok(data)
}

fn mapper_controlled(_: &mut Dumper) -> Result<Mirroring> {
    Ok(Mirroring::MapperControlled)
}

macro_rules! sizes {
    ($name:literal, $number:literal, $prg:expr) => {
        fn name(&self) -> &str {
            $name
        }
        fn number(&self) -> i32 {
            $number
        }
        fn default_prg_size(&self) -> usize {
            $prg
        }
    };
    ($name:literal, $number:literal, $prg:expr, $chr:expr) => {
        sizes!($name, $number, $prg);
        fn default_chr_size(&self) -> usize {
            $chr
        }
    };
}

pub struct Nrom;
impl Mapper for Nrom {
    sizes!("NROM", 0, 0x8000, 0x2000);
    fn dump_prg(&self, d: &mut Dumper, size: usize) -> Result<Vec<u8>> {
        print!("Reading PRG... ");
        let _ = io::stdout().flush();
        let data = d.read_cpu((0x10000usize - size) as u16, size)?;
        println!("OK");
        Ok(data)
    }
    fn dump_chr(&self, d: &mut Dumper, size: usize) -> Result<Vec<u8>> {
        print!("Reading CHR... ");
        let _ = io::stdout().flush();
        let data = d.read_ppu(0, size)?;
        println!("OK");
        Ok(data)
    }
    fn enable_prg_ram(&self, _: &mut Dumper) -> Result<()> {
        Ok(())
    }
}

fn dump_uxrom(d: &mut Dumper, size: usize) -> Result<Vec<u8>> {
    let banks = size / 0x4000;
    print!("Reading last PRG bank... ");
    let _ = io::stdout().flush();
    let last = d.read_cpu(0xC000, 0x4000)?;
    println!("OK");
    let mut data = Vec::with_capacity(size);
    for bank in 0..banks.saturating_sub(1) {
        progress("PRG", bank, banks);
        if let Some(i) = last.iter().position(|&v| v == bank as u8) {
            d.write_cpu(0xC000 + i as u16, &[bank as u8])?;
        } else {
            print!("oops, bus conflict... ");
            d.write_cpu(0xC000, &[bank as u8])?;
        }
        data.extend(d.read_cpu(0x8000, 0x4000)?);
        println!("OK");
    }
    data.extend(last);
    Ok(data)
}

pub struct Uxrom;
impl Mapper for Uxrom {
    sizes!("UxROM", 2, 256 * 1024);
    fn dump_prg(&self, d: &mut Dumper, size: usize) -> Result<Vec<u8>> {
        dump_uxrom(d, size)
    }
}

pub struct Unrom512;
impl Mapper for Unrom512 {
    sizes!("UNROM-512", 30, 512 * 1024);
    fn dump_prg(&self, d: &mut Dumper, size: usize) -> Result<Vec<u8>> {
        dump_uxrom(d, size)
    }
}

pub struct Cnrom {
    prg: Mutex<Option<Vec<u8>>>,
}
impl Cnrom {
    pub fn new() -> Self {
        Self {
            prg: Mutex::new(None),
        }
    }
}
impl Mapper for Cnrom {
    sizes!("CNROM", 3, 0x8000, 0x2000 * 4);
    fn dump_prg(&self, d: &mut Dumper, size: usize) -> Result<Vec<u8>> {
        print!("Reading PRG... ");
        let _ = io::stdout().flush();
        let data = d.read_cpu(0x8000, size)?;
        *self.prg.lock().unwrap() = Some(data.clone());
        println!("OK");
        Ok(data)
    }
    fn dump_chr(&self, d: &mut Dumper, size: usize) -> Result<Vec<u8>> {
        let prg = match self.prg.lock().unwrap().clone() {
            Some(v) => v,
            None => d.read_cpu(0x8000, self.default_prg_size())?,
        };
        let banks = size / 0x2000;
        let mut data = Vec::with_capacity(size);
        for bank in 0..banks {
            progress("CHR", bank, banks);
            if let Some(i) = prg.iter().position(|&v| v == bank as u8) {
                d.write_cpu(0x8000 + i as u16, &[bank as u8])?;
            }
            data.extend(d.read_ppu(0, 0x2000)?);
            println!("OK");
        }
        Ok(data)
    }
}

fn dump_bus_conflict_32k(d: &mut Dumper, size: usize, mask: u8) -> Result<Vec<u8>> {
    print!("Reading random PRG... ");
    let _ = io::stdout().flush();
    let mut last = d.read_cpu(0x8000, 0x8000)?;
    println!("OK");
    let banks = size / 0x8000;
    let mut data = Vec::with_capacity(size);
    for bank in 0..banks {
        progress("PRG", bank, banks);
        let value = bank as u8 & mask;
        let address = last
            .iter()
            .position(|&v| v == value)
            .map_or(0x8000, |i| 0x8000 + i as u16);
        d.write_cpu(address, &[value])?;
        last = d.read_cpu(0x8000, 0x8000)?;
        data.extend_from_slice(&last);
        println!("OK");
    }
    Ok(data)
}

pub struct Axrom;
impl Mapper for Axrom {
    sizes!("AxROM", 7, 256 * 1024);
    fn dump_prg(&self, d: &mut Dumper, size: usize) -> Result<Vec<u8>> {
        dump_bus_conflict_32k(d, size, 0xFF)
    }
    fn get_mirroring(&self, d: &mut Dumper) -> Result<Mirroring> {
        mapper_controlled(d)
    }
}

pub struct Bnrom;
impl Mapper for Bnrom {
    sizes!("BNROM", 34, 128 * 1024);
    fn dump_prg(&self, d: &mut Dumper, size: usize) -> Result<Vec<u8>> {
        dump_bus_conflict_32k(d, size, 0xFF)
    }
}

pub struct ColorDreams;
impl Mapper for ColorDreams {
    sizes!("ColorDreams", 11, 0x8000 * 4, 0x2000 * 16);
    fn dump_prg(&self, d: &mut Dumper, size: usize) -> Result<Vec<u8>> {
        dump_bus_conflict_32k(d, size, 0x03)
    }
    fn dump_chr(&self, d: &mut Dumper, size: usize) -> Result<Vec<u8>> {
        print!("Reading random PRG... ");
        let _ = io::stdout().flush();
        let prg = d.read_cpu(0x8000, self.default_prg_size())?;
        println!("OK");
        let banks = size / 0x2000;
        let mut data = Vec::with_capacity(size);
        for bank in 0..banks {
            progress("CHR", bank, banks);
            let value = ((bank as u8) & 0x0F) << 4;
            let address = prg
                .iter()
                .position(|&v| v == value)
                .map_or(0x8000, |i| 0x8000 + i as u16);
            d.write_cpu(address, &[value])?;
            data.extend(d.read_ppu(0, 0x2000)?);
            println!("OK");
        }
        Ok(data)
    }
}

pub struct Mmc1;
impl Mmc1 {
    fn write(d: &mut Dumper, address: u16, value: u8) -> Result<()> {
        // One multi-byte CPU write: MMC1 ignores low address bits within the register window.
        let buffer: [u8; 5] = std::array::from_fn(|bit| value >> bit);
        d.write_cpu(address, &buffer)
    }
}
impl Mapper for Mmc1 {
    sizes!("MMC1", 1, 256 * 1024, 128 * 1024);
    fn dump_prg(&self, d: &mut Dumper, size: usize) -> Result<Vec<u8>> {
        d.write_cpu(0x8000, &[0x80])?;
        Self::write(d, 0x8000, 0b11100)?;
        let banks = size / 0x4000;
        let mut data = Vec::with_capacity(size);
        for bank in 0..banks {
            progress("PRG", bank, banks);
            Self::write(d, 0xE000, bank as u8)?;
            data.extend(d.read_cpu(0x8000, 0x4000)?);
            println!("OK");
        }
        Ok(data)
    }
    fn dump_chr(&self, d: &mut Dumper, size: usize) -> Result<Vec<u8>> {
        d.write_cpu(0x8000, &[0x80])?;
        Self::write(d, 0x8000, 0b11100)?;
        let banks = size / 0x1000;
        let mut data = Vec::with_capacity(size);
        for bank in 0..banks {
            progress("CHR", bank, banks);
            Self::write(d, 0xA000, bank as u8)?;
            data.extend(d.read_ppu(0, 0x1000)?);
            println!("OK");
        }
        Ok(data)
    }
    fn enable_prg_ram(&self, d: &mut Dumper) -> Result<()> {
        d.write_cpu(0x8000, &[0x80])?;
        Self::write(d, 0xE000, 0)
    }
    fn get_mirroring(&self, d: &mut Dumper) -> Result<Mirroring> {
        mapper_controlled(d)
    }
}

macro_rules! mmc2_4 {
    ($ty:ident, $name:literal, $num:literal, $prg:expr, $unit:expr) => {
        pub struct $ty;
        impl Mapper for $ty {
            sizes!($name, $num, $prg, 0);
            fn dump_prg(&self, d: &mut Dumper, size: usize) -> Result<Vec<u8>> {
                cpu_banks(d, size, $unit, 0xA000, 0x8000, |b| b as u8)
            }
            fn dump_chr(&self, d: &mut Dumper, size: usize) -> Result<Vec<u8>> {
                let banks = size / 0x1000;
                let mut data = Vec::with_capacity(size);
                for bank in 0..banks {
                    progress("CHR", bank, banks);
                    d.write_cpu(0xB000, &[bank as u8])?;
                    d.write_cpu(0xC000, &[bank as u8])?;
                    data.extend(d.read_ppu(0, 0x1000)?);
                    println!("OK");
                }
                Ok(data)
            }
            fn get_mirroring(&self, d: &mut Dumper) -> Result<Mirroring> {
                mapper_controlled(d)
            }
        }
    };
}
mmc2_4!(Mmc2, "MMC2", 9, 128 * 1024, 0x2000);
mmc2_4!(Mmc4, "MMC4", 10, 256 * 1024, 0x4000);

pub struct Mmc3;
impl Mapper for Mmc3 {
    sizes!("MMC3", 4, 512 * 1024, 256 * 1024);
    fn dump_prg(&self, d: &mut Dumper, size: usize) -> Result<Vec<u8>> {
        let banks = size / 0x2000;
        if banks > 256 {
            bail!("PRG size is too big");
        }
        let mut data = Vec::with_capacity(size);
        for bank in 0..banks {
            progress("PRG banks", bank, banks);
            // Separate writes: MMC3 latches $8000 (reg select) then $8001 (data).
            d.write_cpu(0x8000, &[6])?;
            d.write_cpu(0x8001, &[bank as u8])?;
            data.extend(d.read_cpu(0x8000, 0x2000)?);
            println!("OK");
        }
        Ok(data)
    }
    fn dump_chr(&self, d: &mut Dumper, size: usize) -> Result<Vec<u8>> {
        let banks = size / 0x400;
        if banks > 256 {
            bail!("CHR size is too big");
        }
        let mut data = Vec::with_capacity(size);
        for bank in 0..banks {
            progress("CHR banks", bank, banks);
            d.write_cpu(0x8000, &[2])?;
            d.write_cpu(0x8001, &[bank as u8])?;
            data.extend(d.read_ppu(0x1000, 0x400)?);
            println!("OK");
        }
        Ok(data)
    }
    fn enable_prg_ram(&self, d: &mut Dumper) -> Result<()> {
        d.write_cpu(0xA001, &[0x80])
    }
    fn get_mirroring(&self, d: &mut Dumper) -> Result<Mirroring> {
        mapper_controlled(d)
    }
}

pub struct Mmc5;
impl Mapper for Mmc5 {
    sizes!("MMC5", 5, 1024 * 1024, 1024 * 1024);
    fn dump_prg(&self, d: &mut Dumper, size: usize) -> Result<Vec<u8>> {
        d.write_cpu(0x5100, &[3])?;
        cpu_banks(d, size, 0x2000, 0x5114, 0x8000, |b| b as u8 | 0x80)
    }
    fn dump_chr(&self, d: &mut Dumper, size: usize) -> Result<Vec<u8>> {
        d.write_cpu(0x2000, &[0])?;
        d.write_cpu(0x5101, &[0])?;
        ppu_banks(d, size, 0x2000, 0x5127, 0, |b| b as u8)
    }
    fn enable_prg_ram(&self, d: &mut Dumper) -> Result<()> {
        d.write_cpu(0x5102, &[2])?;
        d.write_cpu(0x5103, &[1])?;
        d.write_cpu(0x5100, &[3])?;
        d.write_cpu(0x5113, &[7])
    }
    fn get_mirroring(&self, d: &mut Dumper) -> Result<Mirroring> {
        mapper_controlled(d)
    }
}

pub struct Gtrom;
impl Mapper for Gtrom {
    sizes!("GTROM", 111, 512 * 1024);
    fn dump_prg(&self, d: &mut Dumper, size: usize) -> Result<Vec<u8>> {
        cpu_banks(d, size, 0x8000, 0x5000, 0x8000, |b| b as u8)
    }
    fn get_mirroring(&self, _: &mut Dumper) -> Result<Mirroring> {
        Ok(Mirroring::FourScreenVram)
    }
}

pub struct Coolgirl;
impl Mapper for Coolgirl {
    sizes!("COOLGIRL", 342, 128 * 1024 * 1024);
    fn unif_name(&self) -> Option<&str> {
        Some("COOLGIRL")
    }
    fn default_prg_ram_size(&self) -> i32 {
        32 * 1024
    }
    fn default_chr_ram_size(&self) -> i32 {
        512 * 1024
    }
    fn dump_prg(&self, d: &mut Dumper, size: usize) -> Result<Vec<u8>> {
        let banks = size / 0x8000;
        print!("Reset... ");
        let _ = io::stdout().flush();
        d.reset()?;
        println!("OK");
        d.write_cpu(0x5002, &[0xFE])?;
        let mut data = Vec::with_capacity(size);
        for bank in 0..banks {
            d.write_cpu(0x5000, &[(bank >> 7) as u8])?;
            d.write_cpu(0x5001, &[(bank << 1) as u8])?;
            progress("PRG", bank, banks);
            data.extend(d.read_cpu(0x8000, 0x8000)?);
            println!("OK");
        }
        Ok(data)
    }
    fn enable_prg_ram(&self, d: &mut Dumper) -> Result<()> {
        d.reset()?;
        d.write_cpu(0x5007, &[1])?;
        d.write_cpu(0x5005, &[2])
    }
    fn get_mirroring(&self, d: &mut Dumper) -> Result<Mirroring> {
        mapper_controlled(d)
    }
}

fn aa_dump(d: &mut Dumper, size: usize, base: u16, variant_b: bool) -> Result<Vec<u8>> {
    d.reset()?;
    let banks = size / 0x4000;
    let mut data = Vec::with_capacity(size);
    for bank in 0..banks {
        let r0 = ((bank >> 3) & 7) | (((bank >> 9) & 3) << 4) | (1 << 6);
        let r1 = if variant_b {
            (((bank >> 8) & 1) << 1)
                | (((bank >> 7) & 1) << 2)
                | (((bank >> 6) & 1) << 3)
                | (1 << 4)
                | (1 << 7)
        } else {
            (((bank >> 7) & 3) << 2) | (((bank >> 6) & 1) << 4) | (1 << 7)
        };
        let r3 = (1 << 4) | ((bank & 7) << 1);
        d.write_cpu(base, &[r0 as u8, r1 as u8, 0, r3 as u8])?;
        progress("PRG", bank, banks);
        data.extend(d.read_cpu(0x8000, 0x4000)?);
        println!("OK");
    }
    Ok(data)
}

macro_rules! aa {
    ($ty:ident, $name:literal, $sub:literal, $unif:expr, $base:expr, $variant:expr) => {
        pub struct $ty;
        impl Mapper for $ty {
            sizes!($name, 268, 32 * 1024 * 1024);
            fn submapper(&self) -> u8 {
                $sub
            }
            fn unif_name(&self) -> Option<&str> {
                $unif
            }
            fn default_prg_ram_size(&self) -> i32 {
                8 * 1024
            }
            fn default_chr_ram_size(&self) -> i32 {
                256 * 1024
            }
            fn dump_prg(&self, d: &mut Dumper, size: usize) -> Result<Vec<u8>> {
                aa_dump(d, size, $base, $variant)
            }
            fn enable_prg_ram(&self, d: &mut Dumper) -> Result<()> {
                d.reset()?;
                d.write_cpu(0xA001, &[0])?;
                d.write_cpu($base + 3, &[0x80])?;
                d.write_cpu(0xA001, &[0x80])
            }
            fn get_mirroring(&self, d: &mut Dumper) -> Result<Mirroring> {
                mapper_controlled(d)
            }
        }
    };
}
aa!(
    Aa6023Sub0,
    "AA6023 submapper 0",
    0,
    Some("COOLBOY"),
    0x6000,
    false
);
aa!(
    Aa6023Sub1,
    "AA6023 submapper 1",
    1,
    Some("MINDKIDS"),
    0x5000,
    false
);
aa!(Aa6023Sub2, "AA6023B submapper 2", 2, None, 0x7000, true);
aa!(Aa6023Sub3, "AA6023B submapper 3", 3, None, 0x5000, true);

pub struct Mapper87;
impl Mapper for Mapper87 {
    sizes!("Mapper 87", 87, 0x8000, 0x2000 * 4);
    fn dump_prg(&self, d: &mut Dumper, size: usize) -> Result<Vec<u8>> {
        print!("Reading PRG... ");
        let _ = io::stdout().flush();
        let v = d.read_cpu(0x8000, size)?;
        println!("OK");
        Ok(v)
    }
    fn dump_chr(&self, d: &mut Dumper, size: usize) -> Result<Vec<u8>> {
        ppu_banks(d, size, 0x2000, 0x6000, 0, |b| {
            (((b & 1) << 1) | (b >> 1)) as u8
        })
    }
}

macro_rules! numeric {
    ($ty:ident, $name:literal, $num:literal, $prg:expr, $chr:expr,
     $pu:expr, $pwa:expr, $pra:expr, $pv:expr, $cu:expr, $cwa:expr, $cra:expr, $cv:expr) => {
        pub struct $ty;
        impl Mapper for $ty {
            sizes!($name, $num, $prg, $chr);
            fn dump_prg(&self, d: &mut Dumper, size: usize) -> Result<Vec<u8>> {
                cpu_banks(d, size, $pu, $pwa, $pra, $pv)
            }
            fn dump_chr(&self, d: &mut Dumper, size: usize) -> Result<Vec<u8>> {
                ppu_banks(d, size, $cu, $cwa, $cra, $cv)
            }
        }
    };
}
numeric!(
    Mapper203,
    "Mapper 203",
    203,
    4 * 0x4000,
    4 * 0x2000,
    0x4000,
    0x8000,
    0xC000,
    |b| (b << 2) as u8,
    0x2000,
    0x8000,
    0,
    |b| b as u8
);
numeric!(
    Mapper210,
    "Mapper 210",
    210,
    512 * 1024,
    256 * 1024,
    0x2000,
    0xE000,
    0x8000,
    |b| b as u8,
    0x400,
    0x8000,
    0,
    |b| b as u8
);

pub struct Mapper202;
impl Mapper for Mapper202 {
    sizes!("Mapper 202", 202, 8 * 0x4000, 8 * 0x2000);
    fn dump_prg(&self, d: &mut Dumper, size: usize) -> Result<Vec<u8>> {
        let banks = size / 0x4000;
        let mut data = Vec::with_capacity(size);
        for bank in 0..banks {
            progress("PRG", bank, banks);
            d.write_cpu(0x8000 | ((bank as u16) << 1), &[0])?;
            data.extend(d.read_cpu(0xC000, 0x4000)?);
            println!("OK");
        }
        Ok(data)
    }
    fn dump_chr(&self, d: &mut Dumper, size: usize) -> Result<Vec<u8>> {
        let banks = size / 0x2000;
        let mut data = Vec::with_capacity(size);
        for bank in 0..banks {
            progress("CHR", bank, banks);
            d.write_cpu(0x8000 | ((bank as u16) << 1), &[0])?;
            data.extend(d.read_ppu(0, 0x2000)?);
            println!("OK");
        }
        Ok(data)
    }
    fn get_mirroring(&self, d: &mut Dumper) -> Result<Mirroring> {
        mapper_controlled(d)
    }
}

pub struct Mapper58;
impl Mapper for Mapper58 {
    sizes!("Mapper 58", 58, 8 * 0x4000, 8 * 0x2000);
    fn dump_prg(&self, d: &mut Dumper, size: usize) -> Result<Vec<u8>> {
        let banks = size / 0x4000;
        let mut data = Vec::with_capacity(size);
        for bank in 0..banks {
            progress("PRG", bank, banks);
            d.write_cpu(0x8040 + bank as u16, &[0])?;
            data.extend(d.read_cpu(0x8000, 0x4000)?);
            println!("OK");
        }
        Ok(data)
    }
    fn dump_chr(&self, d: &mut Dumper, size: usize) -> Result<Vec<u8>> {
        let banks = size / 0x2000;
        let mut data = Vec::with_capacity(size);
        for bank in 0..banks {
            progress("CHR", bank, banks);
            d.write_cpu(0x8000 | ((bank as u16) << 3), &[0])?;
            data.extend(d.read_ppu(0, 0x2000)?);
            println!("OK");
        }
        Ok(data)
    }
    fn get_mirroring(&self, d: &mut Dumper) -> Result<Mirroring> {
        mapper_controlled(d)
    }
}

pub struct Mapper57;
impl Mapper for Mapper57 {
    sizes!("Mapper 57", 57, 8 * 0x4000, 8 * 0x2000);
    fn dump_prg(&self, d: &mut Dumper, size: usize) -> Result<Vec<u8>> {
        cpu_banks(d, size, 0x4000, 0x8800, 0x8000, |b| (b << 5) as u8)
    }
    fn dump_chr(&self, d: &mut Dumper, size: usize) -> Result<Vec<u8>> {
        let banks = size / 0x2000;
        let mut data = Vec::with_capacity(size);
        for bank in 0..banks {
            progress("CHR", bank, banks);
            d.write_cpu(0x8000, &[(0x80 | ((bank & 8) << 3)) as u8])?;
            d.write_cpu(0x8800, &[(bank & 7) as u8])?;
            println!("OK");
            data.extend(d.read_ppu(0, 0x2000)?);
        }
        Ok(data)
    }
    fn get_mirroring(&self, d: &mut Dumper) -> Result<Mirroring> {
        mapper_controlled(d)
    }
}

pub struct Mapper114;
impl Mapper114 {
    fn address(a: u16) -> u16 {
        match a {
            0xA001 => 0x8000,
            0xA000 => 0x8001,
            0x8000 => 0xA000,
            0xC000 => 0xA001,
            0x8001 => 0xC000,
            0xC001 => 0xC001,
            0xE000 => 0xE000,
            0xE001 => 0xE001,
            _ => 0,
        }
    }
    fn value(v: u8) -> u8 {
        match v {
            0 => 0,
            3 => 1,
            1 => 2,
            5 => 3,
            6 => 4,
            7 => 5,
            2 => 6,
            4 => 7,
            _ => 0,
        }
    }
}
impl Mapper for Mapper114 {
    sizes!("MMC3 SG PROT. A", 114, 512 * 1024, 256 * 1024);
    fn dump_prg(&self, d: &mut Dumper, size: usize) -> Result<Vec<u8>> {
        let banks = size / 0x2000;
        let mut data = Vec::with_capacity(size);
        d.write_cpu(0x6000, &[0])?;
        for bank in 0..banks {
            progress("PRG banks", bank, banks);
            d.write_cpu(Self::address(0x8000), &[Self::value(6)])?;
            d.write_cpu(Self::address(0x8001), &[bank as u8])?;
            data.extend(d.read_cpu(0x8000, 0x2000)?);
            println!("OK");
        }
        println!("OK");
        Ok(data)
    }
    fn dump_chr(&self, d: &mut Dumper, size: usize) -> Result<Vec<u8>> {
        let banks = size / 0x400;
        if banks > 512 {
            bail!("CHR size is too big");
        }
        let mut data = Vec::with_capacity(size);
        for bank in 0..banks {
            progress("CHR banks", bank, banks);
            d.write_cpu(0x6000, &[((bank >> 8) & 1) as u8])?;
            d.write_cpu(Self::address(0x8000), &[Self::value(2)])?;
            d.write_cpu(Self::address(0x8001), &[bank as u8])?;
            data.extend(d.read_ppu(0x1000, 0x400)?);
            println!("OK");
        }
        Ok(data)
    }
    fn get_mirroring(&self, d: &mut Dumper) -> Result<Mirroring> {
        mapper_controlled(d)
    }
}

pub struct Namco129163;
impl Mapper for Namco129163 {
    sizes!("Namco 129/163", 19, 512 * 1024, 256 * 1024);
    fn dump_prg(&self, d: &mut Dumper, size: usize) -> Result<Vec<u8>> {
        cpu_banks(d, size, 0x2000, 0xE000, 0x8000, |b| b as u8)
    }
    fn dump_chr(&self, d: &mut Dumper, size: usize) -> Result<Vec<u8>> {
        ppu_banks(d, size, 0x400, 0x8000, 0, |b| b as u8)
    }
    fn enable_prg_ram(&self, d: &mut Dumper) -> Result<()> {
        d.write_cpu(0xF800, &[0x40])
    }
    fn get_mirroring(&self, d: &mut Dumper) -> Result<Mirroring> {
        mapper_controlled(d)
    }
}

pub struct SunsoftFme7;
impl Mapper for SunsoftFme7 {
    sizes!("FME-7", 69, 512 * 1024, 256 * 1024);
    fn dump_prg(&self, d: &mut Dumper, size: usize) -> Result<Vec<u8>> {
        let banks = size / 0x2000;
        let mut data = Vec::with_capacity(size);
        for bank in 0..banks {
            progress("PRG", bank, banks);
            d.write_cpu(0x8000, &[9])?;
            d.write_cpu(0xA000, &[bank as u8])?;
            data.extend(d.read_cpu(0x8000, 0x2000)?);
            println!("OK");
        }
        Ok(data)
    }
    fn dump_chr(&self, d: &mut Dumper, size: usize) -> Result<Vec<u8>> {
        let banks = size / 0x400;
        let mut data = Vec::with_capacity(size);
        for bank in 0..banks {
            progress("CHR", bank, banks);
            d.write_cpu(0x8000, &[0])?;
            d.write_cpu(0xA000, &[bank as u8])?;
            data.extend(d.read_ppu(0, 0x400)?);
            println!("OK");
        }
        Ok(data)
    }
    fn enable_prg_ram(&self, d: &mut Dumper) -> Result<()> {
        d.write_cpu(0x8000, &[8])?;
        d.write_cpu(0x5103, &[0xC0])
    }
    fn get_mirroring(&self, d: &mut Dumper) -> Result<Mirroring> {
        mapper_controlled(d)
    }
}

pub struct Vrc2a;
impl Mapper for Vrc2a {
    sizes!("VRC2a", 22, 256 * 1024, 256 * 1024);
    fn dump_prg(&self, d: &mut Dumper, size: usize) -> Result<Vec<u8>> {
        d.write_cpu(0x9001, &[0])?;
        cpu_banks(d, size, 0x2000, 0x8000, 0x8000, |b| b as u8)
    }
    fn dump_chr(&self, d: &mut Dumper, size: usize) -> Result<Vec<u8>> {
        let banks = size / 0x400;
        let mut data = Vec::with_capacity(size);
        for bank in 0..banks {
            progress("CHR", bank, banks);
            d.write_cpu(0xB000, &[((bank >> 1) & 0xF) as u8])?;
            d.write_cpu(0xB002, &[(bank >> 5) as u8])?;
            data.extend(d.read_ppu(0, 0x400)?);
            println!("OK");
        }
        Ok(data)
    }
    fn get_mirroring(&self, d: &mut Dumper) -> Result<Mirroring> {
        mapper_controlled(d)
    }
}

macro_rules! vrc4 {
    ($ty:ident,$name:literal,$num:literal,$swap:expr,$low:expr,$high:expr) => {
        pub struct $ty;
        impl Mapper for $ty {
            sizes!($name, $num, 256 * 1024, 512 * 1024);
            fn dump_prg(&self, d: &mut Dumper, size: usize) -> Result<Vec<u8>> {
                d.write_cpu($swap, &[0])?;
                cpu_banks(d, size, 0x2000, 0x8000, 0x8000, |b| b as u8)
            }
            fn dump_chr(&self, d: &mut Dumper, size: usize) -> Result<Vec<u8>> {
                let banks = size / 0x400;
                let mut data = Vec::with_capacity(size);
                for bank in 0..banks {
                    progress("CHR", bank, banks);
                    d.write_cpu($low, &[(bank & 0xF) as u8])?;
                    d.write_cpu($high, &[(bank >> 4) as u8])?;
                    data.extend(d.read_ppu(0, 0x400)?);
                    println!("OK");
                }
                Ok(data)
            }
            fn get_mirroring(&self, d: &mut Dumper) -> Result<Mirroring> {
                mapper_controlled(d)
            }
        }
    };
}
vrc4!(Vrc2b4f4e, "VRC2b/VRC4f/VRC4e", 23, 0x900A, 0xB000, 0xB005);
vrc4!(Vrc4a4c, "VRC4a/VRC4c", 21, 0x9084, 0xB000, 0xB042);
vrc4!(Vrc4b4d, "VRC4b/VRC4d", 25, 0x9005, 0xB000, 0xB00A);

pub struct Vrc3;
impl Mapper for Vrc3 {
    sizes!("VRC3", 73, 128 * 1024, 0);
    fn dump_prg(&self, d: &mut Dumper, size: usize) -> Result<Vec<u8>> {
        cpu_banks(d, size, 0x4000, 0xF000, 0x8000, |b| b as u8)
    }
    fn get_mirroring(&self, d: &mut Dumper) -> Result<Mirroring> {
        mapper_controlled(d)
    }
}

macro_rules! vrc6 {
    ($ty:ident,$name:literal,$num:literal) => {
        pub struct $ty;
        impl Mapper for $ty {
            sizes!($name, $num, 256 * 1024, 256 * 1024);
            fn dump_prg(&self, d: &mut Dumper, size: usize) -> Result<Vec<u8>> {
                cpu_banks(d, size, 0x4000, 0x8000, 0x8000, |b| b as u8)
            }
            fn dump_chr(&self, d: &mut Dumper, size: usize) -> Result<Vec<u8>> {
                d.write_cpu(0xB003, &[0xE0])?;
                ppu_banks(d, size, 0x400, 0xD000, 0, |b| b as u8)
            }
            fn enable_prg_ram(&self, d: &mut Dumper) -> Result<()> {
                d.write_cpu(0xB003, &[0xE0])
            }
            fn get_mirroring(&self, d: &mut Dumper) -> Result<Mirroring> {
                mapper_controlled(d)
            }
        }
    };
}
vrc6!(Vrc6a, "VRC6a", 24);
vrc6!(Vrc6b, "VRC6b", 26);

pub struct Vrc7;
impl Mapper for Vrc7 {
    sizes!("VRC7", 85, 512 * 1024, 256 * 1024);
    fn dump_prg(&self, d: &mut Dumper, size: usize) -> Result<Vec<u8>> {
        cpu_banks(d, size, 0x2000, 0x8000, 0x8000, |b| b as u8)
    }
    fn dump_chr(&self, d: &mut Dumper, size: usize) -> Result<Vec<u8>> {
        ppu_banks(d, size, 0x400, 0xA000, 0, |b| b as u8)
    }
    fn enable_prg_ram(&self, d: &mut Dumper) -> Result<()> {
        d.write_cpu(0xE000, &[0x80])
    }
    fn get_mirroring(&self, d: &mut Dumper) -> Result<Mirroring> {
        mapper_controlled(d)
    }
}

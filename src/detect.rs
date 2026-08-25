//! Cartridge autodetection: mapper family, PRG/CHR sizes, CHR-RAM, optional game ID.

use crate::dumper::Dumper;
use crate::gamedb::{self, GameInfo};
use anyhow::{bail, Result};

#[derive(Debug, Clone)]
pub struct Detection {
    pub mapper: i32,
    pub mapper_name: &'static str,
    pub prg_size: usize,
    pub chr_size: usize,
    pub chr_ram_size: i32,
    pub battery: bool,
    pub confidence: Confidence,
    pub notes: Vec<String>,
    pub game: Option<GameInfo>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Confidence {
    High,
    Medium,
    Low,
}

impl std::fmt::Display for Confidence {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::High => write!(f, "high"),
            Self::Medium => write!(f, "medium"),
            Self::Low => write!(f, "low"),
        }
    }
}

pub fn detect(dumper: &mut Dumper) -> Result<Detection> {
    let mut notes = Vec::new();
    dumper.reset()?;

    let chr_ram = probe_chr_ram(dumper)?;
    notes.push(if chr_ram {
        "CHR appears to be RAM (writable)".into()
    } else {
        "CHR appears to be ROM (not writable)".into()
    });

    let mirroring = dumper.get_mirroring()?;
    notes.push(format!("power-on mirroring: {mirroring}"));

    if let Some(mut det) = probe_mmc3(dumper, chr_ram)? {
        det.notes.splice(0..0, notes.iter().cloned());
        finalize_game(dumper, &mut det);
        return Ok(det);
    }
    if let Some(mut det) = probe_mmc1(dumper, chr_ram)? {
        det.notes.splice(0..0, notes.iter().cloned());
        finalize_game(dumper, &mut det);
        return Ok(det);
    }
    if let Some(mut det) = probe_uxrom(dumper, chr_ram)? {
        det.notes.splice(0..0, notes.iter().cloned());
        finalize_game(dumper, &mut det);
        return Ok(det);
    }
    if !chr_ram {
        if let Some(mut det) = probe_cnrom(dumper)? {
            det.notes.splice(0..0, notes.iter().cloned());
            finalize_game(dumper, &mut det);
            return Ok(det);
        }
    }
    if let Some(mut det) = probe_axrom(dumper, chr_ram)? {
        det.notes.splice(0..0, notes.iter().cloned());
        finalize_game(dumper, &mut det);
        return Ok(det);
    }

    let prg_size = estimate_nrom_prg_size(dumper)?;
    let chr_size = if chr_ram {
        0
    } else {
        estimate_nrom_chr_size(dumper)?
    };
    notes.push(format!(
        "falling back to NROM (PRG {}KB CHR {}KB)",
        prg_size / 1024,
        chr_size / 1024
    ));
    let mut det = Detection {
        mapper: 0,
        mapper_name: "NROM",
        prg_size,
        chr_size,
        chr_ram_size: if chr_ram { 8 * 1024 } else { -1 },
        battery: false,
        confidence: Confidence::Medium,
        notes,
        game: None,
    };
    finalize_game(dumper, &mut det);
    Ok(det)
}

fn finalize_game(dumper: &mut Dumper, det: &mut Detection) {
    if let Some(g) = identify_prelim(dumper) {
        apply_game_info(det, &g);
        det.game = Some(g);
    }
}

fn apply_game_info(det: &mut Detection, g: &GameInfo) {
    det.mapper = g.mapper;
    det.mapper_name = g.mapper_name;
    det.prg_size = g.prg_size;
    det.chr_size = g.chr_size;
    det.chr_ram_size = g.chr_ram_size;
    det.battery = g.battery;
    det.confidence = Confidence::High;
    det.notes
        .push(format!("matched game DB: {} ({})", g.name, g.region));
}

fn identify_prelim(dumper: &mut Dumper) -> Option<GameInfo> {
    let last8 = dumper.read_cpu_raw(0xE000, 0x2000).ok()?;
    let first4 = dumper.read_cpu_raw(0x8000, 0x1000).ok()?;
    let sig = crc32_concat(&[&first4, &last8]);
    gamedb::lookup_signature(sig)
        .or_else(|| gamedb::lookup_signature(crc32(&last8)))
        .or_else(|| gamedb::lookup_signature(crc32(&first4)))
}

pub fn identify_after_dump(prg: &[u8], chr: &[u8]) -> Option<GameInfo> {
    let prg_crc = crc32(prg);
    let chr_crc = if chr.is_empty() { 0 } else { crc32(chr) };
    gamedb::lookup_prg_crc(prg_crc).or_else(|| gamedb::lookup_prg_chr(prg_crc, chr_crc))
}

fn probe_chr_ram(d: &mut Dumper) -> Result<bool> {
    let orig = d.read_ppu(0x0000, 16)?;
    let mut pattern = vec![0u8; 16];
    for (i, b) in pattern.iter_mut().enumerate() {
        *b = (0xA5u8 ^ (i as u8).wrapping_mul(17)).wrapping_add(0x5A);
    }
    if pattern == orig {
        pattern.iter_mut().for_each(|b| *b ^= 0xFF);
    }
    d.write_ppu(0x0000, &pattern)?;
    let readback = d.read_ppu(0x0000, 16)?;
    let is_ram = readback == pattern;
    let _ = d.write_ppu(0x0000, &orig);
    Ok(is_ram)
}

fn probe_mmc3(d: &mut Dumper, chr_ram: bool) -> Result<Option<Detection>> {
    d.reset()?;
    let fixed_before = d.read_cpu_raw(0xE000, 0x100)?;
    let win0 = d.read_cpu_raw(0x8000, 0x100)?;

    d.write_cpu(0x8000, &[6])?;
    d.write_cpu(0x8001, &[0])?;
    let b0 = d.read_cpu_raw(0x8000, 0x100)?;
    d.write_cpu(0x8000, &[6])?;
    d.write_cpu(0x8001, &[1])?;
    let b1 = d.read_cpu_raw(0x8000, 0x100)?;
    let fixed_after = d.read_cpu_raw(0xE000, 0x100)?;

    if b0 == b1 || fixed_before != fixed_after {
        return Ok(None);
    }
    if b0 == win0 && b1 == win0 {
        return Ok(None);
    }

    let prg_size = estimate_mmc3_prg_size(d)?;
    let (chr_size, chr_ram_size) = if chr_ram {
        (0, 8 * 1024)
    } else {
        (estimate_mmc3_chr_size(d)?, -1)
    };
    let battery = probe_prg_ram(d)?;

    Ok(Some(Detection {
        mapper: 4,
        mapper_name: "MMC3",
        prg_size,
        chr_size,
        chr_ram_size,
        battery,
        confidence: Confidence::High,
        notes: vec![format!(
            "MMC3: $8000 switches, $E000 fixed; PRG {}KB",
            prg_size / 1024
        )],
        game: None,
    }))
}

fn estimate_mmc3_prg_size(d: &mut Dumper) -> Result<usize> {
    d.write_cpu(0x8000, &[6])?;
    d.write_cpu(0x8001, &[0])?;
    let bank0 = d.read_cpu_raw(0x8000, 0x200)?;
    let mut count = 1usize;
    for bank in 1..=64u8 {
        d.write_cpu(0x8000, &[6])?;
        d.write_cpu(0x8001, &[bank])?;
        let data = d.read_cpu_raw(0x8000, 0x200)?;
        if data == bank0 {
            count = bank as usize;
            break;
        }
        count = bank as usize + 1;
    }
    let size = (count * 0x2000).min(512 * 1024);
    Ok(((size + 0x3FFF) / 0x4000) * 0x4000)
}

fn estimate_mmc3_chr_size(d: &mut Dumper) -> Result<usize> {
    d.write_cpu(0x8000, &[2])?;
    d.write_cpu(0x8001, &[0])?;
    let b0 = d.read_ppu(0x1000, 0x100)?;
    let mut count = 1usize;
    for bank in 1..256u16 {
        d.write_cpu(0x8000, &[2])?;
        d.write_cpu(0x8001, &[(bank & 0xFF) as u8])?;
        let data = d.read_ppu(0x1000, 0x100)?;
        if data == b0 {
            count = bank as usize;
            break;
        }
        count = bank as usize + 1;
    }
    let size = (count * 0x400).min(256 * 1024);
    Ok(((size + 0x1FFF) / 0x2000) * 0x2000)
}

fn probe_mmc1(d: &mut Dumper, chr_ram: bool) -> Result<Option<Detection>> {
    d.reset()?;
    d.write_cpu(0x8000, &[0x80])?;
    mmc1_write(d, 0x8000, 0b01100)?;
    let before = d.read_cpu_raw(0x8000, 0x100)?;
    mmc1_write(d, 0xE000, 0)?;
    let b0 = d.read_cpu_raw(0x8000, 0x100)?;
    mmc1_write(d, 0xE000, 1)?;
    let b1 = d.read_cpu_raw(0x8000, 0x100)?;
    if b0 == b1 || (b0 == before && b1 == before) {
        return Ok(None);
    }

    mmc1_write(d, 0xE000, 0)?;
    let bank0 = d.read_cpu_raw(0x8000, 0x200)?;
    let mut banks = 1usize;
    for bank in 1..=32u8 {
        mmc1_write(d, 0xE000, bank)?;
        let data = d.read_cpu_raw(0x8000, 0x200)?;
        if data == bank0 {
            banks = bank as usize;
            break;
        }
        banks = bank as usize + 1;
    }
    let prg_size = (banks * 0x4000).min(512 * 1024);

    let (chr_size, chr_ram_size) = if chr_ram {
        (0, 8 * 1024)
    } else {
        d.write_cpu(0x8000, &[0x80])?;
        mmc1_write(d, 0x8000, 0b01100)?;
        mmc1_write(d, 0xA000, 0)?;
        let c0 = d.read_ppu(0x0000, 0x100)?;
        mmc1_write(d, 0xA000, 1)?;
        let c1 = d.read_ppu(0x0000, 0x100)?;
        let chr = if c0 == c1 { 8 * 1024 } else { 128 * 1024 };
        (chr, -1)
    };

    Ok(Some(Detection {
        mapper: 1,
        mapper_name: "MMC1",
        prg_size,
        chr_size,
        chr_ram_size,
        battery: probe_prg_ram(d).unwrap_or(false),
        confidence: Confidence::High,
        notes: vec![format!("MMC1: PRG switches at $8000; ~{}KB", prg_size / 1024)],
        game: None,
    }))
}

fn mmc1_write(d: &mut Dumper, address: u16, value: u8) -> Result<()> {
    let buffer: [u8; 5] = std::array::from_fn(|bit| value >> bit);
    d.write_cpu(address, &buffer)
}

fn probe_uxrom(d: &mut Dumper, chr_ram: bool) -> Result<Option<Detection>> {
    d.reset()?;
    let last = d.read_cpu_raw(0xC000, 0x100)?;
    let before = d.read_cpu_raw(0x8000, 0x100)?;
    if let Some(i) = last.iter().position(|&b| b == 1) {
        d.write_cpu(0xC000 + i as u16, &[1])?;
    } else {
        d.write_cpu(0xC000, &[1])?;
    }
    let after = d.read_cpu_raw(0x8000, 0x100)?;
    if after == before {
        return Ok(None);
    }
    let last2 = d.read_cpu_raw(0xC000, 0x100)?;
    if last2 != last {
        return Ok(None);
    }

    if let Some(i) = last.iter().position(|&b| b == 0) {
        d.write_cpu(0xC000 + i as u16, &[0])?;
    } else {
        d.write_cpu(0xC000, &[0])?;
    }
    let bank0 = d.read_cpu_raw(0x8000, 0x200)?;
    let mut banks = 2usize;
    for bank in 1..=15u8 {
        if let Some(i) = last.iter().position(|&b| b == bank) {
            d.write_cpu(0xC000 + i as u16, &[bank])?;
        } else {
            d.write_cpu(0xC000, &[bank])?;
        }
        let data = d.read_cpu_raw(0x8000, 0x200)?;
        if data == bank0 {
            banks = bank as usize + 1;
            break;
        }
        banks = bank as usize + 2;
    }
    let prg_size = (banks * 0x4000).min(256 * 1024);

    Ok(Some(Detection {
        mapper: 2,
        mapper_name: "UxROM",
        prg_size,
        chr_size: if chr_ram { 0 } else { 8 * 1024 },
        chr_ram_size: if chr_ram { 8 * 1024 } else { -1 },
        battery: false,
        confidence: Confidence::Medium,
        notes: vec!["UxROM: $8000 switches, $C000 fixed".into()],
        game: None,
    }))
}

fn probe_cnrom(d: &mut Dumper) -> Result<Option<Detection>> {
    d.reset()?;
    let prg = d.read_cpu_raw(0x8000, 0x8000)?;
    let c0 = d.read_ppu(0x0000, 0x100)?;
    if let Some(i) = prg.iter().position(|&b| b == 1) {
        d.write_cpu(0x8000 + i as u16, &[1])?;
    } else {
        d.write_cpu(0x8000, &[1])?;
    }
    let c1 = d.read_ppu(0x0000, 0x100)?;
    if c0 == c1 {
        return Ok(None);
    }
    Ok(Some(Detection {
        mapper: 3,
        mapper_name: "CNROM",
        prg_size: 32 * 1024,
        chr_size: 32 * 1024,
        chr_ram_size: -1,
        battery: false,
        confidence: Confidence::Medium,
        notes: vec!["CNROM: CHR bank switches".into()],
        game: None,
    }))
}

fn probe_axrom(d: &mut Dumper, chr_ram: bool) -> Result<Option<Detection>> {
    d.reset()?;
    let before = d.read_cpu_raw(0x8000, 0x100)?;
    d.write_cpu(0x8000, &[1])?;
    let after = d.read_cpu_raw(0x8000, 0x100)?;
    if after == before {
        return Ok(None);
    }
    let low = d.read_cpu_raw(0x8000, 0x100)?;
    let high = d.read_cpu_raw(0xC000, 0x100)?;
    d.write_cpu(0x8000, &[0])?;
    let low0 = d.read_cpu_raw(0x8000, 0x100)?;
    let high0 = d.read_cpu_raw(0xC000, 0x100)?;
    if low == low0 || high == high0 {
        return Ok(None);
    }
    Ok(Some(Detection {
        mapper: 7,
        mapper_name: "AxROM",
        prg_size: 128 * 1024,
        chr_size: if chr_ram { 0 } else { 8 * 1024 },
        chr_ram_size: if chr_ram { 8 * 1024 } else { -1 },
        battery: false,
        confidence: Confidence::Medium,
        notes: vec!["AxROM: 32K PRG banking".into()],
        game: None,
    }))
}

fn estimate_nrom_prg_size(d: &mut Dumper) -> Result<usize> {
    let low = d.read_cpu_raw(0x8000, 0x100)?;
    let high = d.read_cpu_raw(0xC000, 0x100)?;
    let a = d.read_cpu_raw(0x8000, 0x200)?;
    let b = d.read_cpu_raw(0x9000, 0x200)?;
    if a == b {
        bail!("PRG A12/A13 look stuck. Clean contacts and reseat the cart before dumping.");
    }
    if low == high {
        Ok(16 * 1024)
    } else {
        Ok(32 * 1024)
    }
}

fn estimate_nrom_chr_size(_d: &mut Dumper) -> Result<usize> {
    Ok(8 * 1024)
}

fn probe_prg_ram(d: &mut Dumper) -> Result<bool> {
    let _ = d.write_cpu(0xA001, &[0x80]);
    let orig = d.read_cpu_raw(0x6000, 8)?;
    let pat = [0x5A, 0xA5, 0x3C, 0xC3, 0x11, 0x22, 0x33, 0x44];
    d.write_cpu(0x6000, &pat)?;
    let readback = d.read_cpu_raw(0x6000, 8)?;
    let ok = readback == pat;
    let _ = d.write_cpu(0x6000, &orig);
    Ok(ok)
}

pub fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in data {
        crc ^= u32::from(b);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

fn crc32_concat(parts: &[&[u8]]) -> u32 {
    let mut all = Vec::new();
    for p in parts {
        all.extend_from_slice(p);
    }
    crc32(&all)
}

pub fn print_detection(det: &Detection) {
    println!("=== Autodetect ===");
    if let Some(g) = &det.game {
        println!("Game:     {} ({})", g.name, g.region);
    } else {
        println!("Game:     (unknown — dumping by mapper heuristics)");
    }
    println!(
        "Mapper:   #{} ({})  confidence={}",
        det.mapper, det.mapper_name, det.confidence
    );
    println!("PRG:      {}KB", det.prg_size / 1024);
    if det.chr_size == 0 {
        println!(
            "CHR:      RAM{}",
            if det.chr_ram_size > 0 {
                format!(" {}KB", det.chr_ram_size as usize / 1024)
            } else {
                String::new()
            }
        );
    } else {
        println!("CHR:      {}KB ROM", det.chr_size / 1024);
    }
    println!("Battery:  {}", det.battery);
    for n in &det.notes {
        println!("  - {n}");
    }
}

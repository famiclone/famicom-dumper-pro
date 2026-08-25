//! Shared dump / detect operations used by CLI and GUI.

use crate::detect::{self, Confidence, Detection};
use crate::dumper::Dumper;
use crate::gamedb;
use crate::mappers::{self, Mapper};
use crate::nes;
use anyhow::Result;
use std::path::{Path, PathBuf};

pub type LogFn<'a> = dyn FnMut(String) + 'a;

fn emit(out: &mut LogFn<'_>, msg: String) {
    out(msg);
}

pub fn reset(dumper: &mut Dumper, out: &mut LogFn<'_>) -> Result<()> {
    emit(out, "Reset...".to_string());
    dumper.reset()?;
    emit(out, "Reset OK".to_string());
    Ok(())
}

#[derive(Debug, Clone)]
pub struct DumpOptions {
    pub mapper: String,
    pub file: std::path::PathBuf,
    pub prg_size: i32,
    pub chr_size: i32,
    pub prg_ram_size: i32,
    pub prg_nvram_size: i32,
    pub chr_ram_size: i32,
    pub chr_nvram_size: i32,
    pub battery: bool,
}

impl Default for DumpOptions {
    fn default() -> Self {
        Self {
            mapper: "0".to_string(),
            file: PathBuf::from("output.nes"),
            prg_size: -1,
            chr_size: -1,
            prg_ram_size: -1,
            prg_nvram_size: -1,
            chr_ram_size: -1,
            chr_nvram_size: -1,
            battery: false,
        }
    }
}

pub fn detect_cart(dumper: &mut Dumper, out: &mut LogFn<'_>) -> Result<Detection> {
    emit(out, "Autodetecting cartridge...".to_string());
    let det = detect::detect(dumper)?;
    for line in detection_lines(&det) {
        emit(out, line);
    }
    if det.confidence == Confidence::Low {
        emit(
            out,
            "WARNING: low confidence — verify mapper manually if the dump looks wrong.".to_string(),
        );
    }
    Ok(det)
}

pub fn detection_lines(det: &Detection) -> Vec<String> {
    let mut lines = Vec::new();
    lines.push("=== Autodetect ===".to_string());
    if let Some(g) = &det.game {
        lines.push(format!("Game:     {} ({})", g.name, g.region));
    } else {
        lines.push("Game:     (unknown — dumping by mapper heuristics)".to_string());
    }
    lines.push(format!(
        "Mapper:   #{} ({})  confidence={}",
        det.mapper, det.mapper_name, det.confidence
    ));
    lines.push(format!("PRG:      {}KB", det.prg_size / 1024));
    if det.chr_size == 0 {
        lines.push(format!(
            "CHR:      RAM{}",
            if det.chr_ram_size > 0 {
                format!(" {}KB", det.chr_ram_size as usize / 1024)
            } else {
                String::new()
            }
        ));
    } else {
        lines.push(format!("CHR:      {}KB ROM", det.chr_size / 1024));
    }
    lines.push(format!("Battery:  {}", det.battery));
    for n in &det.notes {
        lines.push(format!("  - {n}"));
    }
    lines
}

/// Suggested `.nes` file name from detection (game title when known).
pub fn suggested_filename(det: &Detection) -> String {
    if let Some(g) = &det.game {
        return format!(
            "{}.nes",
            gamedb::sanitize_filename_stem(&gamedb::display_title(g))
        );
    }
    // Only use profile→name for positive mapper IDs (not NROM fallback).
    if det.mapper != 0 && det.confidence == Confidence::High {
        match gamedb::lookup_profile(
            det.mapper,
            det.prg_size,
            det.chr_size,
            det.chr_ram_size,
            det.battery,
        ) {
            gamedb::ProfileMatch::Exact(g) => {
                return format!(
                    "{}.nes",
                    gamedb::sanitize_filename_stem(&gamedb::display_title(&g))
                );
            }
            gamedb::ProfileMatch::Ambiguous(list) if list.len() <= 2 => {
                let joined = list
                    .iter()
                    .map(|g| g.name)
                    .collect::<Vec<_>>()
                    .join(" or ");
                return format!(
                    "{}.nes",
                    gamedb::sanitize_filename_stem(&format!("{joined} ({})", list[0].region))
                );
            }
            _ => {}
        }
    }
    let chr = if det.chr_size == 0 { "chrram" } else { "chr" };
    format!(
        "{}_{}k_{}.nes",
        det.mapper_name.to_ascii_lowercase(),
        det.prg_size / 1024,
        chr
    )
}

pub fn game_label(det: &Detection) -> String {
    if let Some(g) = &det.game {
        return gamedb::display_title(g);
    }
    if det.mapper != 0 && det.confidence == Confidence::High {
        if let gamedb::ProfileMatch::Ambiguous(list) =
            gamedb::lookup_profile(
                det.mapper,
                det.prg_size,
                det.chr_size,
                det.chr_ram_size,
                det.battery,
            )
        {
            let names: Vec<&str> = list.iter().map(|g| g.name).collect();
            return format!("? {}", names.join(" / "));
        }
    }
    format!("{} · {}KB", det.mapper_name, det.prg_size / 1024)
}

pub fn dump_auto(dumper: &mut Dumper, file: &Path, out: &mut LogFn<'_>) -> Result<Detection> {
    let det = detect_cart(dumper, out)?;
    dump_from_detection(dumper, &det, file, out)?;
    Ok(det)
}

pub fn dump_from_detection(
    dumper: &mut Dumper,
    det: &Detection,
    file: &Path,
    out: &mut LogFn<'_>,
) -> Result<()> {
    reset(dumper, out)?;
    let opts = DumpOptions {
        mapper: det.mapper.to_string(),
        file: file.to_path_buf(),
        prg_size: det.prg_size as i32,
        chr_size: det.chr_size as i32,
        prg_ram_size: -1,
        prg_nvram_size: -1,
        chr_ram_size: det.chr_ram_size,
        chr_nvram_size: -1,
        battery: det.battery,
    };
    dump(dumper, &opts, out)?;
    report_fingerprint(file, det.game.as_ref().map(|g| g.name), out);
    // Upgrade identity from full PRG CRC when possible.
    if let Ok(bytes) = std::fs::read(file) {
        if let Ok(report_game) = post_dump_game_name(&bytes) {
            emit(out, format!("Identified: {report_game}"));
        }
    }
    Ok(())
}

fn post_dump_game_name(bytes: &[u8]) -> Result<String> {
    if bytes.len() < 16 || &bytes[0..4] != b"NES\x1a" {
        anyhow::bail!("not ines");
    }
    let prg_banks = bytes[4] as usize;
    let prg_end = 16 + prg_banks * 0x4000;
    if prg_end > bytes.len() {
        anyhow::bail!("truncated");
    }
    let prg = &bytes[16..prg_end];
    let chr_banks = bytes[5] as usize;
    let chr = if chr_banks > 0 && prg_end + chr_banks * 0x2000 <= bytes.len() {
        &bytes[prg_end..prg_end + chr_banks * 0x2000]
    } else {
        &[][..]
    };
    if let Some(g) = detect::identify_after_dump(prg, chr) {
        Ok(gamedb::display_title(&g))
    } else {
        anyhow::bail!("unknown")
    }
}

pub fn dump(dumper: &mut Dumper, opts: &DumpOptions, out: &mut LogFn<'_>) -> Result<()> {
    let mapper = mappers::find_mapper(&opts.mapper)?;
    log_mapper(&*mapper, out);

    let mut prg_ram_size = opts.prg_ram_size;
    let mut prg_nvram_size = opts.prg_nvram_size;
    let mut chr_ram_size = opts.chr_ram_size;
    let mut chr_nvram_size = opts.chr_nvram_size;
    if prg_ram_size < 0 {
        prg_ram_size = mapper.default_prg_ram_size();
    }
    if chr_ram_size < 0 {
        chr_ram_size = mapper.default_chr_ram_size();
    }
    if prg_nvram_size < 0 {
        prg_nvram_size = mapper.default_prg_nvram_size();
    }
    if chr_nvram_size < 0 {
        chr_nvram_size = mapper.default_chr_nvram_size();
    }

    emit(out, "Dumping...".to_string());
    let prg_size = if opts.prg_size >= 0 {
        opts.prg_size as usize
    } else {
        mapper.default_prg_size()
    };
    let chr_size = if opts.chr_size >= 0 {
        opts.chr_size as usize
    } else {
        mapper.default_chr_size()
    };

    let mut prg = Vec::new();
    let mut chr = Vec::new();
    if prg_size > 0 {
        emit(out, format!("PRG memory size: {}KB", prg_size / 1024));
        let vectors = if mapper.number() == 0 {
            dumper.read_interrupt_vectors_reliable().ok()
        } else {
            None
        };
        prg = mapper.dump_prg(dumper, prg_size)?;
        if let Some(v) = vectors {
            crate::dumper::Dumper::patch_prg_vectors(&mut prg, &v);
        }
        while prg.len() % 0x4000 != 0 {
            prg.push(0);
        }
    }
    if chr_size > 0 {
        emit(out, format!("CHR memory size: {}KB", chr_size / 1024));
        chr = mapper.dump_chr(dumper, chr_size)?;
        while !chr.is_empty() && chr.len() % 0x2000 != 0 {
            chr.push(0);
        }
    } else if mapper.number() == 4 || mapper.number() == 1 {
        emit(
            out,
            "CHR ROM size: 0 (CHR-RAM game — use --chr-ram-size if needed)".to_string(),
        );
    }
    let mirroring = mapper.get_mirroring(dumper)?;
    emit(out, format!("Mirroring: {mirroring}"));

    if prg.len() >= 6 {
        let nmi = u16::from_le_bytes([prg[prg.len() - 6], prg[prg.len() - 5]]);
        let reset = u16::from_le_bytes([prg[prg.len() - 4], prg[prg.len() - 3]]);
        let irq = u16::from_le_bytes([prg[prg.len() - 2], prg[prg.len() - 1]]);
        emit(
            out,
            format!("Vectors: NMI=${nmi:04X} RESET=${reset:04X} IRQ=${irq:04X}"),
        );
        if reset < 0x8000 {
            emit(
                out,
                format!(
                    "WARNING: RESET vector ${reset:04X} is outside PRG ROM — dump is likely bad."
                ),
            );
            emit(
                out,
                "         Reseat the cartridge and try again; check contacts/cleaning.".to_string(),
            );
        }
    }

    warn_prg_address_mirrors(&prg, out);

    nes::save_rom(
        &opts.file,
        mapper.number(),
        mapper.submapper(),
        mirroring,
        opts.battery,
        prg,
        chr,
        prg_ram_size,
        prg_nvram_size,
        chr_ram_size,
        chr_nvram_size,
    )?;
    emit(out, format!("Saved {}", opts.file.display()));
    Ok(())
}

fn report_fingerprint(file: &Path, known_name: Option<&str>, out: &mut LogFn<'_>) {
    let Ok(bytes) = std::fs::read(file) else {
        return;
    };
    if bytes.len() <= 16 || &bytes[0..4] != b"NES\x1a" {
        return;
    }
    let prg_banks = bytes[4] as usize;
    let chr_banks = bytes[5] as usize;
    let prg_end = 16 + prg_banks * 0x4000;
    if prg_end > bytes.len() {
        return;
    }
    let prg = &bytes[16..prg_end];
    let chr = if chr_banks > 0 && prg_end + chr_banks * 0x2000 <= bytes.len() {
        &bytes[prg_end..prg_end + chr_banks * 0x2000]
    } else {
        &[][..]
    };
    let prg_crc = detect::crc32(prg);
    emit(out, format!("PRG CRC32: 0x{prg_crc:08X}"));
    if let Some(g) = detect::identify_after_dump(prg, chr) {
        emit(out, format!("Game DB match: {} ({})", g.name, g.region));
    } else if let Some(name) = known_name {
        emit(out, gamedb::suggest_signature_line(name, 0, prg_crc));
    } else {
        emit(
            out,
            format!("(unknown game — add to gamedb with prg_crc=Some(0x{prg_crc:08X}))"),
        );
    }
}

fn log_mapper(mapper: &dyn Mapper, out: &mut LogFn<'_>) {
    if mapper.number() >= 0 {
        let sub = if mapper.submapper() > 0 {
            format!(".{}", mapper.submapper())
        } else {
            String::new()
        };
        emit(
            out,
            format!(
                "Using mapper: #{}{} ({})",
                mapper.number(),
                sub,
                mapper.name()
            ),
        );
    } else {
        emit(out, format!("Using UNIF mapper: {}", mapper.name()));
    }
}

fn warn_prg_address_mirrors(prg: &[u8], out: &mut LogFn<'_>) {
    if prg.len() < 0x4000 {
        return;
    }
    let mut bad_halves = 0;
    for (half_name, base) in [("low $8000-$BFFF", 0usize), ("high $C000-$FFFF", 0x4000usize)] {
        if base + 0x4000 > prg.len() {
            continue;
        }
        let p0 = &prg[base..base + 0x1000];
        let same_a12 = p0 == &prg[base + 0x1000..base + 0x2000];
        let same_a13 = p0 == &prg[base + 0x2000..base + 0x3000];
        if same_a12 || same_a13 {
            bad_halves += 1;
            emit(
                out,
                format!(
                    "WARNING: {half_name} looks mirrored every 4KiB (PRG A12/A13 likely not contacting)."
                ),
            );
        }
    }
    if bad_halves > 0 {
        emit(
            out,
            "         Gray screen in emulators is expected until this is fixed.".to_string(),
        );
        emit(
            out,
            "         Clean cartridge edge contacts, reseat firmly, retry dump.".to_string(),
        );
    }
}

pub fn parse_size(size: Option<&str>) -> Result<i32> {
    let Some(size) = size else {
        return Ok(-1);
    };
    if size.is_empty() {
        return Ok(-1);
    }
    let mut s = size.to_ascii_uppercase();
    let mut mul = 1i32;
    while s.contains('K') {
        s = s.replace('K', "");
        mul = mul.saturating_mul(1024);
    }
    while s.contains('M') {
        s = s.replace('M', "");
        mul = mul.saturating_mul(1024 * 1024);
    }
    let n: i32 = s
        .parse()
        .map_err(|_| anyhow::anyhow!("Invalid size: {size}"))?;
    Ok(n.saturating_mul(mul))
}

pub fn parse_addr(s: &str) -> Result<u16> {
    let s = s.trim();
    if let Some(hex) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        return Ok(u16::from_str_radix(hex, 16)?);
    }
    if let Some(hex) = s.strip_prefix('$') {
        return Ok(u16::from_str_radix(hex, 16)?);
    }
    Ok(s.parse()?)
}

pub fn read_prg_ram(
    dumper: &mut Dumper,
    mapper_name: &str,
    file: &Path,
    out: &mut LogFn<'_>,
) -> Result<()> {
    let mapper = mappers::find_mapper(mapper_name)?;
    log_mapper(&*mapper, out);
    mapper.enable_prg_ram(dumper)?;
    emit(out, "Reading PRG RAM...".to_string());
    let prgram = dumper.read_cpu(0x6000, 0x2000)?;
    std::fs::write(file, &prgram)?;
    emit(out, format!("Saved {}", file.display()));
    let _ = dumper.read_cpu(0, 1);
    reset(dumper, out)?;
    Ok(())
}

pub fn write_prg_ram(
    dumper: &mut Dumper,
    mapper_name: &str,
    file: &Path,
    out: &mut LogFn<'_>,
) -> Result<()> {
    let mapper = mappers::find_mapper(mapper_name)?;
    log_mapper(&*mapper, out);
    mapper.enable_prg_ram(dumper)?;
    emit(out, "Writing PRG RAM...".to_string());
    let prgram = std::fs::read(file)?;
    dumper.write_cpu(0x6000, &prgram)?;
    emit(out, "PRG RAM write OK".to_string());
    let _ = dumper.read_cpu(0, 1);
    reset(dumper, out)?;
    Ok(())
}

pub fn probe(
    dumper: &mut Dumper,
    address: &str,
    length: usize,
    samples: usize,
    out: &mut LogFn<'_>,
) -> Result<()> {
    let addr = parse_addr(address)?;
    emit(
        out,
        format!("Probing CPU ${addr:04X} len={length}, {samples} raw samples..."),
    );
    let mut counts: Vec<(Vec<u8>, usize)> = Vec::new();
    for _ in 0..samples {
        let data = dumper.read_cpu_raw(addr, length)?;
        if let Some((_, n)) = counts.iter_mut().find(|(v, _)| *v == data) {
            *n += 1;
        } else {
            counts.push((data, 1));
        }
    }
    counts.sort_by(|a, b| b.1.cmp(&a.1));
    for (i, (data, n)) in counts.iter().take(10).enumerate() {
        let hex: String = data
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<Vec<_>>()
            .join(" ");
        let mut line = format!("#{i} count={n}/{samples} bytes=[{hex}]");
        if length >= 6 {
            let nmi = u16::from_le_bytes([data[0], data[1]]);
            let reset = u16::from_le_bytes([data[2], data[3]]);
            let irq = u16::from_le_bytes([data[4], data[5]]);
            line.push_str(&format!(
                "  NMI=${nmi:04X} RESET=${reset:04X} IRQ=${irq:04X}"
            ));
        }
        emit(out, line);
    }
    Ok(())
}

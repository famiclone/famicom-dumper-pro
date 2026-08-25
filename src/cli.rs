use crate::detect::{self, Confidence};
use crate::dumper::{connect, Dumper};
use crate::fds;
use crate::gamedb;
use crate::mappers::{self, Mapper};
use crate::nes;
use anyhow::{bail, Result};
use clap::{Parser, Subcommand};
use std::path::PathBuf;

#[derive(Parser, Debug)]
#[command(
    name = "famicom-dumper",
    about = "Rust client for Famicom/NES Dumper/Programmer (macOS-first)",
    version
)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Commands,

    /// Serial port path, or "auto"
    #[arg(long, global = true, default_value = "auto")]
    pub port: String,

    /// Simulate reset before the command
    #[arg(long, global = true)]
    pub reset: bool,
}

#[derive(Subcommand, Debug)]
pub enum Commands {
    /// List available mappers
    ListMappers,
    /// Dump cartridge to .nes / .bin (`-m auto` = detect mapper/sizes first)
    Dump {
        /// Mapper number/name, or `auto` to probe the cart
        #[arg(long, short = 'm', default_value = "0")]
        mapper: String,
        #[arg(long, short = 'f', default_value = "output.nes")]
        file: PathBuf,
        #[arg(long = "prg-size")]
        prg_size: Option<String>,
        #[arg(long = "chr-size")]
        chr_size: Option<String>,
        #[arg(long = "prg-ram-size")]
        prg_ram_size: Option<String>,
        #[arg(long = "chr-ram-size")]
        chr_ram_size: Option<String>,
        #[arg(long = "prg-nvram-size")]
        prg_nvram_size: Option<String>,
        #[arg(long = "chr-nvram-size")]
        chr_nvram_size: Option<String>,
        #[arg(long)]
        battery: bool,
    },
    /// Autodetect mapper / sizes / known game (no dump)
    Detect,
    /// Autodetect then dump (same as `dump -m auto`)
    DumpAuto {
        #[arg(long, short = 'f', default_value = "output.nes")]
        file: PathBuf,
    },
    /// Simulate reset only
    Reset,
    /// Read PRG RAM (save game)
    ReadPrgRam {
        #[arg(long, short = 'm', default_value = "0")]
        mapper: String,
        #[arg(long, short = 'f', default_value = "savegame.sav")]
        file: PathBuf,
    },
    /// Write PRG RAM
    WritePrgRam {
        #[arg(long, short = 'm', default_value = "0")]
        mapper: String,
        #[arg(long, short = 'f', required = true)]
        file: PathBuf,
    },
    /// Dump FDS disk side(s)
    DumpFds {
        #[arg(long, short = 'f', default_value = "output.fds")]
        file: PathBuf,
        #[arg(long = "fds-sides", default_value_t = 1)]
        sides: u8,
        #[arg(long = "fds-no-header")]
        no_header: bool,
        #[arg(long = "fds-dump-hidden")]
        dump_hidden: bool,
    },
    /// List candidate serial ports (macOS/Linux)
    ListPorts,
    /// Sample CPU bytes repeatedly (debug bad dumps)
    Probe {
        /// CPU address (hex or decimal), default $FFFA
        #[arg(long, default_value = "0xFFFA")]
        address: String,
        /// Bytes to read
        #[arg(long, default_value_t = 6)]
        length: usize,
        /// Number of raw samples
        #[arg(long, default_value_t = 50)]
        samples: usize,
    },
}

pub fn run() -> Result<()> {
    let cli = Cli::parse();
    match &cli.command {
        Commands::ListMappers => {
            list_mappers();
            return Ok(());
        }
        Commands::ListPorts => {
            for p in crate::serial::list_candidate_ports() {
                println!("{p}");
            }
            return Ok(());
        }
        _ => {}
    }

    let port = if cli.port == "auto" {
        None
    } else {
        Some(cli.port.as_str())
    };
    let mut dumper = connect(port)?;

    if cli.reset {
        do_reset(&mut dumper)?;
    }

    match cli.command {
        Commands::Reset => {
            if !cli.reset {
                do_reset(&mut dumper)?;
            }
        }
        Commands::Dump {
            mapper,
            file,
            prg_size,
            chr_size,
            prg_ram_size,
            chr_ram_size,
            prg_nvram_size,
            chr_nvram_size,
            battery,
        } => {
            if mapper.eq_ignore_ascii_case("auto") {
                dump_auto(&mut dumper, &file)?;
            } else {
                dump(
                    &mut dumper,
                    &mapper,
                    &file,
                    parse_size(prg_size.as_deref())?,
                    parse_size(chr_size.as_deref())?,
                    parse_size(prg_ram_size.as_deref())?,
                    parse_size(prg_nvram_size.as_deref())?,
                    parse_size(chr_ram_size.as_deref())?,
                    parse_size(chr_nvram_size.as_deref())?,
                    battery,
                )?;
            }
        }
        Commands::Detect => {
            let det = detect::detect(&mut dumper)?;
            detect::print_detection(&det);
            if det.confidence == Confidence::Low {
                eprintln!("WARNING: low confidence — verify mapper manually if the dump looks wrong.");
            }
        }
        Commands::DumpAuto { file } => {
            dump_auto(&mut dumper, &file)?;
        }
        Commands::ReadPrgRam { mapper, file } => {
            read_prg_ram(&mut dumper, &mapper, &file)?;
        }
        Commands::WritePrgRam { mapper, file } => {
            write_prg_ram(&mut dumper, &mapper, &file)?;
        }
        Commands::DumpFds {
            file,
            sides,
            no_header,
            dump_hidden,
        } => {
            fds::dump_fds(&mut dumper, &file, sides, dump_hidden, !no_header)?;
        }
        Commands::Probe {
            address,
            length,
            samples,
        } => {
            probe(&mut dumper, &address, length, samples)?;
        }
        Commands::ListMappers | Commands::ListPorts => unreachable!(),
    }

    println!("Done.");
    Ok(())
}

fn list_mappers() {
    let mut mappers = mappers::all_mappers();
    mappers.sort_by_key(|m| (m.number(), m.submapper(), m.name().to_string()));
    println!(
        "{:<8} {:<4} {}",
        "Number", "Sub", "Name"
    );
    for m in mappers {
        let num = if m.number() >= 0 {
            format!("{}", m.number())
        } else {
            "-".into()
        };
        println!("{:<8} {:<4} {}", num, m.submapper(), m.name());
    }
}

fn do_reset(dumper: &mut Dumper) -> Result<()> {
    print!("Reset... ");
    dumper.reset()?;
    println!("OK");
    Ok(())
}

fn dump_auto(dumper: &mut Dumper, file: &PathBuf) -> Result<()> {
    println!("Autodetecting cartridge...");
    let det = detect::detect(dumper)?;
    detect::print_detection(&det);
    if det.confidence == Confidence::Low {
        eprintln!("WARNING: low confidence — verify result carefully.");
    }

    do_reset(dumper)?;
    dump(
        dumper,
        &det.mapper.to_string(),
        file,
        det.prg_size as i32,
        det.chr_size as i32,
        -1,
        -1,
        det.chr_ram_size,
        -1,
        det.battery,
    )?;

    // Post-dump fingerprint for game DB learning / confirmation.
    if let Ok(bytes) = std::fs::read(file) {
        if bytes.len() > 16 && &bytes[0..4] == b"NES\x1a" {
            let prg_banks = bytes[4] as usize;
            let chr_banks = bytes[5] as usize;
            let prg_end = 16 + prg_banks * 0x4000;
            if prg_end <= bytes.len() {
                let prg = &bytes[16..prg_end];
                let chr = if chr_banks > 0 && prg_end + chr_banks * 0x2000 <= bytes.len() {
                    &bytes[prg_end..prg_end + chr_banks * 0x2000]
                } else {
                    &[][..]
                };
                let prg_crc = detect::crc32(prg);
                println!("PRG CRC32: 0x{prg_crc:08X}");
                if let Some(g) = detect::identify_after_dump(prg, chr) {
                    println!("Game DB match: {} ({})", g.name, g.region);
                } else if let Some(g) = &det.game {
                    println!("{}", gamedb::suggest_signature_line(g.name, 0, prg_crc));
                } else {
                    println!(
                        "(unknown game — add to src/gamedb.rs with prg_crc=Some(0x{prg_crc:08X}))"
                    );
                }
            }
        }
    }
    Ok(())
}

fn dump(
    dumper: &mut Dumper,
    mapper_name: &str,
    file: &PathBuf,
    prg_size: i32,
    chr_size: i32,
    mut prg_ram_size: i32,
    mut prg_nvram_size: i32,
    mut chr_ram_size: i32,
    mut chr_nvram_size: i32,
    battery: bool,
) -> Result<()> {
    let mapper = mappers::find_mapper(mapper_name)?;
    print_mapper(&*mapper);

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

    println!("Dumping...");
    let prg_size = if prg_size >= 0 {
        prg_size as usize
    } else {
        mapper.default_prg_size()
    };
    let chr_size = if chr_size >= 0 {
        chr_size as usize
    } else {
        mapper.default_chr_size()
    };

    let mut prg = Vec::new();
    let mut chr = Vec::new();
    if prg_size > 0 {
        println!("PRG memory size: {}KB", prg_size / 1024);
        // NROM-only: $FFxx bus ghosting. Do NOT patch mapper dumps (MMC3 etc.).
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
        println!("CHR memory size: {}KB", chr_size / 1024);
        match mapper.dump_chr(dumper, chr_size) {
            Ok(data) => chr = data,
            Err(err) => {
                bail!("{err}");
            }
        }
        while !chr.is_empty() && chr.len() % 0x2000 != 0 {
            chr.push(0);
        }
    } else if mapper.number() == 4 || mapper.number() == 1 {
        println!("CHR ROM size: 0 (CHR-RAM game — use --chr-ram-size if needed)");
    }
    let mirroring = mapper.get_mirroring(dumper)?;
    println!("Mirroring: {mirroring}");

    if prg.len() >= 6 {
        let nmi = u16::from_le_bytes([prg[prg.len() - 6], prg[prg.len() - 5]]);
        let reset = u16::from_le_bytes([prg[prg.len() - 4], prg[prg.len() - 3]]);
        let irq = u16::from_le_bytes([prg[prg.len() - 2], prg[prg.len() - 1]]);
        println!("Vectors: NMI=${nmi:04X} RESET=${reset:04X} IRQ=${irq:04X}");
        if reset < 0x8000 {
            eprintln!(
                "WARNING: RESET vector ${reset:04X} is outside PRG ROM — dump is likely bad (gray screen in emulators)."
            );
            eprintln!("         Reseat the cartridge and try again; check contacts/cleaning.");
        }
    }

    warn_prg_address_mirrors(&prg);

    nes::save_rom(
        file,
        mapper.number(),
        mapper.submapper(),
        mirroring,
        battery,
        prg,
        chr,
        prg_ram_size,
        prg_nvram_size,
        chr_ram_size,
        chr_nvram_size,
    )?;
    Ok(())
}

fn read_prg_ram(dumper: &mut Dumper, mapper_name: &str, file: &PathBuf) -> Result<()> {
    let mapper = mappers::find_mapper(mapper_name)?;
    print_mapper(&*mapper);
    mapper.enable_prg_ram(dumper)?;
    print!("Reading PRG RAM... ");
    let prgram = dumper.read_cpu(0x6000, 0x2000)?;
    println!("OK");
    print!("Saving to {}... ", file.display());
    std::fs::write(file, &prgram)?;
    println!("OK");
    let _ = dumper.read_cpu(0, 1); // avoid corruption
    do_reset(dumper)?;
    Ok(())
}

fn write_prg_ram(dumper: &mut Dumper, mapper_name: &str, file: &PathBuf) -> Result<()> {
    let mapper = mappers::find_mapper(mapper_name)?;
    print_mapper(&*mapper);
    mapper.enable_prg_ram(dumper)?;
    print!("Writing PRG RAM... ");
    let prgram = std::fs::read(file)?;
    dumper.write_cpu(0x6000, &prgram)?;
    println!("OK");
    let _ = dumper.read_cpu(0, 1);
    do_reset(dumper)?;
    Ok(())
}

fn print_mapper(mapper: &dyn Mapper) {
    if mapper.number() >= 0 {
        let sub = if mapper.submapper() > 0 {
            format!(".{}", mapper.submapper())
        } else {
            String::new()
        };
        println!(
            "Using mapper: #{}{} ({})",
            mapper.number(),
            sub,
            mapper.name()
        );
    } else {
        println!("Using UNIF mapper: {}", mapper.name());
    }
}

fn warn_prg_address_mirrors(prg: &[u8]) {
    if prg.len() < 0x4000 {
        return;
    }
    // Detect stuck PRG A12/A13: 4KiB pages repeating inside a 16KiB half.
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
            eprintln!(
                "WARNING: {half_name} looks mirrored every 4KiB (PRG A12/A13 likely not contacting)."
            );
        }
    }
    if bad_halves > 0 {
        eprintln!("         Gray screen in emulators is expected until this is fixed.");
        eprintln!("         Clean cartridge edge contacts, reseat firmly, retry dump.");
    }
}

fn parse_size(size: Option<&str>) -> Result<i32> {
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

fn parse_addr(s: &str) -> Result<u16> {
    let s = s.trim();
    if let Some(hex) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        return Ok(u16::from_str_radix(hex, 16)?);
    }
    if let Some(hex) = s.strip_prefix('$') {
        return Ok(u16::from_str_radix(hex, 16)?);
    }
    Ok(s.parse()?)
}

fn probe(dumper: &mut Dumper, address: &str, length: usize, samples: usize) -> Result<()> {
    let addr = parse_addr(address)?;
    println!("Probing CPU ${addr:04X} len={length}, {samples} raw samples...");
    let mut counts: Vec<(Vec<u8>, usize)> = Vec::new();
    for i in 0..samples {
        let data = dumper.read_cpu_raw(addr, length)?;
        if let Some((_, n)) = counts.iter_mut().find(|(v, _)| *v == data) {
            *n += 1;
        } else {
            counts.push((data, 1));
        }
        if (i + 1) % 10 == 0 {
            print!(".");
            let _ = std::io::Write::flush(&mut std::io::stdout());
        }
    }
    println!();
    counts.sort_by(|a, b| b.1.cmp(&a.1));
    for (i, (data, n)) in counts.iter().take(10).enumerate() {
        let hex: String = data.iter().map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(" ");
        print!("#{i} count={n}/{samples} bytes=[{hex}]");
        if length >= 6 {
            let nmi = u16::from_le_bytes([data[0], data[1]]);
            let reset = u16::from_le_bytes([data[2], data[3]]);
            let irq = u16::from_le_bytes([data[4], data[5]]);
            print!("  NMI=${nmi:04X} RESET=${reset:04X} IRQ=${irq:04X}");
        }
        println!();
    }
    Ok(())
}

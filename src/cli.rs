//! CLI frontend for the famicom-dumper library.

use famicom_dumper::dumper::connect_with_log;
use famicom_dumper::fds;
use famicom_dumper::mappers;
use famicom_dumper::ops::{self, DumpOptions};
use famicom_dumper::serial;
use anyhow::Result;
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
    /// Check cartridge contacts + print CHR/vector quality hints
    Check,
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
        #[arg(long, default_value = "0xFFFA")]
        address: String,
        #[arg(long, default_value_t = 6)]
        length: usize,
        #[arg(long, default_value_t = 50)]
        samples: usize,
    },
}

fn stdout_log() -> impl FnMut(String) {
    |msg| println!("{msg}")
}

pub fn run() -> Result<()> {
    let cli = Cli::parse();
    match &cli.command {
        Commands::ListMappers => {
            list_mappers();
            return Ok(());
        }
        Commands::ListPorts => {
            for p in serial::list_candidate_ports() {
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
    let mut log = stdout_log();
    let mut dumper = connect_with_log(port, &mut log)?;

    if cli.reset {
        ops::reset(&mut dumper, &mut log)?;
    }

    match cli.command {
        Commands::Reset => {
            if !cli.reset {
                ops::reset(&mut dumper, &mut log)?;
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
                ops::dump_auto(&mut dumper, &file, &mut log)?;
            } else {
                let opts = DumpOptions {
                    mapper,
                    file,
                    prg_size: ops::parse_size(prg_size.as_deref())?,
                    chr_size: ops::parse_size(chr_size.as_deref())?,
                    prg_ram_size: ops::parse_size(prg_ram_size.as_deref())?,
                    prg_nvram_size: ops::parse_size(prg_nvram_size.as_deref())?,
                    chr_ram_size: ops::parse_size(chr_ram_size.as_deref())?,
                    chr_nvram_size: ops::parse_size(chr_nvram_size.as_deref())?,
                    battery,
                };
                ops::dump(&mut dumper, &opts, &mut log)?;
            }
        }
        Commands::Detect => {
            ops::detect_cart(&mut dumper, &mut log)?;
        }
        Commands::DumpAuto { file } => {
            ops::dump_auto(&mut dumper, &file, &mut log)?;
        }
        Commands::Check => {
            let report = famicom_dumper::preview::check_contacts(&mut dumper)?;
            for line in report.summary_lines() {
                println!("{line}");
            }
            if !report.ok {
                eprintln!("Cartridge contacts / bus look bad — clean & reseat before dumping.");
            }
        }
        Commands::ReadPrgRam { mapper, file } => {
            ops::read_prg_ram(&mut dumper, &mapper, &file, &mut log)?;
        }
        Commands::WritePrgRam { mapper, file } => {
            ops::write_prg_ram(&mut dumper, &mapper, &file, &mut log)?;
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
            ops::probe(&mut dumper, &address, length, samples, &mut log)?;
        }
        Commands::ListMappers | Commands::ListPorts => unreachable!(),
    }

    println!("Done.");
    Ok(())
}

fn list_mappers() {
    let mut mappers = mappers::all_mappers();
    mappers.sort_by_key(|m| (m.number(), m.submapper(), m.name().to_string()));
    println!("{:<8} {:<4} {}", "Number", "Sub", "Name");
    for m in mappers {
        let num = if m.number() >= 0 {
            format!("{}", m.number())
        } else {
            "-".into()
        };
        println!("{:<8} {:<4} {}", num, m.submapper(), m.name());
    }
}

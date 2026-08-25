//! CHR tile preview + cartridge contact / dump quality checks.

use crate::dumper::Dumper;
use anyhow::Result;

/// RGBA image for GUI texture upload.
#[derive(Debug, Clone)]
pub struct RgbaImage {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

#[derive(Debug, Clone)]
pub struct CheckItem {
    pub ok: bool,
    pub label: String,
}

#[derive(Debug, Clone)]
pub struct ContactReport {
    pub ok: bool,
    pub items: Vec<CheckItem>,
    pub notes: Vec<String>,
    pub chr_preview: Option<RgbaImage>,
    pub reset_vector: Option<u16>,
}

impl ContactReport {
    pub fn summary_lines(&self) -> Vec<String> {
        let mut lines = Vec::new();
        lines.push(if self.ok {
            "=== Contact / quality: OK ===".into()
        } else {
            "=== Contact / quality: PROBLEMS ===".into()
        });
        for item in &self.items {
            let mark = if item.ok { "OK  " } else { "FAIL" };
            lines.push(format!("[{mark}] {}", item.label));
        }
        for n in &self.notes {
            lines.push(format!("  - {n}"));
        }
        lines
    }
}

/// Classic NES debugger-ish 2bpp grayscale palette.
const TILE_PALETTE: [[u8; 4]; 4] = [
    [0x0f, 0x0f, 0x0f, 255],
    [0x66, 0x66, 0x66, 255],
    [0xaa, 0xaa, 0xaa, 255],
    [0xfc, 0xfc, 0xfc, 255],
];

/// Render CHR ROM as a tile sheet (16 tiles wide). Uses up to 8KiB (2 pattern tables).
pub fn render_chr_tiles(chr: &[u8]) -> Option<RgbaImage> {
    if chr.len() < 16 {
        return None;
    }
    let tile_count = (chr.len() / 16).min(512);
    let cols = 16usize;
    let rows = tile_count.div_ceil(cols);
    let width = cols * 8;
    let height = rows * 8;
    let mut pixels = vec![0u8; width * height * 4];

    for tile in 0..tile_count {
        let base = tile * 16;
        let col = tile % cols;
        let row = tile / cols;
        let ox = col * 8;
        let oy = row * 8;
        let plane0 = &chr[base..base + 8];
        let plane1 = &chr[base + 8..base + 16];
        for y in 0..8 {
            for x in 0..8 {
                let bit0 = (plane0[y] >> (7 - x)) & 1;
                let bit1 = (plane1[y] >> (7 - x)) & 1;
                let color = (bit0 | (bit1 << 1)) as usize;
                let px = ox + x;
                let py = oy + y;
                let i = (py * width + px) * 4;
                pixels[i..i + 4].copy_from_slice(&TILE_PALETTE[color]);
            }
        }
    }

    Some(RgbaImage {
        width: width as u32,
        height: height as u32,
        pixels,
    })
}

/// Quick live check: PRG address lines, vectors, CHR preview (if CHR ROM).
pub fn check_contacts(d: &mut Dumper) -> Result<ContactReport> {
    let mut items = Vec::new();
    let mut notes = Vec::new();
    d.reset()?;

    // Stable PRG window
    let a = d.read_cpu(0x8000, 0x200)?;
    let b = d.read_cpu(0x8000, 0x200)?;
    let stable = a == b;
    items.push(CheckItem {
        ok: stable,
        label: if stable {
            "PRG reads are stable (majority agrees)".into()
        } else {
            "PRG reads unstable — reseat cart / clean contacts".into()
        },
    });

    let open_bus = a.iter().all(|&x| x == 0xFF) || a.iter().all(|&x| x == 0x00);
    items.push(CheckItem {
        ok: !open_bus,
        label: if open_bus {
            "PRG looks empty/open-bus (no cart or bad contact)".into()
        } else {
            "PRG has non-blank data at $8000".into()
        },
    });

    let page9000 = d.read_cpu(0x9000, 0x200)?;
    let a12_ok = a != page9000;
    items.push(CheckItem {
        ok: a12_ok,
        label: if a12_ok {
            "PRG A12 looks connected ($8000 ≠ $9000)".into()
        } else {
            "PRG A12 likely stuck — 4KiB mirroring (gray screen risk)".into()
        },
    });

    let pagea000 = d.read_cpu(0xA000, 0x200)?;
    let a13_ok = a != pagea000;
    items.push(CheckItem {
        ok: a13_ok,
        label: if a13_ok {
            "PRG A13 looks connected ($8000 ≠ $A000)".into()
        } else {
            "PRG A13 likely stuck — 4KiB mirroring (gray screen risk)".into()
        },
    });

    let vectors = d.read_interrupt_vectors_reliable().ok();
    let mut reset_vector = None;
    if let Some(v) = vectors {
        let nmi = u16::from_le_bytes([v[0], v[1]]);
        let reset = u16::from_le_bytes([v[2], v[3]]);
        let irq = u16::from_le_bytes([v[4], v[5]]);
        reset_vector = Some(reset);
        let vec_ok = reset >= 0x8000 && nmi >= 0x8000;
        items.push(CheckItem {
            ok: vec_ok,
            label: format!("Vectors NMI=${nmi:04X} RESET=${reset:04X} IRQ=${irq:04X}"),
        });
        if !vec_ok {
            notes.push("Bad RESET/NMI usually means bad PRG dump / contacts.".into());
        }
    } else {
        items.push(CheckItem {
            ok: false,
            label: "Could not read interrupt vectors at $FFFA".into(),
        });
    }

    let chr_ram = probe_chr_writable(d)?;
    let mut chr_preview = None;
    if chr_ram {
        items.push(CheckItem {
            ok: true,
            label: "CHR is RAM (no CHR ROM tile preview)".into(),
        });
        notes.push("CHR-RAM games: rely on vectors / Detect / PRG CRC after dump.".into());
    } else {
        // Read first pattern table quickly (4KiB); enough to spot garbage.
        let chr = d.read_ppu(0x0000, 0x1000)?;
        let chr2 = d.read_ppu(0x0000, 0x1000)?;
        let chr_stable = chr == chr2;
        items.push(CheckItem {
            ok: chr_stable,
            label: if chr_stable {
                "CHR reads are stable".into()
            } else {
                "CHR reads unstable — graphics will look corrupt".into()
            },
        });

        let chr_blank = chr.iter().all(|&x| x == 0x00) || chr.iter().all(|&x| x == 0xFF);
        items.push(CheckItem {
            ok: !chr_blank,
            label: if chr_blank {
                "CHR looks blank/open-bus".into()
            } else {
                "CHR has tile data (see preview)".into()
            },
        });

        // Half-table mirror (stuck CHR address line)
        if chr.len() >= 0x800 {
            let half = chr.len() / 2;
            if chr[..half] == chr[half..] {
                items.push(CheckItem {
                    ok: false,
                    label: "CHR pattern table looks mirrored — address line issue?".into(),
                });
            }
        }

        chr_preview = render_chr_tiles(&chr);
        notes.push(
            "CHR preview = PPU $0000 pattern table. If tiles look like noise/stripes/mirrors, reseat the cart."
                .into(),
        );
    }

    let ok = items.iter().all(|i| i.ok);
    if !ok {
        notes.push("Clean edge contacts, reseat firmly, then Check / Dump again.".into());
    }

    Ok(ContactReport {
        ok,
        items,
        notes,
        chr_preview,
        reset_vector,
    })
}

/// Inspect an already-dumped .nes file (post-dump visual QA).
pub fn check_nes_file(path: &std::path::Path) -> Result<ContactReport> {
    let bytes = std::fs::read(path)?;
    check_nes_bytes(&bytes)
}

pub fn check_nes_bytes(bytes: &[u8]) -> Result<ContactReport> {
    let mut items = Vec::new();
    let mut notes = Vec::new();

    if bytes.len() < 16 || &bytes[0..4] != b"NES\x1a" {
        anyhow::bail!("Not an iNES file");
    }

    let prg_banks = bytes[4] as usize;
    let chr_banks = bytes[5] as usize;
    let prg_size = prg_banks * 0x4000;
    let chr_size = chr_banks * 0x2000;
    let prg_end = 16 + prg_size;
    if prg_end > bytes.len() {
        anyhow::bail!("Truncated iNES PRG");
    }
    let prg = &bytes[16..prg_end];
    let chr = if chr_size > 0 && prg_end + chr_size <= bytes.len() {
        Some(&bytes[prg_end..prg_end + chr_size])
    } else {
        None
    };

    items.push(CheckItem {
        ok: true,
        label: format!(
            "iNES PRG {}KB · CHR {}",
            prg_size / 1024,
            if chr_size == 0 {
                "RAM/none".into()
            } else {
                format!("{}KB", chr_size / 1024)
            }
        ),
    });

    let mut reset_vector = None;
    if prg.len() >= 6 {
        let nmi = u16::from_le_bytes([prg[prg.len() - 6], prg[prg.len() - 5]]);
        let reset = u16::from_le_bytes([prg[prg.len() - 4], prg[prg.len() - 3]]);
        let irq = u16::from_le_bytes([prg[prg.len() - 2], prg[prg.len() - 1]]);
        reset_vector = Some(reset);
        let vec_ok = reset >= 0x8000 && nmi >= 0x8000;
        items.push(CheckItem {
            ok: vec_ok,
            label: format!("Vectors NMI=${nmi:04X} RESET=${reset:04X} IRQ=${irq:04X}"),
        });
    }

    if prg.len() >= 0x4000 {
        let p0 = &prg[0..0x1000];
        let a12 = p0 == &prg[0x1000..0x2000];
        let a13 = p0 == &prg[0x2000..0x3000];
        items.push(CheckItem {
            ok: !a12 && !a13,
            label: if a12 || a13 {
                "PRG 4KiB mirroring in dump (bad contacts when dumped)".into()
            } else {
                "PRG dump does not show 4KiB address mirrors".into()
            },
        });
    }

    let mut chr_preview = None;
    match chr {
        None | Some([]) => {
            items.push(CheckItem {
                ok: true,
                label: "No CHR ROM in file (CHR-RAM game)".into(),
            });
            notes.push("No tile preview — verify in emulator after vectors look sane.".into());
        }
        Some(chr) => {
            let blank = chr.iter().all(|&x| x == 0) || chr.iter().all(|&x| x == 0xFF);
            items.push(CheckItem {
                ok: !blank,
                label: if blank {
                    "CHR ROM is blank".into()
                } else {
                    "CHR ROM present — tile preview below".into()
                },
            });
            // Preview first 4–8KiB
            let preview_data = &chr[..chr.len().min(0x2000)];
            chr_preview = render_chr_tiles(preview_data);
            notes.push(
                "If the tile sheet looks like noise, stripes, or repeated bands, the dump is bad."
                    .into(),
            );
        }
    }

    let ok = items.iter().all(|i| i.ok);
    Ok(ContactReport {
        ok,
        items,
        notes,
        chr_preview,
        reset_vector,
    })
}

fn probe_chr_writable(d: &mut Dumper) -> Result<bool> {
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

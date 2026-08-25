//! Small built-in database of known Famicom/NES dumps for autodetection.

#[derive(Debug, Clone)]
pub struct GameInfo {
    pub name: &'static str,
    pub region: &'static str,
    pub mapper: i32,
    pub mapper_name: &'static str,
    pub prg_size: usize,
    pub chr_size: usize,
    pub chr_ram_size: i32,
    pub battery: bool,
    /// CRC32 of full PRG ROM (iNES body without header).
    pub prg_crc: Option<u32>,
    /// Optional pre-dump signature (CRC32 of first 4K @ $8000 || last 8K @ $E000).
    pub signature: Option<u32>,
}

macro_rules! game {
    ($name:literal, $region:literal, $mapper:expr, $mname:literal, $prg:expr, $chr:expr, $chr_ram:expr, $battery:expr, $prg_crc:expr, $sig:expr) => {
        GameInfo {
            name: $name,
            region: $region,
            mapper: $mapper,
            mapper_name: $mname,
            prg_size: $prg,
            chr_size: $chr,
            chr_ram_size: $chr_ram,
            battery: $battery,
            prg_crc: $prg_crc,
            signature: $sig,
        }
    };
}

/// Popular carts — signatures filled in after first successful dumps on this hardware.
/// PRG CRCs are No-Intro / common GoodNES style where known.
pub fn games() -> &'static [GameInfo] {
    &[
        // Final Fantasy III (Japan) — MMC3, 512K PRG, CHR-RAM, battery.
        // Fill prg_crc/signature after a verified dump (printed by dump-auto).
        game!(
            "Final Fantasy III",
            "Japan",
            4,
            "MMC3",
            512 * 1024,
            0,
            8 * 1024,
            true,
            None,
            None
        ),
        game!(
            "Final Fantasy",
            "Japan",
            1,
            "MMC1",
            256 * 1024,
            0,
            8 * 1024,
            true,
            None,
            None
        ),
        game!(
            "Final Fantasy II",
            "Japan",
            1,
            "MMC1",
            256 * 1024,
            0,
            8 * 1024,
            true,
            None,
            None
        ),
        game!(
            "Super Mario Bros.",
            "Japan/World",
            0,
            "NROM",
            32 * 1024,
            8 * 1024,
            -1,
            false,
            None,
            None
        ),
        game!(
            "Super Mario Bros. 3",
            "Japan",
            4,
            "MMC3",
            256 * 1024,
            128 * 1024,
            -1,
            false,
            None,
            None
        ),
        game!(
            "The Legend of Zelda",
            "Japan",
            1,
            "MMC1",
            128 * 1024,
            0,
            8 * 1024,
            true,
            None,
            None
        ),
        game!(
            "Metroid",
            "Japan",
            1,
            "MMC1",
            128 * 1024,
            0,
            8 * 1024,
            true,
            None,
            None
        ),
        game!(
            "Dragon Quest III",
            "Japan",
            1,
            "MMC1",
            256 * 1024,
            0,
            8 * 1024,
            true,
            None,
            None
        ),
        game!(
            "Dragon Quest IV",
            "Japan",
            1,
            "MMC1",
            512 * 1024,
            0,
            8 * 1024,
            true,
            None,
            None
        ),
        game!(
            "Kirby's Adventure",
            "Japan",
            4,
            "MMC3",
            512 * 1024,
            256 * 1024,
            -1,
            false,
            None,
            None
        ),
        game!(
            "Mega Man 2",
            "Japan",
            1,
            "MMC1",
            256 * 1024,
            0,
            8 * 1024,
            false,
            None,
            None
        ),
    ]
}

pub fn lookup_prg_crc(crc: u32) -> Option<GameInfo> {
    games()
        .iter()
        .find(|g| g.prg_crc == Some(crc))
        .cloned()
}

pub fn lookup_prg_chr(prg_crc: u32, _chr_crc: u32) -> Option<GameInfo> {
    lookup_prg_crc(prg_crc)
}

pub fn lookup_signature(sig: u32) -> Option<GameInfo> {
    games()
        .iter()
        .find(|g| g.signature == Some(sig))
        .cloned()
}

#[derive(Debug, Clone)]
pub enum ProfileMatch {
    /// Exactly one DB entry matches mapper/sizes/battery.
    Exact(GameInfo),
    /// Several titles share this hardware profile.
    Ambiguous(Vec<GameInfo>),
    None,
}

/// Match by mapper + PRG/CHR sizes + battery when CRC/signature is unknown.
pub fn lookup_profile(
    mapper: i32,
    prg_size: usize,
    chr_size: usize,
    chr_ram_size: i32,
    battery: bool,
) -> ProfileMatch {
    let hits: Vec<GameInfo> = games()
        .iter()
        .filter(|g| {
            g.mapper == mapper
                && g.prg_size == prg_size
                && g.battery == battery
                && chr_profile_matches(g, chr_size, chr_ram_size)
        })
        .cloned()
        .collect();
    match hits.len() {
        0 => ProfileMatch::None,
        1 => ProfileMatch::Exact(hits.into_iter().next().unwrap()),
        _ => ProfileMatch::Ambiguous(hits),
    }
}

fn chr_profile_matches(g: &GameInfo, chr_size: usize, chr_ram_size: i32) -> bool {
    if g.chr_size == 0 {
        chr_size == 0 && (g.chr_ram_size > 0) == (chr_ram_size > 0)
    } else {
        g.chr_size == chr_size && chr_size > 0
    }
}

/// Sanitize a game title for use as a file name stem.
pub fn sanitize_filename_stem(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    let mut prev_sep = false;
    for ch in name.chars() {
        let ok = ch.is_ascii_alphanumeric() || ch == '-' || ch == '.' || ch == '(' || ch == ')';
        if ok {
            out.push(ch);
            prev_sep = false;
        } else if ch == ' ' || ch == '_' || ch == '/' || ch == '\\' {
            if !prev_sep && !out.is_empty() {
                out.push(' ');
                prev_sep = true;
            }
        }
        // drop other punctuation
    }
    let trimmed = out.trim().trim_matches('.');
    if trimmed.is_empty() {
        "output".into()
    } else {
        trimmed.to_string()
    }
}

pub fn display_title(g: &GameInfo) -> String {
    format!("{} ({})", g.name, g.region)
}

/// Remember a signature for an already-known game name (runtime learning within process).
/// For now we only report; persistent learning can write a local overrides file later.
pub fn suggest_signature_line(name: &str, sig: u32, prg_crc: u32) -> String {
    format!("# learned: {name} signature=0x{sig:08X} prg_crc=0x{prg_crc:08X}")
}

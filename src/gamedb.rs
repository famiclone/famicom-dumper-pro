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

/// Remember a signature for an already-known game name (runtime learning within process).
/// For now we only report; persistent learning can write a local overrides file later.
pub fn suggest_signature_line(name: &str, sig: u32, prg_crc: u32) -> String {
    format!("# learned: {name} signature=0x{sig:08X} prg_crc=0x{prg_crc:08X}")
}

use crate::dumper::{Dumper, Mirroring};
use anyhow::{bail, Result};

pub trait Mapper: Send + Sync {
    fn name(&self) -> &str;
    fn number(&self) -> i32 {
        -1
    }
    fn submapper(&self) -> u8 {
        0
    }
    fn unif_name(&self) -> Option<&str> {
        None
    }
    fn default_prg_size(&self) -> usize;
    fn default_chr_size(&self) -> usize {
        0
    }
    fn default_prg_ram_size(&self) -> i32 {
        -1
    }
    fn default_chr_ram_size(&self) -> i32 {
        -1
    }
    fn default_prg_nvram_size(&self) -> i32 {
        -1
    }
    fn default_chr_nvram_size(&self) -> i32 {
        -1
    }
    fn dump_prg(&self, dumper: &mut Dumper, size: usize) -> Result<Vec<u8>>;
    fn dump_chr(&self, dumper: &mut Dumper, size: usize) -> Result<Vec<u8>> {
        let _ = (dumper, size);
        anyhow::bail!("This mapper doesn't have a CHR ROM");
    }
    fn enable_prg_ram(&self, dumper: &mut Dumper) -> Result<()> {
        let _ = dumper;
        anyhow::bail!("PRG RAM is not supported by this mapper");
    }
    fn get_mirroring(&self, dumper: &mut Dumper) -> Result<Mirroring> {
        dumper.get_mirroring()
    }
}

pub mod aa6023_sub0;
pub mod aa6023_sub1;
pub mod aa6023_sub2;
pub mod aa6023_sub3;
pub mod axrom;
pub mod bnrom;
pub mod cnrom;
pub mod color_dreams;
pub mod coolgirl;
pub mod gtrom;
mod implementations;
pub mod mapper114;
pub mod mapper19;
pub mod mapper202;
pub mod mapper203;
pub mod mapper210;
pub mod mapper57;
pub mod mapper58;
pub mod mapper87;
pub mod mmc1;
pub mod mmc2;
pub mod mmc3;
pub mod mmc4;
pub mod mmc5;
pub mod nrom;
pub mod sunsoft_fme7;
pub mod unrom512;
pub mod uxrom;
pub mod vrc2a;
pub mod vrc2b4f4e;
pub mod vrc3;
pub mod vrc4a4c;
pub mod vrc4b4d;
pub mod vrc6a;
pub mod vrc6b;
pub mod vrc7;

type Factory = fn() -> Box<dyn Mapper>;

fn entries() -> Vec<(&'static str, Factory)> {
    vec![
        ("mapper114", || Box::new(mapper114::Mapper114)),
        ("mapper19", || Box::new(mapper19::Namco129163)),
        ("mapper202", || Box::new(mapper202::Mapper202)),
        ("mapper203", || Box::new(mapper203::Mapper203)),
        ("mapper210", || Box::new(mapper210::Mapper210)),
        ("mapper57", || Box::new(mapper57::Mapper57)),
        ("mapper58", || Box::new(mapper58::Mapper58)),
        ("mapper87", || Box::new(mapper87::Mapper87)),
        ("aa6023_sub0", || Box::new(aa6023_sub0::Aa6023Sub0)),
        ("aa6023_sub1", || Box::new(aa6023_sub1::Aa6023Sub1)),
        ("aa6023_sub2", || Box::new(aa6023_sub2::Aa6023Sub2)),
        ("aa6023_sub3", || Box::new(aa6023_sub3::Aa6023Sub3)),
        ("axrom", || Box::new(axrom::Axrom)),
        ("bnrom", || Box::new(bnrom::Bnrom)),
        ("cnrom", || Box::new(cnrom::Cnrom::new())),
        ("color_dreams", || Box::new(color_dreams::ColorDreams)),
        ("coolgirl", || Box::new(coolgirl::Coolgirl)),
        ("gtrom", || Box::new(gtrom::Gtrom)),
        ("mmc1", || Box::new(mmc1::Mmc1)),
        ("mmc2", || Box::new(mmc2::Mmc2)),
        ("mmc3", || Box::new(mmc3::Mmc3)),
        ("mmc4", || Box::new(mmc4::Mmc4)),
        ("mmc5", || Box::new(mmc5::Mmc5)),
        ("nrom", || Box::new(nrom::Nrom)),
        ("sunsoft_fme7", || Box::new(sunsoft_fme7::SunsoftFme7)),
        ("unrom512", || Box::new(unrom512::Unrom512)),
        ("uxrom", || Box::new(uxrom::Uxrom)),
        ("vrc2a", || Box::new(vrc2a::Vrc2a)),
        ("vrc2b4f4e", || Box::new(vrc2b4f4e::Vrc2b4f4e)),
        ("vrc3", || Box::new(vrc3::Vrc3)),
        ("vrc4a4c", || Box::new(vrc4a4c::Vrc4a4c)),
        ("vrc4b4d", || Box::new(vrc4b4d::Vrc4b4d)),
        ("vrc6a", || Box::new(vrc6a::Vrc6a)),
        ("vrc6b", || Box::new(vrc6b::Vrc6b)),
        ("vrc7", || Box::new(vrc7::Vrc7)),
    ]
}

pub fn all_mappers() -> Vec<Box<dyn Mapper>> {
    entries()
        .into_iter()
        .map(|(_, factory)| factory())
        .collect()
}

pub fn find_mapper(spec: &str) -> Result<Box<dyn Mapper>> {
    let query = spec.trim();
    if query.is_empty() {
        bail!("Mapper specification is empty");
    }
    let parsed = query
        .split_once('.')
        .and_then(|(n, s)| Some((n.parse::<i32>().ok()?, s.parse::<u8>().ok()?)));
    for (stem, factory) in entries() {
        let mapper = factory();
        let numeric_match = match parsed {
            Some((number, submapper)) => {
                mapper.number() == number && mapper.submapper() == submapper
            }
            None => query.parse::<i32>().ok() == Some(mapper.number()),
        };
        let text_match = stem.eq_ignore_ascii_case(query)
            || mapper.name().eq_ignore_ascii_case(query)
            || mapper
                .unif_name()
                .is_some_and(|name| name.eq_ignore_ascii_case(query))
            || match stem {
                "aa6023_sub0" => query.eq_ignore_ascii_case("AA6023Sub0"),
                "aa6023_sub1" => query.eq_ignore_ascii_case("AA6023Sub1"),
                "aa6023_sub2" => query.eq_ignore_ascii_case("AA6023Sub2"),
                "aa6023_sub3" => query.eq_ignore_ascii_case("AA6023Sub3"),
                "sunsoft_fme7" => query.eq_ignore_ascii_case("Sunsoft5A-5B-FME7"),
                "unrom512" => query.eq_ignore_ascii_case("UNROM-512"),
                "color_dreams" => query.eq_ignore_ascii_case("ColorDreams"),
                _ => false,
            };
        if numeric_match || text_match {
            return Ok(mapper);
        }
    }
    bail!("Unknown mapper: {query}")
}

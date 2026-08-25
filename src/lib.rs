//! Famicom Dumper client library (serial protocol, mappers, detect, dump).

pub mod detect;
pub mod dumper;
pub mod fds;
pub mod gamedb;
pub mod mappers;
pub mod nes;
pub mod ops;
pub mod preview;
pub mod protocol;
pub mod serial;

pub use detect::{Confidence, Detection};
pub use dumper::{connect, connect_with_log, Dumper, Mirroring};
pub use ops::{dump, dump_auto, dump_from_detection, reset, suggested_filename, DumpOptions};
pub use preview::{check_contacts, check_nes_file, ContactReport, RgbaImage};

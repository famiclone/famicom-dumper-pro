mod cli;
mod detect;
mod dumper;
mod fds;
mod gamedb;
mod mappers;
mod nes;
mod protocol;
mod serial;

fn main() {
    println!("Famicom Dumper Client (Rust)");
    println!("  based on https://github.com/ClusterM/famicom-dumper-client");
    println!("  (c) Alexey 'Cluster' Avdyukhin / https://cluster.wtf");
    println!();

    if let Err(err) = cli::run() {
        eprintln!("ERROR: {err:#}");
        std::process::exit(1);
    }
}

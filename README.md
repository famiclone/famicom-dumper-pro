# Famicom Dumper Client (Rust)

Rust rewrite of [ClusterM/famicom-dumper-client](https://github.com/ClusterM/famicom-dumper-client), aimed at **macOS first** (also works on Linux).

Talks to the [Famicom Dumper/Programmer](https://github.com/ClusterM/famicom-dumper-writer) over USB serial using the same firmware protocol as the original .NET client.

## Build

```bash
cargo build --release
./target/release/famicom-dumper --help
./target/release/famicom-dumper-gui   # cross-platform egui UI
```

## GUI

```bash
cargo run --release --bin famicom-dumper-gui
```

Connect → **Check contacts** (CHR tile sheet + quality list) → Detect → Dump Auto.
After dump, the same CHR/quality panel updates from the saved `.nes`.

## Usage (dumps)

```bash
cargo build --release
./target/release/famicom-dumper list-ports          # should show /dev/cu.usbmodem…
./target/release/famicom-dumper list-mappers

# NROM (mapper 0) — auto port
./target/release/famicom-dumper dump -m 0 -f game.nes

# Autodetect mapper + sizes, then dump
./target/release/famicom-dumper --reset detect
./target/release/famicom-dumper --reset dump-auto -f game.nes
# same as:
./target/release/famicom-dumper --reset dump -m auto -f game.nes

# MMC1 / MMC3 with size overrides when needed
./target/release/famicom-dumper dump -m 1 -f game.nes
./target/release/famicom-dumper dump -m 4 --prg-size 512K --chr-size 256K -f game.nes

# Explicit port (if auto fails)
./target/release/famicom-dumper --port /dev/cu.usbmodemXXXXXXXX dump -m 0 -f game.nes

# Reset before dump
./target/release/famicom-dumper --reset dump -m 0 -f game.nes
```

Verified on macOS with hardware 3.2 / firmware 3.4 (`Famicom Dumper/Writer`).

PRG/CHR reads use majority voting. Interrupt vectors at `$FFFA` are captured with
short probes *before* the long dump (large `$FFxx` reads on this hardware often
stick to a bad bus image and produce a gray screen in emulators).

# MMC3 / Final Fantasy III (Japan)

FF3 is **mapper 4 (MMC3)** with **CHR-RAM** (no CHR ROM) and battery saves.
Prefer autodetection:

```bash
./target/release/famicom-dumper --reset dump-auto -f ff3.nes
```

Or dump explicitly:

```bash
./target/release/famicom-dumper --reset dump \
  -m 4 \
  --prg-size 512K \
  --chr-size 0 \
  --chr-ram-size 8K \
  --battery \
  -f ff3.nes

fceux ff3.nes
```

Do **not** dump it as NROM (`-m 0`). Without `--chr-size 0` the client would try to read 256K CHR ROM and produce a bad image.

Autodetect probes MMC3 → MMC1 → UxROM → CNROM → AxROM → NROM, estimates PRG/CHR
sizes, checks CHR-RAM and battery/PRG-RAM, then dumps with those settings. A small
built-in game DB can refine the result once PRG CRC fingerprints are filled in.


- Prefer **callout** devices: `/dev/cu.usbmodem*`, `/dev/cu.usbserial*`, `/dev/cu.wchusbserial*`.
- `list-ports` shows candidates used by autodetection.
- Baud rate is 250000 (ignored by many CDC ACM adapters; matching the C# client).

## Ported

| Feature | Status |
|---------|--------|
| Serial protocol (read/write CPU/PPU, reset, mirroring, flash, FDS blocks) | Done |
| Built-in mappers (35, same set as C# `mappers/`) | Done |
| `dump` → iNES / NES 2.0 / raw `.bin` | Done |
| `detect` / `dump-auto` / `dump -m auto` | Done (heuristics + optional game DB) |
| `famicom-dumper-gui` (egui) | Done (Connect / Check / Detect / Dump Auto + CHR preview) |
| `check` (contacts + CHR QA) | Done |
| `read-prg-ram` / `write-prg-ram` | Done |
| `dump-fds` | Basic (raw sides) |
| C# scripting (`--cs-file`) | Not ported (mappers are compiled in) |
| gRPC server/client | Not ported |
| COOLBOY / COOLGIRL / UNROM-512 writers | Not ported yet |
| UNIF output | Not ported yet |

## License

GPL-3.0-or-later (same as the upstream client).

# Maolan DAW

[![crates.io](https://img.shields.io/crates/v/maolan.svg)](https://crates.io/crates/maolan)

![Maolan](assets/images/maolan.svg)

Maolan is a Rust DAW focused on recording, editing, routing, automation, export, and plugin hosting.

[maolan.rs](https://maolan.rs)

![workspace](assets/images/workspace.gif)

## Platform Notes

- Unix builds support CLAP, VST3, and LV2.
- Windows builds support CLAP and VST3.
- macOS builds support AU, CLAP, VST3, and LV2.
- Plugin compatibility is host-dependent and should be treated as evolving rather than guaranteed.

## Build

### Prerequisites

- Rust toolchain (edition 2024)

For Unix audio integrations, install platform libraries as needed (for example `jack`, `alsa`, `rust`, and `cargo` where applicable).

### Compile and run

Build from the `maolan/` directory:

```bash
cd maolan
cargo build --release
cargo run --release
```

### Binaries

The package produces the following binaries:

- `maolan` — the default GUI application.
- `maolan-cli` — command-line interface for session and plugin operations.
- `maolan-calibrate` — loopback latency calibration.
- `maolan-osc` — small OSC transport helper.
- `maolan-plugin-host` — out-of-process plugin host, launched automatically by
  the DAW (not meant to be run directly).
- `maolan-vocal` — out-of-process RVC clip-conversion worker, launched
  automatically by the DAW (not meant to be run directly).

### Debug logging

```bash
cd maolan
cargo run --release -- --log-level debug
```

## Project Notes

- Preferences are stored in `~/.config/maolan/daw/config.toml`.
- Session templates are stored under `~/.config/maolan/daw/session_templates/`.
- Track templates are stored under `~/.config/maolan/daw/track_templates/`.
- Autosave snapshots are stored under `<session>/.maolan_autosave/snapshots/`.

## Status

Maolan is under active development. Behavior and UI details may evolve between commits.

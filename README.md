# Cameo Craft

A desktop design-and-cut app for the CAMEO 5 Alpha cutter over Bluetooth LE,
built on the Craft UI kit (craft-libs).

- `app/` — the desktop app: mat canvas, shapes, text (installed fonts),
  image tracing, weld/subtract/intersect, offsets, and sending cuts.
- `core/` — the `cameo5a` crate: BLE link, command allowlist, job building
  (overlap, mat bounds) and a CLI (`info`, `status`, `stop`, `cut`).

Every cut goes through one path: `Doc::cut_contours` → `job::build` →
`protocol::pack` (each command checked against the allowlist).

## Build

    cargo build --release -p cameo-craft     # the app (Rust 1.95+)
    cd core && cargo build --release         # the CLI

On Linux the Bluetooth layer needs `libdbus-1-dev`. `nas-build.sh` and
`shot.sh` are dev helpers for building and screenshotting in a container.

Run `cameo-craft --connect [files…]` to connect on start and open SVGs or
trace images given on the command line.

# cameo5a

Rust CLI + library to drive a Silhouette CAMEO 5 Alpha over Bluetooth LE.
Protocol: reverse-engineered and verified live on CAMEO 5 ALPHA V1.02
(spec: `cameo5a-re/PROTOCOL.md` on the Mac).

```
cameo5a info                          # model, tool, status, position (read-only)
cameo5a status
cameo5a stop                          # ESC 09 twice
cameo5a cut design.svg --dry-run      # print the exact BLE writes, no connection
cameo5a cut design.svg --yes          # cut (without --yes it only dry-runs)
  --mat 12x12|12x24 --speed 1..30 --force 1..40 --accel 1..10
  --offset 0..99 --depth 0..10 --x MM --y MM --tolerance MM
  --overlap MM                        # closed shapes: lead in/out (default 1)
  -v                                  # hex trace of every write/notification
```

Safety: every command passes an allowlist (`protocol::check_command`) with range
checks; ESC is an enum of only 05/09/15, so the firmware-update ESC 11 and other
dangerous codes can't be sent. `cut` checks status, that holder 1 has the
AutoBlade, and the `U` unit reply (6100,6100 for 12x12) before cutting. Ctrl-C
sends stop.

## Desktop app

`cameo5a-app` (feature `gui`, egui): open or drop an SVG, drag it on the mat,
set depth/force/speed, Cut (with a confirm step) and a big Stop that cancels
mid-job (ESC 09 ×2). Shows model, blade, live status and progress; Cut stays
disabled until connected, Ready, AutoBlade in holder 1 and the design fits.
`cameo5a-app design.svg --demo` runs without a machine. Accessibility (AccessKit) is on, so
VoiceOver and UI automation can see the controls. Log lines also go to
`~/Library/Logs/cameo5a.log` (temp dir elsewhere).

macOS: Bluetooth only works from an .app bundle (TCC denies bare Terminal processes).
Run `macos/bundle.sh`: it builds `target/CAMEO 5 Alpha.app` (the desktop app) and
`target/cameo5a.app` (the CLI, run as `macos/run.sh info -v`, same args).

Build: `cargo build --release` (Linux needs `libdbus-1-dev`; `--no-default-features`
builds without BLE for dry runs/tests).

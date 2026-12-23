# cameo5a

Rust CLI and library for the CAMEO 5 Alpha over Bluetooth LE and [CAMEO 2 over USB](#cameo-2-over-usb-experimental).
Bluetooth protocol reverse-engineered and verified live on CAMEO 5 ALPHA V1.02
(spec: `cameo5a-re/PROTOCOL.md` on the Mac).

```
cameo5a info                          # model, tool, status, position (read-only)
cameo5a mat-report --mat 12x24        # experimental Alpha diagnostics
cameo5a compare-reports mat small.txt long.txt  # experimental offline mat comparison
cameo5a compare-reports pen small.txt pen.txt   # experimental offline holder comparison
cameo5a status
cameo5a stop                          # ESC 09 twice
cameo5a cut design.svg --dry-run      # print the exact BLE writes, no connection
cameo5a cut design.svg --yes          # cut (without --yes it only dry-runs)
  --mat 12x12|12x24 --speed 1..30 --force 1..40 --accel 1..10
  --offset 0..99 --depth 0..10 --x MM --y MM --tolerance MM
  --overlap MM                        # closed shapes: lead in/out (default 1)
  -v                                  # hex trace of every write/notification
```

Bluetooth safety checks use an allowlist (`protocol::check_command`) with range
checks; ESC is an enum of only 05/09/15, so the firmware-update ESC 11 and other
dangerous codes can't be sent. `cut` checks status, that holder 1 has the
AutoBlade, and the `U` unit reply (6100,6100 for 12x12) before cutting.
The experimental 12x24 profile only logs the reply. Ctrl-C sends stop.

### Collecting Alpha hardware evidence

**Experimental.** Use the same CAMEO 5 Alpha and firmware for each capture.
Close other cutter apps and wait for Ready before each command. Use
`--name` to select the intended cutter when several are visible.
`mat-report` selects the specified mat profile and reads the replies. It
sends zero path, registration-scan or blade-setup commands.

1. Load the 12 × 12 mat with holder 2 empty. Run
   `cameo5a mat-report --mat 12x12 > small.txt`.
2. For the mat comparison, load the 12 × 24 mat with both holders unchanged.
   Run `cameo5a mat-report --mat 12x24 > long.txt`.
3. For the pen comparison, use the 12 × 12 mat again. Keep holder 1
   unchanged and fit the pen in its adapter in holder 2. Run
   `cameo5a mat-report --mat 12x12 > pen.txt`.

Compare either pair offline, even on a build without Bluetooth.

```sh
cameo5a compare-reports mat small.txt long.txt
cameo5a compare-reports pen small.txt pen.txt
```

The checks decode raw hex from the original or current report format.
They require matching model and firmware, two complete holder codes,
and a 12 × 12 control matching the verified dimensions. The mat check
tests whether the feed dimension doubles while the carriage stays the
same. The pen check looks for a change from empty to the provisional pen
code on holder 2. A mismatch or incomplete report exits nonzero. Keep both
reports for review, including unexpected replies.

A match only supports a hypothesis. Reports cannot establish which
physical mat or tool was loaded. The commands never save a baseline,
enable pen output or change the checks used for cutting.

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

## CAMEO 2 over USB (experimental)

Enable the optional `usb` feature for the CAMEO 2 driver. From `core/` you
can inspect a device and check job bytes independently of Bluetooth.

```sh
cargo run --no-default-features --features usb --bin cameo5a -- usb list
cargo run --no-default-features --features usb --bin cameo5a -- usb status '<id from list>'
cargo run --no-default-features --features usb --bin cameo5a -- usb preview ../examples/test-square.svg
```

Preview emits only the job data, with no USB access. Status opens the
specified device and queries its model and status. Neither command cuts.
The desktop integration uses `usb::Cutter::run_job`. The original CLI
`cut` and `stop` commands still target Bluetooth.

### Protocol evidence

- [Inkscape-Silhouette's CAMEO 2 USB tests](https://github.com/fablabnbg/inkscape-silhouette/pull/21)
  describe comparing traffic with Studio and cutting on firmware 1.6.
  Its [legacy setup path](https://github.com/fablabnbg/inkscape-silhouette/blob/308df83e4e2fb90bfd009b256c8d450971620552/silhouette/Graphtec.py#L1222-L1278)
  uses single-tool speed 1–10 and force 1–33. [Windows logs](https://github.com/fablabnbg/inkscape-silhouette/issues/206)
  show the model and firmware response.
- [Silhouette on Linux](https://github.com/vineofthedead-sudo/silhouette-on-linux/blob/3f25a741a792ccadfd4936eeaf1b8b1c603e1688/STATUS.md#L149-L155)
  reports physical cuts on firmware 1.20 and the printer interface's
  bulk OUT 0x01 and IN 0x82 endpoints.
- [FlatCraft's GPGL notes](https://github.com/jordiboehme/flatcraft/blob/8299bb13ffa7138690ff0ed305e2c4ed58995778/docs/protocol/gpgl.md)
  identify the USB device (0b4d:112b), 20 units/mm, feed before carriage,
  ETX framing and a sample job. Its [bench report](https://github.com/jordiboehme/flatcraft/pull/65)
  records status, buffering and cancellation on a CAMEO 2. Some protocol
  details are inferred. These projects tested hardware, this port still
  needs a physical cut.

### Hardware check

Quit other cutter software. Check that only matching devices appear, that
each ID opens the expected unit and that unplugging it never selects another
cutter. Check the padded firmware reply (for example `CAMEO 2 V1.60`) and
readiness before motion. **Ready can occur with an empty machine or a
displaced head.** Load scrap on the correct mat, verify the head is parked
left and set the ratchet blade by hand. Start with a small test cut. Check
dimensions, orientation, origin and return to home before a full design.

Stopping USB transmission leaves buffered movement possible. Use the
cutter's touchscreen to cancel. After an interruption, reset the cutter,
eject and reload the mat, check the head and reconnect before another job.
Never replay a partial write.

# Falcon A1 USB serial

Experimental support for the **standard 10 W A1**. The default build offers
read-only diagnostics and an offline simulator. No actual machine was used in
the automated tests. These tests cannot establish safe operation, positioning,
firmware compatibility, airflow or sustainable throughput.

## Read-only check

Use the manufacturer's setup procedure. With the machine idle, select the
actual USB serial port and connect explicitly. Close other control software.
Opening a USB serial device can toggle DTR and reset the board even if the
application does not send a reset. The worker opens one exclusive connection
at 115,200 baud, 8N1. It asks for status, build information, settings, parser
state and offsets. It never automatically homes, unlocks, changes firmware
settings or reconnects. Keep diagnostic transcripts private and check for
identifiers before sharing.

## Qualification for supervised development

The crate's optional Cargo feature `motion` compiles the hardware control path.
A matching diagnostic profile and fresh local operator qualification are
also required for each connection. Do not modify controller settings to pass
the checks. Treat a mismatch as evidence to investigate.

- Confirm the module, physical bed, homed position, lower-left work origin
  and clearance independently. The current check expects CV40 release firmware
  reporting GRBL 1.1, 381 × 305 mm travel, mm status units, laser mode,
  S0–1000, adequate axis rates and at least 500 mm/s² acceleration. G54,
  G92 and tool offsets must be zero. A fresh neutral override report is required
  before motion and resume. Unknown or non-finite values fail closed.
- Verify the enclosure, drawer, tilt and cover protection, extraction, air
  assist during layer changes and the emergency stop according to Creality's
  instructions. The checks require both `$160` and `$165` enabled.
- Confirm that hold, resume and abort operate as expected for the exact
  firmware using a manufacturer-approved beam-disabled setup before opting
  in. Keep the emergency stop accessible and supervise the entire job.
  No software status proves a safe physical condition.
- Compare a disarmed frame and small jog with measured positions. The frame
  here uses zero-power travel. The A1's own offline frame may emit light.
  Use only known laser-compatible material and a separately reviewed program.
- Recheck after firmware or setup changes. The sender accepts a single line
  at a time. Test for stutter and uneven engraving before using dense paths.
  Prefer offline export when the controller cannot sustain the command rate.

Stop or failure during transfer requests a best-effort soft reset. Buffered
motion can continue if communications fail. Check the machine immediately and
use its physical emergency stop if necessary. Reconnect, establish position
and review again. No pending command or job is replayed.

## Automated tests

From the workspace root, run both configurations.

```sh
cargo test -p cameo-laser-usb
cargo test -p cameo-laser-usb --features motion
```

The tests use only in-memory transports. They cover read-only access,
operator qualification, profile mismatches, transmitted bytes, hold and
resume, final idle, incomplete writes, duplicate replies, resets, alarms,
disconnect and cancellation isolation.

See [Creality's A1 guide](https://wiki.creality.com/en/laser-engraver/falcon-a1/random-data),
[controller settings](https://wiki.creality.com/en/laser-engraver/falcon-a1/random-data/description-for-GRBL-configuration-parameters)
and the [upstream GRBL interface](https://github.com/gnea/grbl/wiki/Grbl-v1.1-Interface).

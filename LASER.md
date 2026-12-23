# Falcon A1 laser jobs

Use **Laser** to assign explicit operations to selected artwork. Start with
`examples/Alpine.cameo` to explore the preview. Values in the example and
new operations are placeholders. Establish settings on appropriate scrap
before using them. Never import blade force or speed as laser settings.

1. Set up the design in millimetres. Laser uses a 381 × 305 mm bed, independent
   of the blade mat. A1 work coordinates have their origin at the lower left.
2. Assign Score to paths and Cut to closed outlines. Adjust mm/min, percentage,
   passes and air per row. Output includes hidden assigned shapes. Disable or
   remove any unwanted operations and inspect the full preview and travel.
3. Review **G-code**. Confirm your standard 10 W A1, homing, G54 origin,
   laser mode, M4 support, S0–1000 range, air commands, focus and clearances.
   Check lid and drawer protection, exhaust, and emergency stop. Only use
   positively identified laser-safe material. Never process PVC or vinyl.
4. Save a new local .gcode file, or enable direct microSD output. For direct
   output choose the root of a dedicated FAT32 card yourself. The app cannot
   verify the filesystem or detect your adapter. It rejects other recognized
   job and firmware files, stages a temporary file and reads back the result.
   It never erases files. If verification fails, do not run the file.
5. Eject safely. Check that the only job at the root is the intended one.
   Follow the manual for your revision and adapter. The controller can select
   the newest file, and its panel framing action may emit light. Keep the cover
   closed and supervise the entire job, including framing.

This is experimental. A successful file check confirms only the saved bytes.
Physical dimensions, motion, interlocks, air assist and offline file selection
need verification on the target machine.

[Creality data and sample programs](https://wiki.creality.com/en/laser-engraver/falcon-a1/random-data)

## USB

In **Laser → USB**, choose **Simulator** to rehearse a job without a device.
A simulator session never changes to a hardware connection. The workspace
keeps Stop and Pause or Resume visible during transfer. Progress counts
acknowledged lines. Completion requires a separate Idle report.

The default build permits read-only checks on an explicitly selected serial
port. Opening a port can reset the controller. Leaving USB disconnects the
session. Developer builds with `--features laser-motion` can also offer
qualified jog, beam-off framing and vector jobs after the diagnostic and
operator checks. Review [USB qualification](laser-usb/README.md) first.
Software Stop is best effort. Use the machine's emergency stop in an emergency.

## Engraving and fit

Open `examples/Orbit.cameo` for a dithered image, filled stars and a nested
cut. Like Alpine, this example contains illustration settings only.

- Select a placed image and choose **Add Image**. Threshold turns darker
  pixels into solid marks. Dither distributes dots with Floyd–Steinberg error
  diffusion. Grayscale varies power up to the operation limit. Clear pixels
  stay off. Scaling, rotation and flips use the picture’s world coordinates.
- Choose **Fill** for closed vectors. Compound paths preserve holes using
  even–odd parity. Engraving runs before cuts, with inner cuts before outer
  cuts. Check **Run order** in Setup, especially after moving a row.
- Both modes scan one way horizontally. Interval in mm sets the row spacing.
  Acceleration space on each end assumes 500 mm/s² plus a 1 mm margin.
  The planner rejects overscan outside the bed. Confirm the acceleration
  and edge behaviour before any physical work. USB raster jobs are limited
  to the simulator until real throughput and banding have been measured.
- On a blank project, enter two tested speeds and two tested power values
  to add a 3 × 3 score grid. Each square is a separate editable operation.
  Creating the grid never starts a job.
- Kerf is the measured full cut width. The centre line moves half that width
  toward waste, including inward for holes. This calibration applies to all
  enabled cuts and resets when the project is reopened. Verify the setting at
  review. Unsupported intersections or collapsed features block the job.

The preview may sample dense paths. G-code uses the entire checked plan.
The implementation caps jobs at 500,000 moves and limits geometry work and
image sampling. Split large jobs if the planner rejects them. No automatic
homing, rotary output, camera alignment, preset material library or remote
start is provided.

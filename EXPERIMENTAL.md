# Cameo Craft experimental features

25 checks still need manual testing. Open **Help → Experimental features** in Design or Cut Preview.

Record the build, operating system, equipment, steps, expected and observed results, and measurements. Use copies of projects and scrap material. A local check does not change release status or unlock output.

## Cutters

- [ ] **CAMEO 2 USB** (`usb`) — Measure a supervised 10 mm test square. Check interruption and reconnect. Stop sending can leave buffered motion. Use the touchscreen to stop the blade.
- [ ] **Cricut Maker 3** (`cricut`) — Connect and read the status with no mat loaded. Then draw a 10 mm square with a pen on scrap and measure its size and position. Cut only after the pen lands where the preview shows it. Check Stop with a pen fitted.
- [ ] **Alpha 12 × 24 in mat** (`long-mat`) — The cutter’s size reply is unverified. Compare 12 × 12 and 12 × 24 mat reports with the same tools. Check that a mismatched reply is rejected before enabling automatic detection.
- [ ] **Sketch · Tool 2** (`pen`) — Sending stays blocked. Compare empty and fitted holder 2 reports. Verify pen identification, wrong-tool rejection and pen-only paths separately before considering mixed jobs.
- [ ] **Mat photo reference** (`12`) — Cutting stays disabled. Compare the calibrated photo with a measured grid at all four corners and the centre. Record all five errors. The maximum allowed is 1.0 mm.

## Output

- [ ] **Falcon A1 preview** (`laser`) — Assign an off-centre outline and a score. Check orientation, enabled operations, duplicate detection, undo, save and reopen before considering machine output.
- [ ] **Falcon A1 G-code** (`laser-export`) — Compare the file with a known job. Check FAT32 media, a second job, interrupted saves and the physical orientation with supervision. Panel framing can emit light.
- [ ] **Falcon A1 USB** (`laser-usb`) — Use the simulator first. Verify the firmware profile, stop behaviour, origin, interlocks, framing and controller throughput on a supervised test rig.
- [ ] **Falcon A1 engraving** (`laser-scan`) — Check fill holes, transparency, scan interval and overscan. Measure banding and kerf on approved scrap. Use the simulator for dense USB jobs.
- [ ] **Sheet checks** (`02`) — Place ink and a padded cut over separate marks. Locate both objects, move them clear and check Print and Send again. A failed four-mark scan must prevent cutting.
- [ ] **Passes** (`03`) — Review six paths with two passes. Check the order of all twelve traversals and the visibility of Stop. Changing cutter, material or colour must cancel confirmation.
- [ ] **Material presets and mirroring** (`06`) — Test on scrap and restart. Match the saved settings to the correct cutter and blade. Check a mirrored transfer against the preview. Registered sheets must stay unmirrored.
- [ ] **Print bleed and scale** (`07`) — Print the scale check at 100% and measure both axes. Compare a sticker with and without bleed. Only the ink should expand. Check the four reserved corners.
- [ ] **Check print scale** (`scale`) — Print the scale PDF at 100% and again at 95%. Enter both measured lengths. Check each reported percentage against the print settings. No automatic correction is applied.
- [ ] **Batch mats** (`11`) — Try two colours on three plain mats. Check quantities, inner cuts first and confirmation per mat. Interrupt a batch and verify pending mats stay unsent.

## Design

- [ ] **Linked picture traces** (`01`) — Have five new makers trace the sticker sheet offline. At least four should find all six outer paths in three minutes without help. Check alignment after rotation and reopening.
- [ ] **Group editing** (`04`) — Rename, lock and reorder nested objects with the keyboard. Reopen and check stacking and locks. Hidden artwork must still appear in the output summary.
- [ ] **Combine and Stipple previews** (`09`) — Try artwork with holes and mixed outputs. Inspect crossing dots and conversion warnings. Cancel must leave the design intact. One Undo must reverse Apply.
- [ ] **Fit to path** (`10`) — Fit a label to a custom guide, reverse it and reopen on a computer missing its font. Check the warning and placement. Remove the guide and keep the words editable.
- [ ] **Merge colours** (`merge`) — Merge two close vinyl colours in an imported group. Check the remaining swatches and cut counts. Locked objects and the other colour channel must stay unchanged. Undo once.
- [ ] **Duplicate cut paths** (`duplicates`) — Check a real SVG with stacked contours. Locate a repeat, then isolate one colour. Confirm that deliberate extra passes add no warnings and no paths are removed.

## Desktop

- [ ] **Editable SVG exchange** (`05`) — Round-trip a grouped two-colour design through another editor. Check solid fills and lines, a 60 mm span within 0.1 mm and one path per colour.
- [ ] **DXF import** (`dxf`) — Import a drawing with layers and blocks from another CAD program. Measure a known span within 0.1 mm. Check that shapes drawn as separate lines arrive closed and that no fill repeats its outline.
- [ ] **Draft recovery** (`08`) — Interrupt two edited test windows. Recover separate offline copies with sharing off. Verify the originals are unchanged and a discarded draft stays discarded.
- [ ] **Keyboard and display checks** (`desktop`) — Check Nord and Breeze on Linux, macOS and Windows at 960 × 640 and 1360 × 860. Try long names, keyboard focus after Cancel, screen reader labels and Stop.

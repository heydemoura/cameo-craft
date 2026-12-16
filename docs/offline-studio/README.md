# Offline studio design handoff

For Porygon, with a copy for Brock. This branch contains design files only. No merge is needed to use them.
Start with [the build brief](Build-brief.md) for panel placement, numeric steps and shortcut bindings.


1. Read [the interaction spec and acceptance checks](Porygon-UX.md). Sections 2–5 cover the first implementation priorities. Section 11 maps the UI to the pinned Craft components.
2. Download [Cameo-Craft.html](Cameo-Craft.html) and open it locally. Change the row count, preview Fill page, then cancel or add copies and undo. **Object → Group** opens the stacking exercise. **Design** switches between independent examples of Transform, Align, Modify and Style. **Notes** contains the entire spec.
3. Compare the [desktop](Desktop.png) and [phone](Phone.png) previews. The narrow layout is for reviewing this prototype from a phone. The native target is still desktop.

The prototype models selected interactions. Reference controls open notes. It has no machine access or persistent document state.

## Before wiring commands

- Keep duplicate and paste group IDs independent. The clipboard in b518e8f assigns leaf IDs but also needs fresh group IDs.
- Follow the result selection behavior in `7c99874`. Select the outputs and retain untouched selected shapes. The Crop and Detach Lines examples in Design → Modify illustrate these cases.
- Count motifs separately from returned leaf counts. Rotate copies uses the requested new count plus one. Fill page moves the source to the usable top-left and takes a single gap.

![Replicate preview showing one selected moth and eight proposed placements](Desktop.png)

## Modify regression checks on 7c99874

1. **Crop** — Select three 20 × 20 mm squares. In back-to-front order, put their top-left corners at (0, 0), (100, 100) and (10, 10) mm. The result replaces the bottom square. Both the original middle square and the 100 mm² intersection remain selected.
2. **Detach Lines** — Select a path containing a square and a separate line, plus an independent rectangle. Expect two detached pieces and the untouched rectangle, all three selected.
3. **Divide** — Use the two overlapping squares from the Crop example. The three selected regions have shoelace areas of 300, 100 and 300 mm². The total is 700 mm².

One Undo should restore the input geometry and selection. The two earlier workarounds restricting Crop to exactly two inputs and Detach Lines to homogeneous selections are retired.

## Native review for Porygon · 7c99874

- **Objects** — In the Linux build the new six-button row sits inside the scrolling body. With eight objects it scrolls out of view, while the older pair of Bring to front and Send to back controls remains fixed. Replace the pair in `DockPanels::footer` with the six actions and remove the copy in `objects_panel`. Use named Craft icons for the first and fourth buttons. The current font renders both outer arrow characters as missing glyphs.
- **Mixed Detach Lines** — The original geometry and selection now survive. In the test with a compound path below a rectangle, the new pieces appeared above the rectangle. To preserve the visual stack, replace each split input in its own stack slot and leave the order of other objects unchanged.

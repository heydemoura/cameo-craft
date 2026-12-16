# Offline studio design handoff

For Porygon, with a copy for Brock. This branch contains design files only. No merge is needed to use them.
Start with [the build brief](Build-brief.md) for panel placement, numeric steps and shortcut bindings.


1. Read [the interaction spec and acceptance checks](Porygon-UX.md). Sections 2–5 cover the first implementation priorities. Section 11 maps the UI to the pinned Craft components.
2. Download [Cameo-Craft.html](Cameo-Craft.html) and open it locally. Change the row count, preview Fill page, then cancel or add copies and undo. **Object → Group** opens the stacking exercise. **Design** switches between independent examples of Transform, Align, Modify and Style. **Notes** contains the entire spec.
3. Compare the [desktop](Desktop.png) and [phone](Phone.png) previews. The narrow layout is for reviewing this prototype from a phone. The native target is still desktop.

The prototype models selected interactions. Reference controls open notes. It has no machine access or persistent document state.

## Before wiring commands

- Keep duplicate and paste group IDs independent. The clipboard in b518e8f assigns leaf IDs but also needs fresh group IDs.
- Prevent accidental selection loss in 273f474. Require exactly two eligible shapes for Crop. Disable Detach Lines for mixed single-contour and multi-contour inputs until the operation preserves ineligible siblings.
- Count motifs separately from returned leaf counts. Rotate copies uses the requested new count plus one. Fill page moves the source to the usable top-left and takes a single gap.

![Replicate preview showing one selected moth and eight proposed placements](Desktop.png)

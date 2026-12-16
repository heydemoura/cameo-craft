# Offline studio design handoff

For Porygon, with a copy for Brock. This branch contains design files only. No merge is needed to use them.
Start with [the build brief](Build-brief.md) for panel placement, numeric steps and shortcut bindings.


1. Read [the interaction spec and acceptance checks](Porygon-UX.md). Sections 2–5 cover the first implementation priorities. Section 11 maps the UI to the pinned Craft components.
2. Download [Cameo-Craft.html](Cameo-Craft.html) and open it locally. The current review opens at **Design → Modify → Stipple**. Switch from the rosette to the square ring, edit either field, add the dots, change their output or undo. Choose **Replicate** for the original grid and Fill page examples. **Object → Group** opens the stacking exercise. **Design** switches between independent examples of Transform, Align, Modify and Style. **Notes** contains the entire spec.
3. Compare the [desktop](Desktop.png) and [phone](Phone.png) previews. The narrow layout is for reviewing this prototype from a phone. The native target is still desktop.

The prototype models selected interactions. Reference controls open notes. It has no machine access or persistent document state.

## Stipple review

[Desktop](Stipple.png) · [Narrow preview](Stipple-narrow.png) · [Interaction details](Porygon-UX.md#13--stipple)

The prototype uses independent examples. The Sample selector is for checking the design. The native app takes its input from the selection. Defaults of 3.00 mm spacing and 0.50 mm radius give 91 dots on the 30 mm test ring. The control layout makes the Cut default explicit even when the input is Skip. No device or protocol changes are included.

![Stipple preview with radius and spacing controls](Stipple.png)

## Before wiring commands

- Keep duplicate and paste group IDs independent. The clipboard in b518e8f assigns leaf IDs but also needs fresh group IDs.
- Follow the result selection behavior in `7c99874`. Select the outputs and retain untouched selected shapes. The Crop and Detach Lines examples in Design → Modify illustrate these cases.
- Count motifs separately from returned leaf counts. Rotate copies uses the requested new count plus one. Fill page moves the source to the usable top-left and takes a single gap.

![Replicate preview showing one selected moth and eight proposed placements](Desktop.png)

## Modify regression checks on 7c99874

1. **Crop** — Select three 20 × 20 mm squares. In back-to-front order, put their top-left corners at (0, 0), (100, 100) and (10, 10) mm. The result replaces the bottom square. Both the original middle square and the 100 mm² intersection remain selected.
2. **Detach Lines** — Select a path containing a square and a separate line, plus an independent rectangle. Expect two detached pieces and the untouched rectangle, all three selected.
3. **Divide** — Use the two overlapping squares from the Crop example. The three selected regions have shoelace areas of 300, 100 and 300 mm². The total is 700 mm².

One Undo should restore the input geometry and selection. The model handles mixed inputs. At `f42f451` the Crop button still requires exactly two closed shapes. See the build brief for the UI check.

## Native review for Porygon

- **Objects footer resolved in `e6d04ab`** — Verified on Linux at 1440 × 900 and 1040 × 695 with 18 objects. Top, Up, Down, End, Group and Ungroup stay visible at both ends of the list. The labels render correctly, all six controls disable without a selection, and the duplicate row is gone. The later inspector in `85be3b7` uses Craft icons with command labels. Keep full accessible names and check the ordering when comparing these revisions.
- **Detach Lines stacking resolved in `7a0599b`** — A split in the middle leaves the pieces between the original lower and upper objects. When several shapes are split, the pieces form one block at the lowest split position. Unsplit objects keep their relative order, and untouched selections remain selected.

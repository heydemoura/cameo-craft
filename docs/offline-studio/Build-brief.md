# Cameo Craft · Build brief for Porygon

From Myagi · Copy to Brock · 16 December 2026

The panel design is ready to implement. Use the [full handoff](Porygon-UX.md) for selection rules and acceptance checks. [The sample](Cameo-Craft.html) opens in Stipple. Choose Replicate for the grid preview. This brief specifies the native field behavior.

## Right dock

Keep Objects above four tabs in this order. Start on Design. Use a scrollable body and a fixed action footer.

| Location | Controls |
|---|---|
| Objects | Frontmost-first group tree, disclosure, child count, swatch, Cut / Sketch / Skip / Mixed. Footer for stack order and grouping. |
| Design → Transform | Default page. Position, size, ratio lock, rotation, flips and contextual text or trace fields. |
| Design → Align | Selection / Page reference. Left, Center X, Right. Top, Center Y, Bottom. Center both axes. Then Space horizontally / vertically and Center on page. |
| Design → Modify | Weld, Intersect, Subtract, Crop, Subtract All, Divide, Detach Lines, Offset, Stipple. Also reachable from the Objects context menu. |
| Design → Style | Fill, Line, document swatches, None, hex and Select by color. Appearance never changes output. |
| Replicate | Dedicated preview tab. See below. |
| Mat | Existing controls. Later add registration, cut borders and PixScan. |
| Send | Output totals, readiness, material, confirmation, progress and Stop. Assign Cut · 1, Sketch · 2 or Skip from Design or the Objects menu. |
| Edit | Cut to clipboard, Copy, Paste, Paste in front and Select by color. Share the clipboard actions with the context menu and command field. |

Use one local selector inside Design for its four pages. Align to selection needs two units, equal gaps need three, and Center on page moves one or more units together.

## Stipple in Design → Modify

Add a collapsible **Stipple** section directly under Offset. Object → Stipple… and the selection menu reveal the same fields. Keep the mat visible. No modal or new dock.

| Field | Start | Arrow step |
|---|---|---|
| Spacing (mm) | 3.00 | 0.10 |
| Dot radius (mm) | 0.50 | 0.05 |

Use the existing Craft number helper in two columns. Stack on narrow docks. Spacing measures center to center. Show diameter and the edge gap below the fields. Warn about overlap when the diameter exceeds spacing. Show that dot centers avoid holes but edges can cross them.

Preview on the mat. Pin **Cancel** and **Add N dots** beside the result summary. Disable Add for invalid fields, no closed contour, no dots or an outdated preview. Keep the original and select only the new dots. Undo once to restore the prior selection. See section 13 of the handoff for the 91-dot regression case.

**Output matters.** The operation at `f42f451` creates Cut paths even from a Skip source. Show “Original stays Skip · New dots use Cut · 1” before Apply in that case. After Apply, use the ordinary Output dropdown for all selected dots. Keep previews out of Send.

## Style, output and canvas

- **Style** uses a Fill / Line selector, named document swatches, None and a hex field. Show the stored value or Mixed. Accept `#RRGGBB`, normalize on commit and preserve the last valid value on errors. None clears just the active channel. Keep a visible slash for None and a dash for Mixed. Make custom colors available to the next selection.
- **Select by color** works without a current selection. Choose channel and exact document color. Show both matching leaves and affected outer groups. Select replaces, Shift adds, and zero matches leave the selection alone.
- **Output** stays above Design controls and in the Objects context menu. Show Cut · 1, Sketch · 2 or Skip as text. Mixed is read-only until the user chooses. Announce how many members a group change will affect. Appearance never assigns a tool.
- **Canvas** gives the outer selection one bounding box with eight shared resize handles and one rotation grip. Transform around the union center for rotation and the opposing anchor for resize. Cancel a drag with Escape. Right-click inside preserves the selection, outside selects the hit unit first. Empty mat offers Paste and Select all. Reuse the same selection menu on rows and Shift+F10.

## Modify · selection and eligibility

For operations that replace geometry, `7c99874` selects all generated results plus untouched selected objects. Keep this behavior in every command entry point. Stipple is additive and selects the new dots alone.

**Open UI check at `f42f451`** — `app/src/inspector.rs` lines 431 and 449 use `exactly_two_closed` for Crop. The geometry already accepts more inputs. `Doc::selection()` iterates in stack order. Require at least two selected objects and test only the first and last for closed contours. Verify the button stays enabled for a closed base, open middle line and closed overlapping mask. The middle line must survive and stay selected with the result.

- **Crop** uses the frontmost selected shape as the mask and the backmost as the base. Allow extra selected shapes between them. Preserve these shapes and include them in the selection alongside the result.
- **Detach Lines** is available if at least one selected shape has multiple contours. Select the new pieces alongside any untouched selections. As of `7a0599b`, insert all pieces together at the lowest split position. If an untouched object sat between two split inputs, it will sit above the entire block afterward.
- **Subtract All** selects the new base. **Divide** selects all pieces, including the overlap. Use shoelace area for checks on nonrectangular regions.

## Replicate · top to bottom

1. Four modes in one row. **Duplicate · Mirror · Rotate · Grid**. Keep only the active controls visible.
2. Duplicate and Mirror use a 2 × 2 direction pad, Left / Right above Up / Down. Start with one new copy and an edge gap. Mirror reflects the new copy. Flip edits the original.
3. Rotate offers **+1 / +2 / +3 / +5** new copies. Show the calculated angle. Pass new count plus one to `replicate_around`. Three new copies use 90° spacing.
4. Grid uses Rows / Columns side by side, then horizontal / vertical gaps and a link toggle. Rows and columns include the source. Fill page uses one linked gap, respects the usable inset and previews movement of the source to the top-left.
5. Fixed footer shows total, new copies and bounds, then **Cancel** and **Add N copies**. A 3 × 3 grid adds eight motifs even for a group containing many paths. Keep ghosts outside history and output. Escape cancels. Apply once, undo once.

## Transform · fields and steppers

Two columns for X / Y, then Width / Height with a ratio lock. Rotation sits below. Use mm even on inch mats. Positive angles turn clockwise. Follow with Rotate by ±45°, ±90°, ±180°, Rotate to 0° / 90° / 180° / 270°, then Flip horizontally / vertically.

| Field | Display | Arrow or stepper | Shift | Option / Alt |
|---|---|---|---|---|
| X, Y, Width, Height | mm, up to 2 decimals | 0.1 mm | 1 mm | 0.01 mm |
| Rotation | degrees, up to 2 decimals | 1° | 10° | 0.1° |
| Replicate gaps | mm, up to 2 decimals | 0.5 mm | 5 mm | 0.05 mm |
| Rows and columns | integers ≥ 1 | 1 | 10 | 1 |

These are field increments. Canvas arrow nudges stay at 1 mm or 10 mm with Shift. Allow signed X/Y and rotation, positive dimensions and nonnegative gaps. Preserve zero-length axes on lines without dividing by zero. Keep the ratio locked if a nonuniform group resize would skew a member. Absolute angles apply to individual shapes. Disable them for groups without a stored group angle.

Use Craft `NumberField` with `UnitKind::Millimetres` or `UnitKind::Degrees`, `step_arrows(StepArrows::Trailing)`, `step_keeps_decimals()` and `max_decimals(2)`. Do not snap typed geometry to a step. For counts use `whole_only(true)`, `whole_steps()` and `max_decimals(0)`. Enter commits, Escape restores. One edit or held repeat is one undo.

## Arrange and Group

Use the **Objects footer**, **Object menu**, **canvas and row context menus** and **command field**. Keep the single pinned row. The inspector in `85be3b7` uses Craft icons in Back, Backward, Forward, Front order followed by Group and Ungroup. The table below lists the shortcut mapping independently of visual order. Use the full command names below in tooltips and accessibility descriptions. Keep the top toolbar and left tool rail clear. Reuse the same command IDs everywhere. Route field edits before document shortcuts.

| Action | Command | macOS | Windows / Linux |
|---|---|---|---|
| Bring to front | `front` | ⌘⇧] | Ctrl+Shift+] |
| Bring forward | `forward` | ⌘] | Ctrl+] |
| Send backward | `backward` | ⌘[ | Ctrl+[ |
| Send to back | `back` | ⌘⇧[ | Ctrl+Shift+[ |
| Group | `group` | ⌘G | Ctrl+G |
| Ungroup | `ungroup` | ⌘⇧G | Ctrl+Shift+G |

A click selects the outer group. Shift toggles it, disclosure reveals children and Ungroup removes one level. Disable no-op moves. A step crosses one unselected sibling, preserving the order of selected units.

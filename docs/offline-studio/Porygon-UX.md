# Cameo Craft · Offline studio

For Porygon · Product design by Myagi · Copy to Brock · 16 December 2026

**Review files** · [Interactive prototype](Cameo-Craft.html) · [Stipple](Stipple.png) · [Narrow preview](Stipple-narrow.png) · [Replicate](Desktop.png)

This is a proposed interaction contract for the supplied inventory. Use the existing geometry, document history and device capabilities as the source of truth. These decisions target the inventory in Brock’s brief. They do not claim exact Silhouette Studio behavior. The accompanying HTML uses isolated sample scenes. Start with the rosette or the square ring in Stipple. Try Object → Group for the stacking exercise. Use the Notes selector for the full handoff. It never connects to a machine.

## 01 · Where things live

Keep the drawing area at its current width. The left rail is for tools that change pointer behavior. Use the existing options bar for frequent actions. Place a new **Object** menu between Draw and View. Keep File and Edit in place.

- **Objects**, upper right, always shows hierarchy, order and output. Put the four stack actions, Group and Ungroup in its fixed footer. One contextual menu works on both the canvas selection and Objects rows.
- **Design**, lower right, opens on Transform. One local selector switches between Transform, Align, Modify and Style. Keep exact geometry and text or trace editing here. Keep Output visible for any selection. Switch to a labeled dropdown if the four choices would wrap in a narrow dock.
- **Replicate** gets its own dock tab immediately after Design. Its previews need sustained access to the selection, spacing, count and Apply. Allow undocking like other inspectors.
- **Mat** keeps size, grid, snap and drawing defaults. Reserve its print settings for registration marks, borders and PixScan.
- **Send** stays last. Put the output summary above machine readiness and tool-specific settings. Keep Stop in the toolbar while connected. Keep material settings in Send. With nothing selected, Design offers a short selection hint and a link to Send.
- **Bottom strip** keeps the command field, tool hint, coordinates and view toggles. The field resolves editing verbs to the same commands as menus. No additional palette or device verbs are needed.

The lower dock starts as [Design, Replicate, Mat, Send]. Preserve the current tab when selection changes. Explicit menu navigation reveals a hidden tab, expands its group and moves focus to its first relevant control. Creating text or tracing an image is an explicit edit that opens Design → Transform. View → Reset workspace restores a lost dock.

## 02 · Arrange and groups

Object → Arrange and the selection context menu offer Bring to front, Bring forward, Send backward and Send to back. Keep one fixed Objects footer outside the scrolling list. The footer uses compact icons with those exact accessible names and shortcut tooltips. Show frontmost first. Ctrl or Cmd + ] moves forward, [ moves backward. Add Shift for front or back. A step crosses one unselected sibling per selected run. Preserve internal order. Disable moves with no effect.

Clicking a shape or its row selects its outermost unit. A unit is one ungrouped shape or one outer group. Shift-click toggles that unit. A marquee hit expands to the whole unit. A context click inside the selection leaves it intact. A context click outside first selects the clicked unit. Empty canvas offers Paste and Select all. Shift+F10 or the platform menu key opens the same choices.

Group two or more units with Cmd/Ctrl+G. Gather at the frontmost selected position, preserving stack order and nested membership. Ungroup with Cmd/Ctrl+Shift+G. Remove just the outer level of each group, retain selected loose objects and select the exposed children. Disable Group for a single group and Ungroup when no selected unit is grouped.

Display a disclosure arrow, group name, member count and Cut, Sketch, Skip or Mixed. Expansion only changes visibility. An indented member reveals its own output. Selecting the member still selects the enclosing group. Announce “Part of Luna moth. Ungroup to edit separately.” Avoid an implicit isolation mode. A selected group gets one outlined frame, eight shared resize handles and one rotation grip. Resize from the opposite anchor. Rotate around the frame center. Keep grip sizes stable on zoom. Escape rolls back a drag. Several units get one union frame and subtle unit outlines. The inspector reports units and leaf count separately. Duplicating or pasting remaps every nested ID.

## 03 · Align and spacing

Design → Align and Object → Align use the same commands. The reference defaults to Selection. Show a horizontal row Left, Center X, Right, then Top, Center Y, Bottom. Add a full-width **Center both axes**. Use a separate row for **Space horizontally** and **Space vertically**. Pin **Center on page** beneath these actions.

- Selection alignment requires at least two units. Each aligns to the corresponding edge or center of the union of the rotated world bounds. Center both axes moves every unit to the same center and may overlap them.
- Page reference enables the seven alignments for one or more units, moving each independently against the usable page. **Center on page** always translates the whole selection together, preserving its layout.
- Spacing requires at least three units. Keep the two outer units fixed. Sort geometrically and equalize edge gaps, independently of selection order. If a gap is negative, disclose the overlap before applying. Page reference does not change spacing.
- Keep controls visible with a reason such as “Select three objects or groups to space them.” An align operation creates at most one undo entry, including Center both axes.

## 04 · Transform, rotate and flip

Design → Transform starts with X and Y, Width and Height in mm, a ratio lock and Rotation in degrees. Match the existing single-shape model, including its unrotated local box and rotation about center. Label the reference “Before rotation” for rotated shapes. For multiple units use the world bounding box and label it “Selection bounds”. Position uses the top-left in page coordinates. A locked resize scales around that corner. Allow uniform group scaling. With `set_selection_box` in `app/src/arrange.rs`, lock the ratio when a member is rotated off the quarter-turn axes. Pass both dimensions for a locked resize and refresh from the resulting bounds. A zero dimension must never cause division by zero.

Enter commits, Escape restores, and leaving a valid field commits once. Keep precision internally. Show mixed values as “Mixed” until replaced. Coalesce one drag or typing session into one undo. Preserve text content, fonts, style and tracing parameters below the geometry fields.

- **Rotate by** offers −180°, −90°, −45°, +45°, +90°, +180°. Both half-turns give the same result. Positive angles are clockwise. Pivot the selection as one arrangement about its union center.
- **Rotate to** offers 0°, 90°, 180°, 270° about the object's own center. For several loose shapes say **Set each to**. Disable absolute rotation for groups without a stored group angle. Rotating each component independently would break the artwork.
- **Flip horizontally** reflects left/right about the selection center. **Flip vertically** reflects top/bottom. Keep the existing toolbar icons, rename their tooltips, and expose both under Object → Transform. Move the existing quarter-turn into this same command family.
- **Mirror copy** in Replicate always creates another object. Keep this distinction in the menu, tooltip and command field.

## 05 · Replicate

Object → Replicate opens the dedicated tab. Preserve the selected source as one motif. Measure its world bounds, including rotation. Four modes share a live mat preview, count, Cancel and an Apply button named for the result. Start in Duplicate for a new session. The review sample opens Grid to demonstrate the preview.

- **Duplicate** and **Mirror** each offer Left, Right, Up and Down. Offset by one motif width or height plus the applicable edge gap. Mirror reflects only the new copy across the facing edge plus half the gap. The original stays put. Ordinary Cmd/Ctrl+D keeps the existing small diagonal offset.
- **Rotate copies** offers 1, 2, 3 or 5 additional copies. Place them at increments of 360° divided by the total including the original, around the selection center. Three copies give 90°, 180° and 270°. Show an overlap hint for coincident paths.
- **Grid** has whole Rows and Columns, both including the original. Add horizontal and vertical edge gaps in mm. Default to linked equal gaps. The original occupies the upper-left cell. A 3 × 3 grid has 9 total and **8 new copies**. A 1 × 1 grid has nothing to apply.
- **Fill page** fits complete cells in the usable rectangle, honoring mat size and the current overlap inset. For each axis use floor((usable extent + gap) / (motif extent + gap)). Match `fill_area` by placing the source at the usable top-left, then building right and down. The first implementation takes one gap. Require linked gaps for Fill page and explain the constraint before changing existing values. Announce the source movement and coordinates. Display the old origin until commit. Leave unrelated items untouched and warn about collisions. Never promise packing around them.

Use dashed bounds and ghosted artwork for proposed placements. Label preview count in text. Keep proposals out of Objects, document history, clipboard, export and machine jobs. Recompute on mat or setting changes. Cancel on selection change, leaving Replicate, Escape or Cancel. Restore the original exactly. Invalid counts, negative gaps, a zero pitch, no fit or an out-of-bounds placement disable Apply with a specific fix. Show a count before allocating large grids and cap only the rendered preview if needed.

Map one directional copy to `replicate_side(side, 1, gap, mirror)`. If repeat count is later exposed, odd positions are mirrored and even positions keep the original orientation. Pass **new copies + 1** into `replicate_around`. Grid takes both gaps. Count placements in the UI. The Rust helpers return leaf counts, so a three-part group repeated eight times means 8 new copies and 24 new leaves.

Apply once, create independent IDs per copy, preserve grouping, appearance and output, and select the new units. One Undo restores the source position and previous selection. A second click cannot repeat an already completed preview. Use the same semantics for command-line entry.

## 06 · Modify

Keep the Objects menu shortcut **Modify…** and expand Design → Modify on activation. Group Weld, Intersect, Subtract, Crop, Subtract All and Divide in one two-column grid. Put Detach Lines in a separate row and retain Offset distance, Round corners and Add offset outline in a separate section. A short before/after diagram and sentence explain which contours survive. Show the front and back objects explicitly for stack-sensitive actions.

- Weld joins closed areas. Intersect keeps the common region of all inputs. Subtract uses higher objects as cutters on the backmost shape.
- With the geometry in `7c99874`, Crop clips the backmost selected shape to the frontmost selected mask. The result occupies the back object’s position. Keep every selected object between them unchanged and selected. Subtract All removes every higher shape from the bottom object and keeps the result at the bottom position. Its silhouette can match Subtract, which places the result at the top selected position. Distinguish the resulting stack position in the preview. Divide tiles the union. Keep the shared region as an independent piece. In the example with an arch and a circle, show the arch alone, circle alone and their overlap. Detach Lines splits a multi-contour object into separate shapes.
- Require two or more eligible closed objects for area operations. For Crop check the two extreme operands, regardless of how many objects are selected between them. Enable Detach Lines when any selected shape has multiple contours. Only split those shapes. Enable Offset with at least one supported contour. Explain invalid inputs. Never silently discard open paths or mixed output assignments.
- If a grouped operand would be flattened, require ungrouping or explicit conversion first. Preview destructive replacements and warn when text or trace editability is lost. Empty results leave originals intact. For multiple results retain the relevant source styles and output where unambiguous. Require a choice for conflicting output. Select the results and record one undo step.

**Selection after replacement** — Select every generated result and keep untouched selected objects selected. Crop produces one new object plus any untouched middle objects. Subtract All selects the new base. Divide selects all regions including overlaps. Detach Lines selects all new pieces alongside any unsplit objects. Undo restores the original shapes and selection.

**Preview examples** — With an arch at the back, a square in the middle and a circle at the front, Crop leaves the square and the clipped arch selected. With a two-contour path and a separate square, Detach Lines leaves both pieces and the square selected. Report new and unchanged counts separately. An unsuccessful operation should leave the drawing and selection unchanged.

Use the Stipple section after Offset for dot generation. See section 13 for field and output rules.

## 07 · Clipboard and commands

Edit and the selection context menu provide Cut, Copy, Paste, Paste in front and Duplicate. Use Cmd on macOS and Ctrl elsewhere. Respect focus in text, number and command fields before routing shortcuts to the document. Keep native cursor, selection and clipboard behavior in editors. Do not repurpose the existing tool keys V H R E L P S T.

- Cmd/Ctrl+X cuts to clipboard only after a successful copy. It never contacts the cutter. Cmd/Ctrl+C copies without altering history. Match the clipboard behavior in `b518e8f`. Cmd/Ctrl+V pastes at the original mat coordinates on top of the stack. Cmd/Ctrl+F invokes Paste in front with the current default nudge of +2 mm on X and −2 mm on Y. Include the offset in the tooltip. Warn if a nudge crosses the usable edge. Check the focused host for a Find conflict before binding. Keep the menu action available.
- Keep this clipboard local to the app until external formats are supported. Preserve geometry, transforms, order, nested groups, editable text or image parameters, colors and output. Use `fresh_copies` or equivalent inside the clipboard path. Creating fresh leaf IDs alone leaves a pasted group linked to the source through shared group IDs. Disable Paste for unsupported contents and say why. Announce a coincident paste because the duplicate may be invisible. Select new units. Undo a cut or paste in one step.
- Add command aliases such as `front`, `forward`, `backward`, `back`, `group`, `ungroup`, `align left`, `center page`, `space h`, `rotate by 45`, `rotate to 90`, `flip h`, `replicate`, `modify`, `copy`, `cut`, `paste` and `paste front`. Display the resolved label “Cut to clipboard” for `cut`. Unknown input stays editable. No command initiates a job.

## 08 · Colors and selection

Design → Style shows separate Fill and Line wells, named document swatches, an explicit None choice and a hex editor. Accept `#RRGGBB`, normalize it on commit, and keep the previous value and focus on error. None clears only the active channel. Indicate Mixed with a dash. A slashed swatch means None. Line color and fill are organizational metadata. They never toggle output or change geometry. Keep selected outlines and handles visible against dark, light and transparent art.

Offer **Select by color** in Edit and Style, even without a selection. Choose Fill or Line, then a document swatch with a name, value and match count. Replace selection by default or add with Shift. Match exact stored color, including transparency where supported. Treat None separately. A matching child selects its outer group once. Show “4 matching shapes in 2 groups” before any batch edit. Explain that changing the group affects every member. A zero match leaves the prior selection unchanged.

The Objects row pairs the swatch with a shape name and written output. Keep the original stacking order when selecting a color. No automatic reordering, physical layer changes or tool changes. Custom artwork colors are document data. Chrome, selection and semantic feedback use theme tokens.

## 09 · Sketch and Send

Expose **Output** on Design and in the Objects context menu. Offer Cut · Tool 1, Sketch · Tool 2 and Skip. Preserve legacy Cut and No cut as Cut and Skip. A mixed group shows Mixed until deliberately changed. Indicate the number of affected shapes before applying a group-wide change. Existing drawing tools create the geometry. Selecting Sketch assigns pen output to that geometry. Avoid adding a misleading freehand pointer tool for assignment.

Send summarizes actual paths by assignment, including skipped items separately. Selecting a summary row highlights the related artwork. Distinguish Cut and Sketch paths with line treatment and text as well as color. Preview the actual planned pass order and show only applicable settings. No assumption of tool 2 availability based on the model name. Retain offline design assignment even when disconnected.

If pen support, tool identity or mixed jobs are unverified, block the affected job and say which assignment needs attention. Preserve every assignment. Never convert Sketch to Cut or silently omit Sketch. Require a deliberate user change before sending a different job. Keep Connect, live status, confirmation, progress and Stop. Recheck bounds, current assignments and hardware readiness at confirmation. Preview-only copies are excluded. This proposal adds no device behavior.

## 10 · Later tools

- **Registration marks and borders** belong in Mat → Print & Cut. Show printable area, cut border and reserved zones with different line styles, labels and an overlap count. Send surfaces the same preflight issues.
- **PixScan** starts from File → Import PixScan and opens Mat → PixScan for image choice, calibration, scale verification and a lockable non-output background. Keep the imported photo outside normal output.
- Hide unavailable commands until the supporting capability exists. These are reserved locations for later work.

## 11 · Craft implementation map

The starting point is the current Rust shell and Craft revision ebd422a. These are component suggestions for the native build. The HTML is a review aid.

- Extend `workspace`, `PanelSpecs`, `DockPanels::body` and `footer` in app/src/main.rs. Use `DockArea`, a vertical `Stack`, fixed preview actions and `Section`. Keep the Objects footer outside the scroll region. Use `choice::Segmented` or narrow `pickers::Select` for the Design page. Use the real dock tab control for the four top-level tabs.
- Use `list::{List, ListRow, OpenSet}` with `tree(true)`, stable IDs, front-first display order and a separate expansion set. Start with button and keyboard ordering. If drag ordering is added, restrict it to siblings. Do not let row reordering imply grouping.
- Use `CommandSet`, `MenuItem::command`, `IconButton::command` and `Menu::context` for shared actions. Reuse `EditCommands` for clipboard events and one command dispatcher in app/src/chrome.rs. Add Paste in front and the editor aliases there. Resolve disabled reasons once for all surfaces.
- `bars::AlignAction` supplies six alignment IDs and two gap-distribution IDs. Compose a compact `Row` of named buttons to avoid exposing unsupported distribution variants. Add Center both axes and Center on page explicitly.
- Use `FieldGroup`, `LabelScheme::Inspector`, `NumberField`, `LinkedFields` and ratio or equality links. `choice::Swatch::optional`, `SwatchTable` and `text::HexField` cover colors. Keep selection-independent commands outside any inspector that hides when its target is absent.
- Draw transient previews with the same Craft Canvas transform as the grid and handles. Use its overlay pass, theme-derived strokes and semantic state colors. Keep preview state outside Doc. Respect the user’s theme and density, existing native window minimum and design lint. Never copy browser CSS values into Rust chrome.

## 12 · Acceptance checks

1. Start at 960 × 640 logical points and at normal desktop size. Check Nord and Breeze. Reach every action by keyboard, including a collapsed dock, long object names, a scrolled inspector and the tab overflow menu. Restore focus after dismissal. Never cover Stop with a preview.
2. Group nonadjacent objects, group again, duplicate, step forward, undo, then ungroup once. Verify the nested copies stay independent and the list and canvas agree. A selected group of five is one alignment unit.
3. Align rotated units with unequal sizes. Verify Center both axes can overlap them and Center on page preserves their arrangement. Confirm equal edge gaps for three unlike widths and no history for disabled commands.
4. Rotate a pair by 90° as one piece. Set each loose shape to 90° separately. Verify flipping leaves the count unchanged and mirroring adds one.
5. Grid three rows and three columns. Expect eight new copies. Cancel, apply, undo, change the mat to 12 × 24 and run Fill page again. Check a zero or invalid field, a placement beyond the usable edge and a source whose position changes.
6. Test three overlapping closed shapes, one open line, a text shape and an empty result. Verify every Modify preview matches its committed geometry, attributes, result selection and undo. For Divide, use two 20 × 20 mm squares offset 10 mm on each axis. Check the three areas with the shoelace formula. Expect 300, 100 and 300 mm² in any order, for 700 mm² total. A bounding box overcounts the two notched pieces. Account for interior holes when summing compound paths.
7. Copy inside a text field and on the canvas. Check Paste at identical coordinates and Paste in front at (+2, −2) mm. After either action the pasted group must be independently selectable and have distinct IDs. Verify document shortcuts are dormant during input.
8. Mix Cut, Sketch and Skip in a group. Change Fill and Line. Confirm the output summary is unchanged, a matching child selects the group once, and unsupported Sketch blocks sending. On Mac, select the lower tab before inspecting its accessibility subtree. Hardware verification stays with Brock.

## 13 · Stipple

Design → Modify ends with Combine, Offset and Stipple in that order. Reuse the existing scroll area and a collapsed Craft `Section` after Offset. Object → Stipple… and the selection context menu reveal it and focus Spacing. Avoid a modal so the artwork stays in view.

- Start with **Spacing (mm)** at 3.00 and **Dot radius (mm)** at 0.50. These proposed defaults match the ring example. Reuse the inspector `number` helper, two columns, trailing arrows, two decimals. Step by 0.10 and 0.05 mm respectively. Preserve typed precision to two decimals. Stack before labels clip.
- Spacing means the center distance along a row. Show diameter and edge gap using twice the radius and spacing minus diameter. For negative gap show “Dots overlap by … mm” and allow a deliberate choice. Include “Dot centers avoid holes. Edges may cross outlines.” The placement test uses even-odd parity on the center. It does not clip circles.
- Enable for at least one shape with a closed outline. Report skipped open-only objects in a mixed selection. For no eligible shape show “Select a closed shape.” Require positive finite values. For an empty result show “No dots fit. Reduce radius or spacing.” Associate messages with their fields. Disable Add while invalid or recomputing. Keep field focus during updates.
- Render a live overlay without allocating document IDs, appending Objects rows, changing selection, adding history or entering Send. Use the same placement calculation for preview and commit. Bound the candidate count before allocating geometry. Invalidate on field, geometry or selection changes. Clear stale overlays immediately. Cancel or Escape removes the draft. Avoid silently applying to a different selection.
- Pin a result count, output summary, **Cancel** and **Add N dots**. The original keeps its assignment. At `f42f451` new dots are **Cut · 1**, including from a Skip source. Say this before applying. Give selected dots the standard Output control after Apply. Never infer pen output from dot size or color.
- Apply once. Insert the new paths together above the top selected shape. Leave all source objects unchanged. Select only the new dots. Keep the Objects list flat unless explicitly grouped. Undo restores the original selection and artwork in one step. Redo restores the same dots. The study’s sample chooser is for design review only.

**Native checks at f42f451** — Use a 30 × 30 mm square with a centered 10 × 10 mm square hole. The source is Skip. With spacing and radius of 3.00 and 0.50 mm expect 91 dots. A center at (20, 15.5) mm has an edge at (19.5, 15.5) mm inside the hole. At 5.00 and 1.00 mm expect 32 dots. At 3.00 and 0.75 mm expect 91 dots. Check Undo, Redo, selection and output in each case.

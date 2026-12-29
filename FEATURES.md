# Included features

Cameo Craft lets you design a project, print a sheet and cut it on a
Silhouette CAMEO 5 Alpha over Bluetooth LE or a CAMEO 2 over USB
(experimental). You can work offline through **Cut Preview**.
[Choose a machine](README.md#choose-a-machine) when ready to cut.

[Project guide](README.md) · [Roadmap](ROADMAP.md) · [Manual test checklist](EXPERIMENTAL.md)

This guide covers Cameo Craft 0.8.2. Open **Help → Experimental features**
to see which workflows still need manual verification. The checklist includes
the manual checks for roadmap items 01–12 and the new tools below.

## Start page and tabs

- The [Start page](README.md#start-page-and-tabs) shows recent projects with a
  picture of each page. Search them, open one or take it off the list.
- Each design opens in its own tab with its own undo history, zoom and
  workspace. Copy and paste between tabs.
- Closing a tab or the window asks about unsaved work first.

## Updates

- [Cameo Craft tells you about new releases](README.md#updates) when it opens
  and installs them for you. Skip the notice, or turn it off and use the
  title bar’s **Update available** button when you like.
- Updates must be signed. A release that can’t be confirmed as the original
  isn’t offered or downloaded.

## Open and save artwork

| File | What you can do |
| --- | --- |
| `.cameo` | Save and reopen editable text, shapes, groups, colours, pictures, traces, output assignments, paper settings and registration marks. The reader supports v1–v7. Saving laser operations requires v7. Saves use the earliest format that preserves all features, including layers, bleed, fitted text and mat photos. |
| SVG | [Import editable](README.md#import-and-export-svg-paths) keeps supported solid colours, groups and separate objects. Outlines only creates one shape. Export writes paths, converting text and traces. |
| DXF | [Import editable](README.md#import-dxf-drawings) keeps size, layers, blocks and colours, and joins lines and arcs that meet. Choose the units when the file doesn’t name them. Text, dimensions and hatch patterns are omitted. |
| PNG, JPEG, GIF, WebP, BMP, TIFF | Place a picture for printing. Use **Trace for cutting** to add an editable outline that moves with the picture. |
| PDF | Place up to 20 pages as separate pictures on the same sheet. They can overlap. Oversized pages shrink to fit. Rendering is limited to 300 dpi and 6,000 pixels on the longest side. |

[Print or save a PDF](README.md#design-and-print) of the sheet. **Print**
opens the system print dialog on macOS and the PDF viewer on Linux and
Windows. Print at actual size to preserve dimensions. Cut guides stay off
the sheet unless you enable **Page Setup → Print → Print the cut lines too**.

## Laser cutting and engraving

The experimental [Laser workspace](LASER.md) targets the Creality Falcon A1
10 W. Open `examples/Alpine.cameo` to preview scoring and cutting. Try
`examples/Orbit.cameo` to see a dithered picture, filled shapes and nested cuts.
Both examples use placeholder settings.

- Assign operations, review the run order and inspect travel on the bed.
- Export G-code to a new file on disk or on a dedicated microSD card.
- Use **Laser → USB → Use simulator** to practise framing, pause and resume.
  The published builds allow read-only USB diagnostics on a real controller.
  Physical USB motion is disabled.

## Draw and edit

- **File → Recover drafts** [restores unsaved copies](README.md#recent-projects-and-draft-recovery) in separate offline tabs.
- **File → New window** opens an independent window. You can also
  use ⌘⇧N on Mac or Ctrl+Shift+N on Windows and Linux.
- [AI agents (MCP)](README.md#connect-an-ai-agent-with-mcp) can inspect a
  shared design, add editable shapes and trace a placed picture or inline
  PNG or JPEG. Pause access or undo a batch directly in the app.
- **Page Setup** starts at A4. Choose a preset or custom size, orientation
  and units. Zoom, fit the page to the window, show the grid or snap to 1 mm.
- In the **Design** command field, type a tool name or a command such as
  `fit`, `snap`, `group` or `preview` and press Enter.
- **Draw** rectangles, ellipses, lines, polygons and stars. Use
  [Freehand](README.md#design-and-print) for strokes with adjustable
  smoothing and optional closure.
- [Edit points](README.md#edit-points) on one ungrouped vector at a time.
  Add, move or delete points, including points around a hole. Enter
  coordinates in millimetres for precise placement.
- **Text** uses installed fonts. Adjust size and letter spacing, or
  [curve a single line](README.md#curve-text) up to a full circle in either
  direction or [fit text to a custom guide](README.md#fit-text-to-a-custom-path). The text stays editable.
- **Style** sets fill and line colours independently. Use the picker, hex
  values or swatches. **Select by colour** finds matching objects. Shift-click
  adds matches, and a matching group member selects the whole group.
  [Merge colours](README.md#merge-colours-and-check-repeated-cuts) replaces exact matches without recolouring siblings.

## Arrange the page

- **Objects** lists the front object first. Change stacking order, group
  objects or nest groups. Selecting a member selects its outer group.
  [Edit group](README.md#edit-inside-a-group) opens a group to edit its children. Rename, lock or hide objects on the canvas. Hiding preserves output.
- **Edit** lets you undo, redo and copy between designs in the app.
  **Paste** keeps the original coordinates. **Paste in front** shifts
  the copy 2 mm right and 2 mm up.
- **Transform** sets position and size in millimetres, locks proportions,
  rotates and mirrors. **Align** works against the selection or page.
  Distribute three or more objects with equal gaps across or down.
- **Replicate** previews duplicates, mirrored copies, rotated copies and
  grids. Fill the page with copies or cancel before applying.
- [Nest on page](README.md#nest-designs-on-the-page) packs existing objects
  by their rectangular bounds. Set the gap and margin and allow optional
  90° turns. Group pictures with their traces to keep them together.

## Prepare cut paths

| Task | Where to start |
| --- | --- |
| Cut around everything on the canvas | **Trace Canvas**, then adjust the cut line in the **Trace** tab. |
| Cut around a picture | [Trace](README.md#check-the-cut) with **Image lines** for interior detail or **Silhouettes** for outside edges. Adjust smoothing and speck removal. Add 0–10 mm of cut offset without resizing the print. |
| Combine shapes | [Modify → Combine](README.md#preview-shape-edits) previews Weld, Intersect, Subtract, Subtract all, Crop and Divide. Exclude or make a compound path to remove overlaps or create holes. **Detach lines** separates outlines. |
| Add a border | **Modify → Offset** adds an inner or outer outline up to 10 mm from a closed shape. Round the corners if needed. Set the original to **Skip** to cut only the new outline. |
| Fill an area with dots | [Modify → Stipple](README.md#preview-shape-edits) previews staggered rows with adjustable spacing and dot radius. Dashed dots mark edge crossings. New dots use Cut and the original keeps its output. |
| Place holes along edges | [Rhinestones](README.md#make-a-rhinestone-template) spaces holes along outer and inner outlines using a diameter and minimum gap. The original switches to Skip. |
| Remove excess vinyl | [Weeding](README.md#weed-vinyl) adds a box with optional row and column cuts in clear gaps between objects. |

## Preview, print and cut

**Sheet checks** includes [duplicate path warnings](README.md#merge-colours-and-check-repeated-cuts)
and links to the affected objects. [Print bleed, scale measurements and pass review](README.md#check-the-cut)
separate printed ink from cutter movement. Save [cutter-specific presets](README.md#save-a-material-preset),
mirror a transfer or [plan plain mats](README.md#plan-a-batch-across-mats)
with confirmation for each sheet. [Mat photos](README.md#align-a-mat-photo-reference)
remain reference-only and disable cutter output.

**Cut Preview** shows the mat and red cut paths. Turn off **Show artwork** to
inspect the paths alone. Each object's output determines what reaches the
machine.

| Output | Behaviour |
| --- | --- |
| **Cut · Tool 1** | Uses the Alpha’s AutoBlade in holder 1 or the CAMEO 2’s manual blade. [Cut by colour](README.md#cut-by-colour) runs one fill or line colour at a time without changing the saved design or print sheet. |
| **Skip** | Leaves the object out of the machine job. Its artwork can still print. Pictures never reach the blade. |
| **Sketch · Tool 2** | Saves the pen assignment. **Any Sketch shape blocks sending the design**, even outside the chosen colour. Choose Skip to leave it out, or Cut only if you want the blade to follow it. [Pen output is planned](ROADMAP.md#planned). |

- **Machines** lets you connect multiple USB and Bluetooth cutters, see their
  status and select one destination at a time. Each retains its own setup.
- **Mat and material** settings cover 12 × 12 and 12 × 24 inch mats.
  The [larger mat still needs a hardware check](ROADMAP.md#hardware-verification).
  Choose copy paper, light or heavy cardstock, adhesive vinyl, heat transfer
  vinyl, sticker paper or Custom. Adjust depth, force, speed, acceleration,
  1–5 passes and optional 1 mm overlap on closed shapes. On the CAMEO 2,
  set depth manually, use speed 1–10 and force 1–33. Acceleration and
  four-mark registration are Alpha-only.
- A **Cricut Maker 3** (experimental, unconfirmed) uses a pen or the fine-point
  blade with its own pressures. It needs [your machine key](README.md#cricut-maker-3-over-bluetooth)
  and starts only when you press Go on the machine.
- **Test cut** makes a 10 mm square on unmarked material.
  [Print and cut](README.md#print-and-cut-on-a-cameo-5-alpha) uses four
  registration marks. On marked sheets, **Read marks** replaces the test
  square and checks alignment without cutting. Sending scans again and stops
  before cutting if the scan fails.
- **Send to machine** checks readiness and path bounds. The Alpha also
  checks the AutoBlade. On USB, confirm mat, home position and manual
  blade depth. **Stop sending** can leave buffered cuts in progress.
  Cancel on the CAMEO 2 touchscreen to stop motion.

## Desktop and command line

[Desktop packages](README.md#desktop-releases) target Linux x64, Windows x64
and macOS on Intel and Apple Silicon. The separate
[`cameo5a` command line](core/README.md)
supports `info`, `status`, `stop`, experimental Alpha reports and SVG cutting. Running
`cameo5a cut design.svg` previews the commands offline. Sending requires
`--yes`.

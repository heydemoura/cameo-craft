# Cameo Craft roadmap

**Start with the first sticker sheet. Help makers see what will print, what will cut and what needs fixing before they load a mat.**

This proposal prioritises preventing wasted sheets, then reducing repetitive work and adding specialist tools. Hardware tests can run in parallel. No release dates are set.

Reviewed 22 December 2026 against [Release 0.2.0](https://github.com/heydemoura/cameo-craft/releases/tag/v0.2.0). See [Included features](FEATURES.md) and the [project guide](README.md).

Keep offline design and preview on Linux, macOS and Windows. Cameo Craft already has tracing, offsets, curved text, point editing, shape operations, groups, replication, rectangular nesting, colour filtering, weeding and PDF sheets. It also supports separate windows, opt-in MCP editing and a choice of cutters. Build on these tools.

## Implementation status · 23 December 2026

The development branch has implementations for 01–12. The original scope
and acceptance tests follow below. Manual acceptance is still open.
[Experimental features](EXPERIMENTAL.md) lists each check by roadmap number
or short ID. Checklists are available in both workspaces under **Help**.

| Area | Implemented in this branch | Remaining evidence |
| --- | --- | --- |
| 01–03 | Linked traces, shared review, whole-sheet registration checks, ordered passes and duplicate path advice | Timed sticker trial, registration failures and physical pass order |
| 04–08 | Nested edits, editable SVG, exact colour merge, cutter presets, bleed, print measurements and offline recovery | Real designs, application interoperability, measured prints and cuts, interrupted desktop sessions |
| 09–12 | Non-destructive previews, text on guides, per-mat confirmation and photo calibration | Real project trials, supervised batch cancellation and grid measurements. Photo jobs stay locked. |
| Hardware | Experimental CAMEO 2 USB, Alpha mat and tool reports and offline comparisons | USB trials, measured long-mat replies and positive pen identification. Sketch dispatch stays blocked. |

The [competitor review](COMPETITORS.md) explains why colour consolidation,
duplicate advice and print-scale comparison came first. Next candidates are
fixed-position colour sequences and reversible contour omission.

### Maintaining the experimental list

Add each workflow needing manual evidence to the registry in
[`experimental.rs`](app/src/experimental.rs). Use its label at the control.
Describe the equipment, action and observable result. From the repository
root, regenerate the list with `cargo run --locked -q -p cameo-craft -- --experimental > EXPERIMENTAL.md`.
The desktop test suite checks unique IDs, completeness and the generated file.
For promotion, review recorded results first, then update the registry,
control labels and documentation together. Keep physical checks independent
of the list. Recording results must never unlock a cutter.

## Original plan after 0.2.0

### First change

Begin in Cut Preview. When the whole document contains just one untraced picture, add a button that opens Trace for cutting on that image. Reuse the existing trace choices. Cancel must preserve the design and return focus. Then add the linked result and one-step Undo.

## Priorities

**Now** — link artwork, fix sheet warnings and review passes.

**Next** — edit groups, retain SVG colours, save settings, control bleed and recover work.

**Later** — preview complex edits, fit text, split batches and explore photo alignment.

Sizes are relative estimates of scope. Medium changes extend an existing workflow. Large changes span several tools or the project format.

### Now · Get the first sheet right

The sticker sample opens with six designs and zero cut paths. Let makers trace all six and check the result offline.

#### 01 · Keep artwork and cut lines together

**Medium** · Start here. Offer tracing in Cut Preview and group the result with the picture.

When an untraced picture is present and the whole document has no cut geometry, offer “Trace for cutting” beside the warning. Select that picture in Design. Show Image lines and Silhouettes against the art. Group the picture and trace by default in a single undo step. Expose Edit cut line on the pair so makers can change padding without ungrouping. Offer Detach for independent edits.

**Acceptance test**

Trace Stickers.cameo or a single image of six separate filled circles with Silhouettes. Move, rotate, save and reopen. Verify one printable picture, six aligned outer paths and no interior cuts. Undo on a fresh trace restores the picture alone. Empty colour filters and failed offsets must keep their own remedies and never trigger a duplicate trace.

[Placed traces](https://github.com/heydemoura/cameo-craft/blob/9a23b3719788aa41575fc20f39b20b8d16aa1da2/app/src/main.rs#L808-L832) · [Cricut Attach](https://help.cricut.com/hc/en-us/articles/360009380514-How-to-use-Attach-in-Design-Space)

#### 02 · Show print and cut issues together

**Medium** · Can start alongside 01. Name each problem and take the maker to the affected object.

Share a checklist across Design, Print, Cut Preview and confirmation. Distinguish paper, known printable margins, cut border and reserved corners with labels and line styles. If printer margins are unknown, say so. Separate print issues, cut issues and live machine status. Highlight open ends as advice since some lines are intentional. Select an issue to zoom to it.

**Acceptance test**

Place ink over one mark and a padded path across another. Count each object once per issue everywhere. Clear both warnings after moving them. A white margin alone must pass. A print-only job with zero paths may still print.

[Print checks](https://github.com/heydemoura/cameo-craft/blob/9a23b3719788aa41575fc20f39b20b8d16aa1da2/app/src/print_sheet.rs#L284-L302) · [Send checks](https://github.com/heydemoura/cameo-craft/blob/9a23b3719788aa41575fc20f39b20b8d16aa1da2/app/src/main.rs#L491-L536) · [Path counts](https://github.com/heydemoura/cameo-craft/blob/9a23b3719788aa41575fc20f39b20b8d16aa1da2/app/src/cut_colour.rs#L75-L87)

#### 03 · Preview the exact job

**Medium** · Needs 02. Show Cut, Sketch and Skip together, including excluded colours.

In Cut Preview, list active colour, tool, path count and repeated passes in send order. Select a row to highlight its paths. Use words and line patterns. Pin the destination, next action and blocker at the bottom. Keep Stop in the toolbar during a job.

**Acceptance test**

For six paths and two passes, show six distinct paths and twelve traversals. Compare the proposed order with an offline command capture. Sketch anywhere still blocks Send. Changing machine, colour, material or artwork invalidates confirmation.

[Path counts](https://github.com/heydemoura/cameo-craft/blob/9a23b3719788aa41575fc20f39b20b8d16aa1da2/app/src/cut_colour.rs#L75-L87) · [Send checks](https://github.com/heydemoura/cameo-craft/blob/9a23b3719788aa41575fc20f39b20b8d16aa1da2/app/src/main.rs#L491-L536) · [Design handoff](https://github.com/heydemoura/cameo-craft/blob/10c925b4f712a8ac1c020c8ac3e5ae861ccaff36/docs/offline-studio/Porygon-UX.md) · [Studio Basic](https://silhouetteamerica.freshdesk.com/support/solutions/articles/35000273382-basic-edition-features)

**Ready to move on when**

On the six-sticker sample, each outline lines up with its picture after a move and a reopen. All six paths appear in preview, and an invalid sheet cannot proceed.

### Next · Keep projects editable

Finish organising objects before importing complex files. In parallel, let returning makers reuse material settings and recover their work.

#### 04 · Edit inside a group

**Large** · Build on 01. Name, collapse, lock and isolate objects without dismantling the design.

Extend Objects with rename, disclosure arrows, drag or keyboard reordering and an Edit group action. Escape returns to the parent. Separate edit locks from output. Label canvas-only hiding explicitly and list hidden output in review. Use a versioned reader for new saved fields.

**Acceptance test**

Edit a nested child, undo and reopen. Preserve order, colours, locks and output. A hidden cutting object stays visible in the job summary. Open v1 and v2 files without data loss and keep legacy saves compatible where possible.

[Objects](https://github.com/heydemoura/cameo-craft/blob/9a23b3719788aa41575fc20f39b20b8d16aa1da2/app/src/inspector.rs#L219-L319) · [Project format](https://github.com/heydemoura/cameo-craft/blob/9a23b3719788aa41575fc20f39b20b8d16aa1da2/app/src/project.rs#L1-L76) · [Brother layers](https://support.brother.com/g/b/faqend.aspx?c=us&faqid=faqh00100928_000&lang=en&prod=hf_sdx225eus) · [Studio Designer](https://silhouetteamerica.freshdesk.com/support/solutions/articles/35000273383-designer-edition-features)

#### 05 · Keep SVG colours and groups

**Large** · Needs 04. Let an imported design go straight into Cut by colour.

Offer editable import alongside the current outline mode. Preview physical size, groups, solid fills and strokes. Warn about text, unsupported effects and missing content before import. Start with supported paths. Follow with SVG path export and a clear list of conversions.

**Acceptance test**

Import two 20 mm squares in separate colour groups with a 20 mm gap. Retain a 60 mm span and two selectable colours. Each filter must yield one path. Export and reimport the supported subset within 0.1 mm.

[SVG reader](https://github.com/heydemoura/cameo-craft/blob/9a23b3719788aa41575fc20f39b20b8d16aa1da2/core/src/svg.rs#L1-L33) · [Cricut uploads](https://help.cricut.com/hc/en-us/articles/360009556313-How-to-upload-images-into-Design-Space) · [Studio formats](https://silhouetteamerica.freshdesk.com/support/solutions/articles/35000282776-file-types-and-features)

#### 06 · Save a tested material

**Medium** · Needs 03. Reuse settings by cutter model, tool and material.

Let makers name a Custom preset, duplicate it and revert edits. Keep depth, pressure, speed, repeat count and applicable options visible before use. Offer to save settings after a successful test on unmarked stock. Remind heat-transfer users about mirroring and show its effect before confirming.

**Acceptance test**

Restart and restore a named preset. Reject incompatible settings on a different model. Show manual depth on CAMEO 2. On a marked Alpha sheet offer Read marks in place of Test cut. Never send on preset selection.

[Material controls](https://github.com/heydemoura/cameo-craft/blob/9a23b3719788aa41575fc20f39b20b8d16aa1da2/app/src/main.rs#L1105-L1151) · [Studio Basic](https://silhouetteamerica.freshdesk.com/support/solutions/articles/35000273382-basic-edition-features) · [Cricut Prepare](https://help.cricut.com/hc/en-us/articles/26762475430167-Prepare-screen-Design-Space-Guide)

#### 07 · Separate print bleed from cut padding

**Medium** · Needs 01 and 02. Make borderless stickers possible without moving the blade path.

Add a print-only Bleed control beside the cut padding preview. Compare artwork, print extent and blade path. Show actual-size guidance and a scale check. Offer a calibration sheet before proposing any stored printer correction.

**Acceptance test**

Toggle bleed on a high-contrast sample. The PDF gains edge colour while path coordinates stay identical. Increasing cut padding changes the contour only. Check expanded ink against all four reserved corners.

[Alpha registration](https://github.com/heydemoura/cameo-craft/blob/9a23b3719788aa41575fc20f39b20b8d16aa1da2/README.md#print-and-cut-on-a-cameo-5-alpha) · [Studio Basic](https://silhouetteamerica.freshdesk.com/support/solutions/articles/35000273382-basic-edition-features) · [Cricut Print Then Cut](https://help.cricut.com/hc/en-us/articles/360009387274-How-to-Print-Then-Cut-in-Design-Space) · [Cricut calibration](https://help.cricut.com/hc/en-us/articles/360009424974-Calibrating-your-machine-for-Print-Then-Cut)

#### 08 · Recover unfinished projects

**Medium** · Independent of hardware. Keep local drafts and recent files separate for each window.

Offer Open recent and Restore a copy after interruption. Show the project name, last saved time and draft time. Retain the existing stale-file warning. Reopen a draft offline with machine actions and agent sharing inactive.

**Acceptance test**

Interrupt two edited windows and recover both copies. Keep the last saved files byte-for-byte unchanged. A discarded draft stays discarded. No connection, pending job or command is replayed.

[Release 0.2.0](https://github.com/heydemoura/cameo-craft/releases/tag/v0.2.0) · [Save checks](https://github.com/heydemoura/cameo-craft/blob/9a23b3719788aa41575fc20f39b20b8d16aa1da2/app/src/files.rs#L339-L381)

**Ready to move on when**

A two-colour design reopens with separate cuts and correct dimensions. A repeat job needs no retyping of saved material settings.

### Later · Handle larger jobs

Expand the preview pattern to more tools. Test specialised workflows with real projects before committing to them.

#### 09 · Preview edits before applying

**Medium** · Reuse Replicate and 03. Start with live Stipple, then reuse the interaction for Combine.

Show a temporary overlay, dot count, spacing, radius, overlap and the resulting output. Keep Cancel and Add dots in view. Explain when text will become paths or mixed assignments need a choice. Keep draft geometry out of print and send.

**Acceptance test**

Try a 30 mm square with a centred 10 mm hole. At 3 mm spacing and 0.5 mm radius, verify 91 centres and flag crossing edges. Escape changes nothing. Apply and one Undo restore the original selection and output.

[Stipple](https://github.com/heydemoura/cameo-craft/blob/9a23b3719788aa41575fc20f39b20b8d16aa1da2/app/src/inspector.rs#L645-L664) · [Design handoff](https://github.com/heydemoura/cameo-craft/blob/10c925b4f712a8ac1c020c8ac3e5ae861ccaff36/docs/offline-studio/Porygon-UX.md)

#### 10 · Fit editable type to a path

**Large** · Needs 04 and an editable path reference. Extend circular text to custom curves for labels and signs.

Pick a path, then adjust side, direction, start point and baseline offset on the canvas. Keep text editable. Warn on overflow and font substitution. Offer a separate conversion to outlines.

**Acceptance test**

Change the words on a curved label, reverse the path, save and reopen. Preserve the text and placement. A deleted guide prompts a choice and cannot silently discard the lettering.

[Brother Fit to Path](https://support.brother.com/g/b/faqend.aspx?c=nz&faqid=faqh00101541_000&lang=en&prod=hf_sdx1000eas) · [Project format](https://github.com/heydemoura/cameo-craft/blob/9a23b3719788aa41575fc20f39b20b8d16aa1da2/app/src/project.rs#L1-L76)

#### 11 · Plan multiple mats

**Large** · Needs 03, 05 and 06. Split a batch by colour or material without moving the original artwork.

Add a mat list with copies, mirror, remaining pieces and per-sheet confirmation. Keep linked items together. Offer inside-first ordering for unambiguous nested loops, with a preview. Start with plain vinyl. Keep registered sheets at their printed positions.

**Acceptance test**

Overflow two colours onto at least three mats. Count every intended copy once, preserve holes before outlines and require confirmation for each mat. Cancel mid-batch without replaying jobs or changing the design.

[Cricut Prepare](https://help.cricut.com/hc/en-us/articles/26762475430167-Prepare-screen-Design-Space-Guide) · [Studio Business](https://silhouetteamerica.freshdesk.com/support/solutions/articles/35000273385-business-edition-features) · [Studio cut order](https://silhouetteamerica.freshdesk.com/support/solutions/articles/35000273294-installing-and-using-silhouette-studio)

#### 12 · Align a photo of the mat

**Large** · Needs 02 and physical measurements. Explore a PixScan-style workflow for scraps and preprinted artwork.

Import a photo as a locked reference. Calibrate against known points, show scale and residual error, and let the maker toggle the photo. Keep it out of both PDF and machine output. Do not claim proprietary file support.

**Acceptance test**

Reject a skewed or uncalibrated photo. Compare a reference grid at the centre and corners against a tolerance set before testing. Keep output disabled for this workflow until the physical test passes.

[Original roadmap](https://github.com/heydemoura/cameo-craft/blob/9a23b3719788aa41575fc20f39b20b8d16aa1da2/ROADMAP.md) · [Design handoff](https://github.com/heydemoura/cameo-craft/blob/10c925b4f712a8ac1c020c8ac3e5ae861ccaff36/docs/offline-studio/Porygon-UX.md)

**Ready to move on when**

Advance each experiment only when a maker can demonstrate the need on a real project and its individual check passes.

## Design proposals

### What the desktop app showed

These observations use the Linux release offline at 960 × 640.

- **Before tracing** — Stickers.cameo shows six designs in one printable picture. Cut Preview reports zero paths and directs the maker back to Design.
- **After tracing** — Silhouettes produces one cut shape with six outer paths. The picture and its trace remain separate until grouped.
- **SVG import** — Two differently coloured squares arrive as one shape with two paths. The original fills cannot drive two colour passes.

### Proposed interface

- **Design** — Show “Print only” on pictures and “Cut · 1” on blade paths. Put Trace for cutting next to the selected picture. Keep the familiar Design and Cut Preview modes.
- **Cut Preview** — Replace the detour from “No cut paths” with “Trace Sunny Days”. Use the picture name and offer this for untraced artwork only. If several pictures qualify, ask which to trace. Return to the same zoom, show “6 paths · 1 pass” and offer to review issues.
- **Send** — At 960 × 640 the current Send panel scrolls before the final controls. Keep the destination and action visible while settings scroll. Show “Connect a cutter” separately from whether the design passes its checks.

[Placed traces](https://github.com/heydemoura/cameo-craft/blob/9a23b3719788aa41575fc20f39b20b8d16aa1da2/app/src/main.rs#L808-L832) · [Path counts](https://github.com/heydemoura/cameo-craft/blob/9a23b3719788aa41575fc20f39b20b8d16aa1da2/app/src/cut_colour.rs#L75-L87) · [SVG reader](https://github.com/heydemoura/cameo-craft/blob/9a23b3719788aa41575fc20f39b20b8d16aa1da2/core/src/svg.rs#L1-L33) · [Design handoff](https://github.com/heydemoura/cameo-craft/blob/10c925b4f712a8ac1c020c8ac3e5ae861ccaff36/docs/offline-studio/Porygon-UX.md)

## What similar suites offer

This comparison uses the 0.2.0 baseline. See [new research](COMPETITORS.md) for the development branch.

The comparison covers Silhouette Studio, Cricut Design Space and Brother CanvasWorkspace for desktop. The edition labels distinguish optional upgrades.

| Workflow | Vendor evidence | Cameo Craft decision | Work |
| --- | --- | --- | --- |
| Print and cut | Studio Basic and Cricut provide print bleed. Cricut also guides calibration. [Studio Basic](https://silhouetteamerica.freshdesk.com/support/solutions/articles/35000273382-basic-edition-features) · [Cricut Print Then Cut](https://help.cricut.com/hc/en-us/articles/360009387274-How-to-Print-Then-Cut-in-Design-Space) · [Cricut calibration](https://help.cricut.com/hc/en-us/articles/360009424974-Calibrating-your-machine-for-Print-Then-Cut) | Four-mark registration on the Alpha and cut padding already exist. Add linked traces, consistent warnings and independent bleed. | 01, 02, 07 |
| Layers and grouping | Brother offers hide and lock. Cricut can rename layers and preserve placement with Attach. Studio adds layers in Designer. [Brother layers](https://support.brother.com/g/b/faqend.aspx?c=us&faqid=faqh00100928_000&lang=en&prod=hf_sdx225eus) · [Cricut layers](https://help.cricut.com/hc/en-us/articles/9505742280727-How-to-move-and-rename-layers-in-the-Layers-panel) · [Cricut Attach](https://help.cricut.com/hc/en-us/articles/360009380514-How-to-use-Attach-in-Design-Space) · [Studio Designer](https://silhouetteamerica.freshdesk.com/support/solutions/articles/35000273383-designer-edition-features) | Groups preserve relative layout. Editing a child still requires ungrouping. Add isolation and explicit visibility rules. | 01, 04 |
| File exchange | Cricut separates layered vectors. Brother accepts SVG and DXF. Studio Basic accepts DXF, Designer adds SVG and PDF import, and Business adds SVG export. [Cricut uploads](https://help.cricut.com/hc/en-us/articles/360009556313-How-to-upload-images-into-Design-Space) · [Brother layers](https://support.brother.com/g/b/faqend.aspx?c=us&faqid=faqh00100928_000&lang=en&prod=hf_sdx225eus) · [Studio formats](https://silhouetteamerica.freshdesk.com/support/solutions/articles/35000282776-file-types-and-features) | SVG imports as one outline object. PDF pages are placed as pictures. Preserve SVG structure first. Collect real DXF and vector PDF examples before expanding formats. | 05 |
| Material and order | Studio Basic saves custom settings and supports pauses between colour groups. Studio prioritises enclosed contours. [Studio Basic](https://silhouetteamerica.freshdesk.com/support/solutions/articles/35000273382-basic-edition-features) · [Studio cut order](https://silhouetteamerica.freshdesk.com/support/solutions/articles/35000273294-installing-and-using-silhouette-studio) | Six presets plus Custom, one colour filter and repeats already exist. Show the plan, save named presets and verify ordering. | 03, 06, 11 |
| Text and paths | Brother fits text to a shape. Studio highlights open endpoints. [Brother Fit to Path](https://support.brother.com/g/b/faqend.aspx?c=nz&faqid=faqh00101541_000&lang=en&prod=hf_sdx1000eas) · [Studio endpoints](https://silhouetteamerica.freshdesk.com/support/solutions/articles/35000276933-design-tools-troubleshooting) | Editable arcs and point editing already cover common lettering. Add endpoint cues to review and test freeform type separately. | 02, 10 |
| Batch layout | Cricut Prepare distributes work across mats and offers copies and mirroring. Studio Business adds a separate material layout and tiling. [Cricut Prepare](https://help.cricut.com/hc/en-us/articles/26762475430167-Prepare-screen-Design-Space-Guide) · [Studio Business](https://silhouetteamerica.freshdesk.com/support/solutions/articles/35000273385-business-edition-features) | Replicate and rectangular nesting arrange one page. Plan sheets separately from the editable design. Leave large-format tiling for demonstrated demand. | 11 |

## Planned

### Pen in holder 2 · Experimental diagnostics

Sketch · Tool 2 is saved. Any Sketch object blocks the whole design, even outside the chosen colour. Keep assignments intact.

On a CAMEO 5 Alpha, verify positive pen identification and pen-only output on assigned paths. A missing, unknown or wrong tool must prevent dispatch. Keep mixed blade and pen work blocked pending its own test.

[Send checks](https://github.com/heydemoura/cameo-craft/blob/9a23b3719788aa41575fc20f39b20b8d16aa1da2/app/src/main.rs#L491-L536) · [Original roadmap](https://github.com/heydemoura/cameo-craft/blob/9a23b3719788aa41575fc20f39b20b8d16aa1da2/ROADMAP.md)

## Hardware verification

### 12 × 24 inch mat · Experimental

Both mat sizes are selectable. The Alpha checks the 12 × 12 reply but only logs the larger mat reply.

Capture the larger mat’s reported dimensions on the Alpha. Add tests for both a matching response and a mismatch that stops dispatch. Retain the existing small-mat check.

The [mat report command](core/README.md#collecting-alpha-hardware-evidence) captures the raw unit reply and tool-holder codes from a connected Alpha. Use `compare-reports mat` or `compare-reports pen` on saved controls and test captures. The larger mat still needs a real capture.

[Mat sizes](https://github.com/heydemoura/cameo-craft/blob/9a23b3719788aa41575fc20f39b20b8d16aa1da2/core/src/job.rs#L34-L41)

### CAMEO 2 over USB · Experimental

The [experimental USB prerelease](https://github.com/heydemoura/cameo-craft/releases/tag/v0.2.1-cameo2.1) shipped with offline protocol tests. Physical CAMEO 2 testing was deferred because the maintainer has no CAMEO 2. The app requires manual blade, mat and home-position checks.

Before promoting USB support beyond experimental, collect a supervised test square and measured sample, plus interruption and reconnect results. “Stop sending” interrupts transmission. Buffered motion remains under the cutter’s touchscreen controls.

[USB limits](https://github.com/heydemoura/cameo-craft/blob/9a23b3719788aa41575fc20f39b20b8d16aa1da2/README.md#cameo-2-over-usb)

## How to validate the plan

These are proposed tests and targets. Results are still to be measured.

**First-use test**

Give five first-time makers the six-sticker sheet. Ask them to prepare six outer cuts offline and identify what prints. Compare with 0.2.0. Aim for four of five to succeed unaided in under three minutes, with zero unintended inner cuts. Record time and wrong turns locally with consent.

**Desktop checks**

Test at 960 × 640 and 1360 × 860 in Nord and Breeze on Linux, macOS and Windows. Check long names, keyboard-only use, accessible control names, visible focus after Cancel and readable path states without colour. Keep Stop reachable.

**Output checks**

Compare PDF artwork, preview contours and prepared commands in fixtures for blank margins, padded paths, holes, a filtered-out Sketch and two repeat passes. Require zero unexplained differences. Recheck live status on confirmation. A failed Alpha scan must still prevent cutting.

## Decisions to revisit

Keep specialist work conditional. Ask makers for files that fail today before adding DXF, vector PDF import or large-format tiling. Revisit further machine families after the current hardware checks. A cloud library or marketplace would need a separate case for changing the offline workflow.

## Basis for this proposal

Evidence comes from the 0.2.0 Linux release, the source at 9a23b37, the existing plan and official vendor guides. The desktop observations were made offline. No printer or cutter was used. The guides document features. User demand still needs testing.

[Original roadmap](https://github.com/heydemoura/cameo-craft/blob/9a23b3719788aa41575fc20f39b20b8d16aa1da2/ROADMAP.md) · [Design handoff](https://github.com/heydemoura/cameo-craft/blob/10c925b4f712a8ac1c020c8ac3e5ae861ccaff36/docs/offline-studio/Porygon-UX.md) · [Included features](https://github.com/heydemoura/cameo-craft/blob/9a23b3719788aa41575fc20f39b20b8d16aa1da2/FEATURES.md) · [Project guide](https://github.com/heydemoura/cameo-craft/blob/9a23b3719788aa41575fc20f39b20b8d16aa1da2/README.md)

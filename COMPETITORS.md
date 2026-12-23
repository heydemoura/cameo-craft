# Cameo Craft competitor research

Reviewed 23 December 2026 against the [roadmap](ROADMAP.md) and the
implementation at `9504cbb`. The linked vendor guides describe product
behaviour. The first three ideas are now experimental on this branch. The remaining ideas are proposals.
No cutter or printer was used for this comparison.

## Implemented experiments

The [experimental checklist](EXPERIMENTAL.md) tracks manual verification.
Use [stacked.svg](examples/stacked.svg) offline for the first two checks.
It deliberately contains a repeated outline. The third check uses the scale
PDF from Page Setup. All three changes preserve the project format and
require no new machine commands.

### Merge exact colours · Roadmap 04, 05 and 11

[Cricut Design Space’s Color Sync panel](https://help.cricut.com/hc/en-us/articles/26751604105879-Canvas-screen-Design-Space-Guide#canvas-color-sync-panel)
lets makers drag a layer onto another colour to reduce the number of
materials. In Cameo Craft, [selecting a colour](app/src/doc.rs) can select
a whole group. Recolouring that selection can also change unrelated parts.

[Merge colours](app/src/merge_colours.rs) offers an explicit source and
target for fill or line. It previews the count within the current group,
respects edit locks and explains the effect on printed artwork. Makers who want the original ink
colours can already [pack by assigned material](README.md#plan-a-batch-across-mats).

**Check** a group with fills `#D82030`, `#D82031` and `#D82032`. Merge the
first into the second. Two fill colours should remain in the group. Lines,
geometry and output assignments must stay intact. Repeat with a locked
match and another outside the group. Neither should change. One Undo
restores the original colours.

### Warn about duplicate cuts · Roadmap 02 and 03

[LightBurn’s laser cut planner](https://docs.lightburnsoftware.com/latest/Reference/OptimizationSettings/#remove-overlapping-lines)
can remove overlapping lines within a chosen distance. A blade user may
deliberately want extra passes. [Sheet checks](app/src/review.rs) warns about
[whole paths that match at cutter precision](app/src/duplicate_paths.rs)
within the active colour before [repeating passes](app/src/cut_plan.rs).
The paths and send order stay intact. The comparison skips partial overlaps.

**Check** two coincident squares with different fills, reversed winding
and different starting corners. All colours should flag the duplicate.
Filtering to either fill should clear it. Two passes over one square should
produce two traversals with no warning. Moving one square 1 mm should also
clear the warning.

### Measure print scale on each axis · Roadmap 07

[Cricut calibration](https://help.cricut.com/hc/en-us/articles/360009424974-Calibrating-your-machine-for-Print-Then-Cut)
uses a printed target and asks users to avoid page scaling. Cameo Craft
already generates a scale PDF. [Check print scale](app/src/print_scale.rs)
lets the maker enter the two actual measurements and see each percentage
before loading stock. It applies no automatic correction.

**Check** on the 100 mm target, enter 95 mm horizontally and 100 mm
vertically. Expect 95% and 100% with a print settings warning. Repeat on
50 mm paper targets with 47.5 mm and 50 mm. Compare physical tests at
actual size and at 95% before promoting this experiment.

## Next, keep placement predictable

### Review colours in sequence · Roadmap 03, 06 and 11

[Silhouette Studio](https://silhouetteamerica.freshdesk.com/support/solutions/articles/35000273382-basic-edition-features#How-to-Cut-By-Line/Fill/Layer)
offers settings by line or fill and pauses between groups.
[Sure Cuts A Lot Pro](https://www.craftedge.com/tutorials/cutbycolor/cutbycolor.php)
can prompt for each colour as a separate job, skip a colour or stop the
remaining jobs. It also supports a common alignment shape for vinyl layers.

Cameo Craft already offers [single-colour cuts](app/src/cut_colour.rs)
and [repacked mats](app/src/mat_batch.rs). Add a sequence for artwork that
must stay at its original coordinates. Keep each colour separately confirmed.
Defer alignment shapes until users can distinguish them from optical marks.

**Check** red, blue and uncoloured paths on plain stock. Preview all three
positions, skip blue, then cancel after red. An offline capture should
contain only red at its original coordinates. Reopening must send nothing.
Keep live use experimental until a supervised interruption confirms that
no next job starts.

### Omit individual contours · Roadmap 01 and 09

[Cricut Contour](https://help.cricut.com/hc/en-us/articles/360009508613-How-to-use-Contour-in-Design-Space)
lets a maker hide and restore a cut line in a layer. Cameo Craft’s
[trace modes](app/src/trace.rs) choose interior detail or outside edges
for a whole image. Let a maker omit one interior cut while keeping the
printed picture intact. Begin with unpadded outlines. Retracing can reorder
or merge contours, so require a new review when geometry changes.

**Check** a linked picture with an outline and two holes. Omitting one
hole should leave two blade paths and an identical printed image. Restore
all three with Undo. A retrace must never omit a different hole silently.

## Proposed extensions requiring physical evidence

Keep these proposals in the backlog until implemented. Add each to the
experimental list when the feature becomes available for manual testing.

| Roadmap | Vendor evidence and proposed change | What to verify |
| --- | --- | --- |
| 06 · Test cuts | [Silhouette Studio](https://silhouetteamerica.freshdesk.com/support/solutions/articles/35000206256) lets makers move successive tests. Preview a choice of positions for Cameo Craft’s fixed 10 mm test square on unmarked stock. | Confirm two separate test locations on scrap. Record the measured positions and settings. Reject out-of-bounds placements and retain Read marks on registered sheets. |
| 12 · Photo alignment | [Silhouette PixScan](https://silhouetteamerica.freshdesk.com/support/solutions/articles/35000276938#PixScan-Issues) offers reusable camera profiles. Start with a local record of the camera, mat and five measured errors for each attempt. | Reject a skewed image. Retain the [existing 1 mm physical limit](README.md#align-a-mat-photo-reference) at every point. A good image fit alone must never unlock cutting. |

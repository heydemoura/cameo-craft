<p align="center">
  <img src="app/assets/icon/icon-256.png" width="128" height="128" alt="Fiddler crab raising its scissor-shaped claw">
</p>

<h1 align="center">Cameo Craft</h1>

<p align="center"><strong>Crabs have claws. Crafters&nbsp;have&nbsp;cutters.</strong></p>

<p align="center">
  <a href="https://cameocraft.github.io/"><strong>Project page</strong></a> ·
  <a href="https://github.com/heydemoura/cameo-craft/releases/latest"><strong>Download for Windows, macOS or Linux</strong></a>
</p>

A desktop design-and-cut app for the CAMEO 5 Alpha over Bluetooth LE and
the [CAMEO 2 over USB](#choose-a-machine) and
[Cricut Maker 3 over Bluetooth](#cricut-maker-3-over-bluetooth) (both experimental), built on the
Craft UI kit (craft-libs).

Draw or trace artwork, curve text, nest designs on a sheet and preview
cuts by colour. For stickers, [print and cut with four registration marks](#print-and-cut-on-a-cameo-5-alpha).

The experimental [Creality Falcon A1 workspace](LASER.md) supports vector
cutting, scoring, filled shapes and image engraving. Preview a job, save G-code
for microSD or rehearse a USB transfer in the simulator. Physical USB motion
is disabled by default. The examples use placeholder settings.

[Included features](FEATURES.md) · [Roadmap](ROADMAP.md) · [Experimental checklist](EXPERIMENTAL.md) · [Competitor research](COMPETITORS.md)

- `app/` contains the desktop app for drawing, printing, tracing and cutting.
- `web/` builds the same app [for the browser](web/README.md).
- `core/` — the `cameo5a` crate for USB and Bluetooth links, job building
  (overlap, mat bounds) and a CLI (`info`, `status`, `stop`, `cut`).

Design cuts go through `CutFilter::try_paths`. The Alpha uses `job::build`
or `job::build_registered` and the `protocol::pack` allowlist. The CAMEO 2
uses `usb::build` with a separate, fixed set of single-tool commands.

## Experimental features

Cameo Craft 0.8.0 includes workflows awaiting manual testing. Choose
**Help → Experimental features** from Design or Cut Preview, or enter
`experimental` in the Design command field. Select a category to see the
checks. **Copy checklist** copies the complete Markdown list for recording
results. The same list is available offline with `cameo-craft --experimental`.
The app stores no test results and sends no reports.

Use copies of projects and scrap stock. Sketch assignments block design
dispatch, and a mat photo disables cutter output. The Alpha’s 12 × 24 mat
requires a manual size check. [Compare Alpha reports offline](core/README.md#collecting-alpha-hardware-evidence)
to review the long mat and holder 2 without starting a cut.
Hardware comparisons never change the device checks.

## Start page and tabs

Cameo Craft opens on the **Start** page. Begin a **New design**, **Open** a
project or artwork, or import an SVG or DXF drawing. **Recent** shows the last
projects you opened or saved, each with a picture of its page. Search them by
name or folder. The **×** on a card takes it off the list and leaves the file
alone. A card marked **File not found** was moved, renamed or deleted.

Every design gets its own tab in the title bar, with its own page, undo
history, zoom and workspace. **New** and **Open** add a tab, so they never
replace what you are working on. Opening a project that is already open shows
its tab. A dot marks unsaved changes.

| Action | Mac | Windows and Linux |
| --- | --- | --- |
| New design | ⌘N | Ctrl+N |
| Next or previous tab | ⌃Tab, ⌃⇧Tab | Ctrl+Tab, Ctrl+Shift+Tab |
| Close the tab | ⌘W | Ctrl+W |

You can also drag a tab to reorder it or middle-click it to close it. The home
button returns to **Start** without closing anything. Tabs share the
clipboard, the connected cutters and the material presets. You can’t change
tabs while the cutter or the laser is running.

## Updates

When Cameo Craft opens, it asks GitHub for the latest release. If there is a
newer one, a notice offers **Update now** or **Skip for now**. Tick **Don’t
show this notice when Cameo Craft opens** to keep the notice away from then on.
The app checks again every six hours while it is open. A later find only lights
**Update available** in the title bar, which stays there with the notice off.
**Help → Check for updates** asks right away. Clear the checkbox there, when an
update is available, to bring the notice back.

Updates must be signed. Cameo Craft only offers a release whose list of
checksums carries its maker’s signature. If a new version can’t be confirmed as
the original, nothing is downloaded and your copy stays as it is. **Help →
Check for updates** then says so, and the automatic check stays quiet.

**Update now** downloads the package for your computer, checks it against its
SHA-256 checksum in the signed list, and makes sure the new version starts
before replacing the old one. Choose **Restart now**, or keep working and
restart later. Restarting asks about unsaved designs first and opens your saved
projects again. On Linux and Windows only the program file changes, so the
guides and examples beside it stay as they are.

A copy can’t replace itself when it was built from source, sits in a folder you
can’t write to, or runs from the Mac’s Downloads folder without having been
moved to Applications. The notice then says why and opens the download page.
A notarized Mac app only accepts an update signed by the same developer.

The check sends GitHub the app’s name and version, and nothing about you or
your designs. Without a connection the app works as before.

## Design and print

The strip under the title bar starts with the three workspaces: **Design**,
**Cut Preview** and **Laser**. Next to them are the tools for the one you are
in. Zoom, grid and snap sit at the foot of the canvas.

Design opens on a blank A4 page. In **Page Setup**, choose a paper size,
orientation and units or enter a custom width and height. Resizing the paper
preserves the size and position of your artwork. Anything outside the page
will be cropped at print time.

Choose **Draw → Freehand** (B) and drag on the page. **Properties** offers
**Smoothing** for the next stroke (0% keeps the sampled points) and **Close
each path** for making filled shapes. Hold Shift on release to close just
one stroke. **Snap to 1 mm** snaps samples before smoothing. Each drag adds
one editable path with its own undo step. Esc cancels a stroke and V returns
to Select.

Use **Save** (⌘S on Mac, Ctrl+S elsewhere) to keep an editable `.cameo`
project. It includes pictures, text, traces, groups, colours, paper size and
registration marks. Use **Open** or drop the project onto the window to
continue editing. **File → Save As** creates a separate copy. If you have
unsaved changes, you can save, discard or cancel before closing a tab. Closing
the window asks about each unsaved design in turn.

Use **File → New window** (⌘⇧N on Mac, Ctrl+Shift+N on Windows and Linux)
to work on another design alongside this one. Each window starts on
the Start page and has its own tabs, clipboard and machine connections. Close
either window first. If another window has saved the same project since you
opened it, use **Save As** to keep your edits in a separate file.

The scissors **Cut** button moves selected objects to the window’s clipboard.
Use **Copy** to leave them in place. **Paste** works across designs in the
same window and puts copies at their original coordinates. Use **Select All**
or **Deselect all** to change the whole selection. The palette button opens **Select by colour**
in **Properties → Style**. Choose **Fill** or **Line**, then click a document
swatch. Shift-click another swatch to add matching objects.

Choose **Image** in the Design toolbar, or choose **File → Add image
or PDF**. You can also open artwork with **⌘O** (Ctrl+O elsewhere) or drop an
image, PDF, SVG or DXF onto the page. Images and PDF pages
are placed for printing. Set vector fills and lines in
**Properties → Style**: click the colour well to open the colour picker
(drag in the colour area or hue strip, set H S B, or type a hex code), or
click a swatch. Colours you make join the swatches. Choose **Print** (⌘P on Mac, Ctrl+P elsewhere)
or **Save print sheet as PDF**. On macOS, choose the printer in the system
print dialog. On other desktops, print from the PDF viewer. Use matching
paper and actual size to preserve dimensions.

For a full-page sticker sheet, place it first and then enable registration marks.
White and transparent image margins can extend into the hatched areas. If the
artwork itself overlaps a reserved area, the app tells you which object to move.

## Merge colours and check repeated cuts

In **Properties → Style**, choose Fill or Line, then expand **Merge colours**.
Pick the exact colour to replace and its destination. Check the number of
objects before applying. The change affects printed artwork and colour filters
across the current group, or the whole design when outside a group. Hidden
objects and locked groups stay unchanged. Open a group to edit the unlocked
siblings of a locked object. One Undo restores the colours.

**Sheet checks** flags repeated whole paths in the active colour before
extra passes. It compares vertices at cutter precision in design coordinates,
including reversed paths and closed loops starting at different corners.
It does not check partial overlaps or differently sampled curves. **Locate
object** takes you to the repeated object. Intentional repeats remain in the job.

For an offline example, choose **Import editable** on [stacked.svg](examples/stacked.svg).
Expect five paths and one duplicate warning. In Cut Preview, choose the blue
fill. Expect two paths and no warning. Return to Design, replace red with
yellow and check that exactly two objects change. Undo once.

## Import and export SVG paths

Choose **File → Import SVG or DXF**, or open or drop an SVG (`.svg` or
`.svgz`), to review its physical size, groups and solid colours.
**Import editable** keeps separate vector objects, nested groups, solid fills
and solid strokes. Choose **Outlines only** to bring all paths in as one
object. The import dialog lists unsupported content and conversions before
adding anything. Convert SVG text to paths in the source editor if you need
its outlines.

**File → Export SVG paths** writes vector artwork at the page’s physical size.
Text and traces become paths. Pictures, registration marks, cut settings,
and project-only editing controls stay in the Cameo Craft project. Shapes
with neither fill nor stroke export with a black line so their paths remain
visible. Save a `.cameo` file to keep the editable project and artwork together.

## Import DXF drawings

Choose **File → Import SVG or DXF**, or open or drop a `.dxf` file. ASCII and
binary DXF files work. The drawing keeps its physical size, layer colours and
visible layers. If the file doesn’t name its units, choose millimetres or inches.

**Import editable** turns layers and blocks into groups. Lines and arcs that
meet end to end on the same layer, in the same colour, become one path. A solid
hatch fills the outline it covers, so the outline is cut once. Lines, circles,
arcs, ellipses, polylines, splines and solids are supported.

Text, dimensions, leaders, hatch patterns, 3D solids, images, paper layouts and
hidden layers are omitted. The import dialog lists what a file loses. Convert
text to paths in the CAD program if you need its outlines. DWG files need to be
saved as DXF first.

## Connect an AI agent with MCP

Open **Design → AI agents** (also under **View** or type `mcp` in the
command field). Turn on **Allow agents on this design**. Choose **Copy MCP
configuration**, merge the `cameo-craft` entry into your client's MCP settings
and reconnect. Clients with a command field can use the installed executable
and a single argument, `--mcp`. For example, on macOS with the app in Applications

```json
{
  "mcpServers": {
    "cameo-craft": {
      "command": "/Applications/Cameo Craft.app/Contents/MacOS/cameo-craft",
      "args": ["--mcp"]
    }
  }
}
```

Keep the shared window open. Only one window can share a design at a time.
To switch, turn off access in that window and enable it in the other one.
The stdio process connects under the same user account. Only enable access for a design you want
to share. Local processes running as you can use the connection while it is
enabled. The agent can see object names, geometry and colours. The panel
shows the client name it reports and recent activity. **Pause access** blocks
tool calls. Access belongs to one tab: switching it off or closing the tab
ends the session, and other tabs stay private. Access starts off on each launch. If the client
can't connect, check that only one client is using the window.

| Tool | What to ask the agent |
| --- | --- |
| `get_document` | Read the page size, revision and up to 100 objects, then use `next_offset` for more. |
| `draw_shapes` | Add up to 128 rectangles, ellipses, stars, polygons, lines or paths in one edit. |
| `trace_image` | Trace a placed picture by `picture_id` or send a PNG or JPEG up to 4 MiB in `image_base64`. Choose `lines` for internal detail or `silhouette` for outer contours. |

Measurements are millimetres from the top left. Each successful drawing or
trace is one Undo step. Select a trace in **Properties** to refine it. A trace
of a placed picture keeps its position and leaves the print layer intact.
The tools cannot open file paths, fetch URLs, save projects or operate the
cutter. They are unavailable during Cut Preview. Review output assignments
and overlapping paths yourself before starting any cut.

For a live test, share a blank A4 page and run the
[Python SDK example](examples/mcp_check.py) with the desktop executable path.
It draws a badge, traces a heart and checks both edits.

```sh
uv run examples/mcp_check.py /path/to/cameo-craft
```

## Recent projects and draft recovery

The [Start page](#start-page-and-tabs) lists the projects you opened or saved.
While you edit, each design keeps its own local draft. After an interruption,
the Start page says so: choose **Review drafts**, then **Recover** to open an
unsaved copy in a tab. The original project stays in
place. The recovery dialog shows when the draft was written and when its
original was last saved. Use **File → Recover drafts** to return later or to
recover another draft beside the first.

**Discard** removes the selected draft from recovery. Saving a project or
choosing **Don’t Save** when closing clears that design’s draft. Restored
copies open offline with agent sharing off.

## Edit inside a group

Select a group in **Objects** and choose **Edit group**. Use its disclosure
arrow to browse its contents, or open a nested group to work one level deeper.
Selection and stacking shortcuts apply to the children of the open group.
Choose **Parent group** or press Escape to return to the previous level.

Use a row’s **More** menu or right-click it to rename, lock editing or hide it
on the canvas. Locks also protect objects through their parent groups. To work
on unlocked siblings of a locked object, open its group from the row menu.
Hidden objects stay in print and cut output and are listed in **Cut Preview**.

Design shows the group you are editing. Cut Preview and the print sheet
still include the full design.

## Edit points

Choose **Draw → Edit points** (**N**) and select one vector shape. If it
belongs to a group, open that group first.
Drag a square to move it, or click an edge to add a point. For precise placement,
select a point and enter **X** and **Y** in millimetres under **Properties**.
The arrow keys move it 1 mm, or 10 mm with Shift. **Delete** removes the
selected point, keeping at least two points on a line or three on a closed
outline. Press **V** or click **Done** to return to Select.

Freehand strokes and imported outlines are editable, including holes. Editing
a drawn shape turns it into a path. Text, pictures and live traces keep their
original controls. Undo restores the previous shape.

## Curve text

Select a single line of text. Under **Properties → Transform**, scroll to
**Curve** below letter spacing. Use **Curve up** or **Curve down** for a
120° arc, drag the slider or type an angle from −360° to 360°. **Straight**
resets the curve. Increase letter spacing if characters touch.

Curves keep the text, font and spacing editable. Printing and cutting use
the same outlines. Curved text needs at least project format v2. Cameo Craft 0.8.0 opens v1–v7
and uses the earliest format that can preserve each design. Layer metadata
needs v3, print bleed v4, text on a guide v5, mat photos v6 and laser operations v7.
Save a separate copy before adding laser operations if you use earlier versions.

### Fit text to a custom path

Select a single-line text object, open **Properties → Transform**, and
choose **Fit to path**. Click a line or vector outline on the canvas. Edit
the words in the same Text field after fitting them. The guide stays a
separate object with its own print and cut settings.

Choose the side and direction in Properties. Drag the round handle along
the guide to set the start, or Shift-click it to reverse the direction.
Drag the square handle to change the baseline offset or cross to the
other side. The inspector shows both distances and warns if a label
extends past the guide or uses a substitute font. **Convert to outlines**
keeps the lettering as an ordinary vector shape.

A saved project keeps its words, placement and guide. If the guide goes
away, choose another guide or keep the saved curve. The lettering remains
editable either way.

## Check the cut

When **Sheet checks** lists a print or cut issue, choose **Locate object** to
find it in Design. The same checks appear in **Page Setup** and **Cut Preview**
with machine readiness shown separately. Advice about open lines leaves the
design editable and does not block an intentional line cut.

Choose **Trace Canvas** to add a cut line around everything on the canvas:
pictures, text and shapes. Hidden objects and existing traces are left out. With a
single picture on the canvas, the picture and its cut line move together.
Otherwise the cut line is a separate object. After you move or add artwork,
choose **Trace Canvas** again to update it and keep its settings.
Text and shapes still cut too, unless you set their **Output** to **Skip**.

To trace one picture among several, select it and choose **Properties →
Transform → Trace for cutting**. **Cut Preview** offers the same command when
the sheet has eligible print-only pictures and no blade paths. One Undo
removes a new cut line. The first trace offers two choices.

- **Image lines** includes interior details, such as the centre of a flower.
- **Silhouettes** follows the outside of each separate object and leaves holes
  and interior details uncut. Use artwork with a transparent or plain background.
  Touching objects can share an outline.

Open the **Trace** tab to adjust the mode, **Cut offset**, threshold, specks and
smoothness at any time. The latest trace is ready to edit even with nothing
selected. With several traces, choose one under **Cut line** or select it on the
canvas. The same settings appear in **Properties → Transform** for a selected
trace. Use **Detach cut line** there to edit a picture and its cut line
independently. In Silhouettes, lower **Minimum contrast** to
include fainter colours or increase it to exclude background noise.

Use **Cut offset** in either trace mode to leave a margin around the artwork.
Drag the slider or type a distance from 0 to 10 mm. The red guide follows the
cut and the printed artwork keeps its size. Set it to 0 for the original outline.
Nearby outlines in the same trace can join when their margins overlap. In
**Image lines**, the offset also shrinks holes. You can adjust the offset again
in **Cut Preview**. For multiple traces, select the one you want in Design first.

Use **Print bleed** beside **Cut offset** to extend a picture’s edge
colours into the surrounding transparent or white areas. Enclosed details
keep their original colours. The amber guide shows the extra
ink. The PDF prints it in the artwork’s own colours. Bleed leaves the blade
path in place. Cut offset changes the blade path independently. The sheet
checks flag any added ink that crosses a reserved registration area.

In **Page Setup → Print**, choose **Save scale check PDF** for a sheet with
horizontal and vertical measurement lines. Print it at actual size (100%)
and measure both lines between the tick centres before printing the design.
Expand **Check print scale** and enter the horizontal and vertical lengths
in millimetres. Match the target printed on the PDF (50 or 100 mm).
The readout compares the two axes independently. A 95 mm measurement on
the 100 mm target shows 95%. Readings clear on a change of paper size
or project and never adjust artwork, print settings or cutter coordinates.

Use **Cut Preview** to see the mat and red cut paths. **Passes** lists the
blade passes in send order and shows each path count and the total number of
traversals. Select a pass to emphasize its paths. Select an excluded colour,
Sketch, Skip, or Print only row to see its dashed outline. The destination
and Send controls are pinned at the bottom of the panel. Changes to the job
close an open confirmation, so review the updated passes before sending. Turn off
**Show artwork** to inspect just the paths. Pictures and objects set to Skip
stay out of the cut. **Design** returns to your page.

Cut guides are excluded from prints unless you enable **Print the cut lines
too**.

## Cut by colour

In **Cut Preview → Cut by colour**, choose **Fill** or **Line** and click a
swatch. The crossed-out swatch picks shapes with no colour on that channel.
Only matching cut paths appear in red. Check the count, then use **Send to
machine** for that colour. Repeat for another material or select **All** to
restore every cut path.

This filters the current design only. It leaves your selection, output
settings, print sheet and saved file unchanged. If you remove the chosen
colour in Design, pick a new swatch or **All** before sending. New and
opened projects start on **All**.

## Plan a batch across mats

In **Cut Preview → Batch mats**, choose one material or split by fill or
line colour. Set the number of copies and choose **Plan mats**. With saved
material presets, **Pack by assigned material** combines colours assigned
to the same preset. Linked objects and groups move as a piece. Colours in
one linked piece must use the same preset when packing by material.

Select a mat to see its placement, choose its mirror and material settings,
or step through its cut order. **Cut inside loops first** puts strictly
nested closed paths before their enclosing paths. The plan uses temporary
positions. Printing and the design continue to use the original positions.

Review and confirm each mat separately after loading its material. After a
finished mat the next pending one is selected. **Cancel batch** keeps
unsent mats in the list and stops the current transfer or cut using the
cutter's normal stop control. Registered sheets use their printed positions
and the regular **Send to machine** workflow.

## Save a material preset

In **Cut Preview → Material**, choose the cutter and adjust depth, force,
speed, passes and the applicable options under **More**. Use **Save as preset**
to name those settings. Saved presets appear for the matching cutter and
blade when you restart. Use **Save a copy** to keep a variation and **Revert**
to restore the selected preset after an edit. Applying a preset changes the
working settings. Sending still needs its own confirmation.

Use **Test cut** on unmarked stock to try the current settings. Check the
result before saving. For a registered Alpha sheet, **Read marks** replaces
the test cut. For a CAMEO 2, set the shown blade depth by hand.

For heat-transfer material, check the orientation and use **Mirror cut left
to right** if needed. The red paths show the planned cut, reflected across
the centre of the active paths. The editable artwork and print sheet keep
their positions. Registered cuts use their printed positions.

## Weed vinyl

Select the objects to cut and open **Properties → Modify → Weeding**.
Set the margin around the selection, including any trace padding. Choose
**Box only**, **Rows**, **Columns** or **Both**, then **Add weeding box**.
Rows and columns add straight cuts halfway across clear gaps of at least
1 mm between object bounds. Each object stays intact, even if it has holes.

Leave at least 0.5 mm between the box and other objects. Keep the box on
the page, on the mat and clear of registration marks. The box and dividers
form one editable object. They stay off the print unless you print cut
lines. Review them in **Cut Preview**. If you move the artwork, move the
box with it or make a new one. Undo removes the entire box in one step.

## Preview shape edits

Select a closed shape and open **Properties → Modify → Stipple**. Choose
**Preview dots** to adjust the centre spacing and dot radius. Dashed dots
cross an outside edge or the edge of a hole. **Add dots** adds Cut paths
and keeps the source shape. **Cancel** or Escape closes the preview.

Select closed vector shapes and use **Properties → Modify → Combine** to
preview a Boolean edit. If the inputs have different machine outputs, choose
the output for the result before applying.

- **Make compound path** keeps all outlines as one shape. Nested outlines
  make transparent holes. **Detach lines** separates the outlines again.
- **Exclude** works on two shapes. It removes the shared area and redraws
  the edges around the remaining pieces.

Compound path and Exclude take the front shape’s fill, line and position in
the stack. These actions convert text to outlines and require closed vector
paths. Printing and cutting use the design as it was before the preview
until you apply the edit. Undo once to restore the original selection and
its output assignments.

## Choose a machine

In **Cut Preview → Machines**, choose **Find machines**. Select a cutter
by its USB bus and address or Bluetooth ID, then choose **Connect**. Use
**Refresh** after plugging in another cutter. You can keep several cutters
connected and switch between them. Each has its own status, mat, material
and cut settings for this window. The destination also appears in the
status bar and confirmation. A cutter can connect to one window at a time.
Disconnect it there before connecting in another window. Each window runs
one job at a time and locks its destination during cutting and registration.

If Bluetooth drops while idle, the app tries the same peripheral again.
A lost USB connection needs an explicit reconnect. Never assume an address
is permanent after unplugging. Check the selected device and its serial
number when available. Interrupted jobs are never replayed automatically.

### Cricut Maker 3 over Bluetooth

This is **experimental** and no Maker 3 has confirmed it. It follows what
others observed on an original Maker. See the [protocol notes](core/CRICUT.md).

1. Quit Design Space. Pair the machine in your computer's Bluetooth settings.
2. Choose **Find machines**, select it and **Connect**. This reads its status
   and moves nothing.
3. Drawing and cutting also need the machine key, which Cameo Craft does not
   include. **Add machine key** keeps it on this computer, outside projects.
4. Choose the pen in clamp A or the fine-point blade in clamp B. Start with a
   pen and **Test cut**, and measure the square.
5. After sending, press **Go** on the machine. Nothing moves before that.

**Stop** tells the machine to drop the job. That is unconfirmed on a Maker 3,
so keep a hand near its power button. The cut area is 11.5 in wide. Pressures
start from Explore Air 2 values. Speed is fixed. Registration marks, other
tools and cutting without a mat aren't supported.

### CAMEO 2 over USB

This port is **experimental**. It follows
[implementations with real CAMEO 2 cuts](core/README.md#protocol-evidence)
and has passed offline protocol tests. A physical cut in Cameo Craft
still needs verification. Use a USB data cable and close other cutter apps.

- **Linux** needs read/write access to the USB device. On systems using
  systemd-logind, an administrator can add this rule to
  `/etc/udev/rules.d/70-cameo2.rules`, reload udev rules and reconnect the cable.
  `SUBSYSTEM=="usb", ATTR{idVendor}=="0b4d", ATTR{idProduct}=="112b", TAG+="uaccess"`
- **Windows** needs [WinUSB](https://docs.rs/nusb/0.2.9/nusb/#platform-support)
  for this device. The usual USB printer driver cannot provide this access.
  Changing the binding can affect other software.
- **macOS** needs exclusive access to the printer interface.

Use a manual blade, speed 1–10 and force 1–33. Set the displayed blade
depth on the tool. The app cannot adjust it or check which tool is fitted.
Use plain cuts with registration marks off. Start with **Test cut** on scrap.
When the USB transfer finishes, inspect the sample on the cutter. The transfer
status reports data delivery and the cutter's reported readiness.

**Ready does not verify the mat or home position.** Before every cut, check
that the mat is loaded, the carriage is parked left and the blade is set.
**Stop sending** interrupts USB transmission between writes. The cutter
can keep moving through buffered commands. **Cancel on the touchscreen**
to stop the blade. After interruption, power cycle the cutter, reload the
mat and verify the home position before reconnecting.

## Print and cut on a CAMEO 5 Alpha

1. In **Design → Page Setup**, choose the paper size and orientation and
   enable **Print registration marks**. Keep all four corners clear.
2. Print at actual size. Put the sheet at the top left of the mat in the
   orientation shown in Cut Preview. Keep the mark settings and paper size
   the same as when you printed.
3. In **Cut Preview**, connect the machine and load the mat. **Read marks**
   replaces the test square on marked sheets. Confirm **Read now** to check
   the four corners without cutting. The mat and carriage will move.
4. **Send to machine → Cut now** reads the marks afresh before cutting.
   If registration fails, check that all four marks are visible, check
   the page settings, reload the mat and try **Read marks** again.
   No cut paths are sent when the scan fails.

The four-point scan uses the printed mark spacing. The machine sets the
upper-left mark as the origin for all passes. Unmarked jobs still use the
mat origin. The [open-source driver’s four-point search](https://github.com/fablabnbg/inkscape-silhouette/blob/075ee760b5857189128c1e5ab25670167a6509ed/silhouette/Graphtec.py#L1547-L1591)
documents the registration sequence.

## Make a rhinestone template

Select one shape, text object or trace. In **Properties → Modify →
Rhinestones**, set the hole **Diameter** and minimum edge-to-edge **Gap**
in millimetres. **Create template** spaces circles along the visible
outlines, including interior paths. It skips positions that would crowd
corners or nearby holes. Allow room for at least two holes and up to
2,000 positions per template.

The original stays on the page with its output set to **Skip**. The new
object shows the hole count in **Objects**. The holes cut without adding
ink to your print. Check them in **Cut Preview** with **Show artwork**
off. To try another size or spacing, **Undo** once and create the template
again. Resizing the finished template also scales its holes.

## Align a mat photo reference

In **Design → Page Setup → Mat photo reference**, open an ordinary photo
of a measured rectangle on your mat. **Save calibration grid** creates an
A4 grid with corner and centre crosses. Print at actual size, measure the
rectangle and note where the first cross sits relative to the mat's origin.
Set those measurements and pick the four corners clockwise from top left,
then the centre. Use **Enter photo coordinates** for keyboard entry in pixels.
A steep camera angle or lens distortion may require retaking
the photo straight above the mat.

Cameo Craft fits the corners and checks the centre independently. It rejects
an error above 0.75 mm at any of the marks. A successful alignment shows
the scale and measured errors. **Show locked photo** toggles the reference.
The project saves the photo and calibration, and PDF output uses only the
regular artwork and print settings.

Cutter output for mat-photo projects remains disabled pending a physical
accuracy check. For that check, use the calibration grid and record the
distance from each corner and centre cross to its measured machine mark.
The acceptance threshold is **1.0 mm maximum** across the five points.
Record the cutter, mat, measured width and height, the five distances and
the photo.

## Nest designs on the page

Select at least two objects and go to **Properties → Align → Nesting**.
Set **Gap** between objects and **Margin** around the sheet or registration
area, both in millimetres. Turn on **Allow 90° turns** if orientation
doesn't matter. Choose **Nest on page** to pack the selection from the
top left. Group any pictures with their traces first so they stay aligned.

Nesting keeps object sizes, treats groups as single pieces and leaves
unselected objects in place. It reserves space for cut offset and
registration marks. If you select cut paths, the layout also fits inside
the selected mat. It packs rectangular bounds largest first, so it may
leave gaps between irregular outlines. If it can't fit the whole selection,
nothing moves. **Undo** restores the previous layout in one step.

## Build

    cargo build --release -p cameo-craft     # the app (Rust 1.95+)
    cd core && cargo build --release         # the CLI

On Linux the Bluetooth layer needs `libdbus-1-dev`. `nas-build.sh` and
`shot.sh` are dev helpers for building and screenshotting in a container.

Every colour choice uses the one picker in `app/src/color.rs`
(`color::color_well`, Craft's colour picker in a popover). New colour
settings must use it too, so they all look and behave the same.

Run `cameo-craft [files…]` to open artwork. Add `--connect` to search
on startup. A single discovered cutter connects automatically. If there
are several, choose one in Cut Preview.

## Desktop releases

The [latest stable release](https://github.com/heydemoura/cameo-craft/releases/latest)
includes four desktop packages, their checksums in `SHA256SUMS.txt` and the
signature of that list in `SHA256SUMS.txt.sig`.

| Download | Contents |
| --- | --- |
| `Cameo-Craft-linux-x86_64.tar.gz` | Linux x64 executable built on Ubuntu 24.04 |
| `Cameo-Craft-windows-x86_64.zip` | Windows x64 executable |
| `Cameo-Craft-macos-arm64.zip` | macOS app for Apple Silicon |
| `Cameo-Craft-macos-x86_64.zip` | macOS app for Intel |

Each archive includes the licences, this README, the [feature guide](FEATURES.md),
the [roadmap](ROADMAP.md), the [experimental checklist](EXPERIMENTAL.md),
[research notes](COMPETITORS.md) and a [sample SVG](examples/stacked.svg).
The Windows executable is unsigned. The
desktop packages omit the separate `core` CLI.

### Preparing a release

Set the desktop version in `app/Cargo.toml`, `Cargo.lock` and
`app/macos/Info.plist` before tagging. Choose **Actions → Desktop releases
→ Run workflow** and select the tag. The workflow runs each package on
its target platform and keeps the build artifacts for seven days.

For a signed release, sign the two Mac apps with Developer ID, notarize
them with Apple and staple the tickets. Verify both apps after extracting
the final archives. Generate `SHA256SUMS.txt` from the four final packages:

    sha256sum Cameo-Craft-linux-x86_64.tar.gz Cameo-Craft-windows-x86_64.zip \
      Cameo-Craft-macos-{arm64,x86_64}.zip > SHA256SUMS.txt

Then sign the list for the release’s tag. This writes `SHA256SUMS.txt.sig`.
`scripts/sign-cameo-craft.mjs` in heydemoura/playbot (private) does it, and its
header says how to pass it the key. The key never goes to GitHub.

    node scripts/sign-cameo-craft.mjs vX.Y.Z path/to/SHA256SUMS.txt

Attach all six files to the draft before publishing. **Sign again whenever the
list changes**, such as when notarized packages replace the first ones, and
replace `SHA256SUMS.txt` and `SHA256SUMS.txt.sig` together. Installed copies
and PlayBot ignore a release until its list and signature match.

The signature is Ed25519, in base64. It covers `Cameo Craft vX.Y.Z`, a newline
and then the whole list, unchanged. `app/src/update/signature.rs` has the
public key.

The workflow never changes a release. Publishing one without `SHA256SUMS.txt`
starts a build with ad hoc signatures for macOS, and leaves the packages and
their unsigned list as artifacts of the run. Download them, sign the list and
attach all six files.

Installed copies look for the four package names above in the latest release,
so keep the names and the `Cameo Craft` folder inside them. A copy hears about
a release once the signed list names its own package. Notarized Mac copies
refuse an ad hoc package, so publish with the signed ones or replace them soon
after.

## Window controls

On macOS, use the menu bar at the top of the screen. **About Cameo Craft**
is in the **Cameo Craft** menu. If the system menu is unavailable, the menus
appear in the window title bar, as on Windows and Linux.
Drag the space around the title to move the window. Double-click it for
your desktop’s title-bar action. Drag an edge or corner to resize.

To use the system title bar, launch with `CAMEO_TITLEBAR=system`.
Tiling window managers use the system frame by default. Set
`CAMEO_TITLEBAR=app` to request the integrated bar there.

## Author and license

Cameo Craft is written by Heyde Moura. Copyright © 2026 Heyde Moura.

It is free software: you can redistribute it and/or modify it under the terms
of the GNU General Public License as published by the Free Software
Foundation, either version 3 of the License, or (at your option) any later
version. It is distributed WITHOUT ANY WARRANTY; see [LICENSE](LICENSE) for
the full text. **About Cameo Craft** (under **Help** on Windows and Linux) shows the version, author and
licences; `cameo-craft --version` prints them too.

The Craft UI kit it builds on is under the MIT License
(`app/licenses/craft-MIT.txt`). The interface is set in IBM Plex Sans under the
SIL Open Font License (`app/licenses/IBM-Plex-OFL.txt`), and its colours follow
SolidCraft’s theme, under the MIT License (`app/licenses/SolidCraft-MIT.txt`).
Cameo Craft is a separate project and isn’t affiliated with SolidCraft.

//! A design and cut studio for Silhouette CAMEO cutters. Craft owns the window,
//! dock and canvas. Machine access goes through the cameo5a core.

mod canvas;
mod chrome;
mod clipboard;
mod color;
mod cut_colour;
mod cut_plan;
mod mat_batch;
mod mat_batch_ui;
mod mat_photo;
mod mat_photo_ui;
mod doc;
mod dxf;
mod files;
mod recovery;
mod edit_preview;
mod experimental;
mod duplicate_paths;
mod merge_colours;
mod inspector;
mod layers;
mod look;
mod laser;
mod laser_setup;
mod machine;
mod machines;
mod materials;
mod menus;
#[cfg_attr(target_arch = "wasm32", path = "web/mcp.rs")]
mod mcp;
mod about;
mod arrange;
mod bleed;
mod ops;
mod picture;
mod regmarks;
mod print_sheet;
mod print_scale;
mod paper;
#[cfg_attr(target_arch = "wasm32", path = "web/printing.rs")]
mod printing;
mod project;
mod replicate;
mod review;
mod rhinestones;
mod text;
mod text_path;
mod text_path_ui;
mod trace;
mod trace_canvas;
mod start;
mod svg_io;
#[cfg_attr(target_arch = "wasm32", path = "web/sys.rs")]
mod sys;
mod tabs;
#[cfg_attr(target_arch = "wasm32", path = "web/update.rs")]
mod update;
mod weed;
#[cfg_attr(target_arch = "wasm32", path = "web/windows.rs")]
mod windows;

use cameo5a::job::{Mat as JobMat, Settings, supports_registration};
use cameo5a::protocol::Status;
use canvas::{Mat, Tool, View};
use craft::behavior::IconId;
use craft::behavior::dock::{Column, DockEdge, Group, Layout, Node, Permissions, SplitSize, Workspace};
use craft::behavior::flow::Axis;
use craft::behavior::placement::Defaults;
use crate::sys::dialogs::{Answer, Dialogs, FileDialog, Wake};
use craft::egui::{self, Ui};
use craft::theme::Variant;
use craft::theme::variant::Tone;
use craft::ui::buttons::Button;
use craft::ui::choice::{Checkbox, Switch};
use craft::ui::dialog::{DialogResult, PromptChoice, StandardPrompt};
use craft::ui::contract::CommandSet as _;
use craft::ui::contract::Entry;
use craft::ui::contract::{Bind, BodyCx, Pad, Politeness, Props as _, Scroll, Show as _, ShowContainer as _, Sizing, Tracked};
use craft::ui::display::{Progress, Text};
use craft::ui::docking::{ColumnCards, DockConfig, DockGrid, DockHeights, DockPanels, DockSizes, GroupAt, PanelSpec, PanelSpecs};
use craft::ui::form::{Field, SliderField, SliderFieldLayout};
use craft::ui::layout_components::{Row, Stack};
use craft::ui::notices::Notice;
use craft::ui::patterns::dock::DockArea;
use craft::ui::pickers::{ComboBox, Select};
use craft::ui::rails::{LastUsed, RailTool, ToolRail, ToolSlot};
use craft::ui::runtime::commands::{CommandStates, EditCommands};
use craft::ui::runtime::env::{RootEnv, WindowKey};
use craft::ui::runtime::frame::{FrameInput, FrameOutput};
use craft::ui::sections::{DialogRole, Section};
use craft::ui::shell::app::{AppSpec, ShellApp};
use craft::ui::shell::embed::CloseDecision;
use craft::ui::shell::{AppShell, PageKind, Slot, SlotSize, WindowDialogs};
use craft::ui::text::TextField;
use craft::window::{Prefix, policy};
use doc::{CutFilter, Doc, Kind, Shape};
use machine::{Cmd, Event, Link};
use std::path::PathBuf;
use trace::TraceMode;
use std::sync::Arc;
#[cfg(not(target_arch = "wasm32"))]
use craft::platform::open::FileIntake;
use craft::platform::open::Intake;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, craft::ui::contract::PlainData)]
enum Panel {
    Tools,
    Canvas,
    Objects,
    Design,
    Trace,
    Replicate,
    PageSetup,
    Agents,
    Send,
}

#[derive(Clone, Copy, Debug, PartialEq, craft::ui::contract::PlainData)]
struct Specs {
    row: f32,
    preview: bool,
    laser: bool,
    edit_controls: bool,
}

impl PanelSpecs<Panel> for Specs {
    fn spec(&self, p: &Panel) -> PanelSpec {
        let (name, glyph) = match p {
            Panel::Tools => ("Tools", "move"),
            Panel::Canvas if self.laser => ("Laser bed", "grid"),
            Panel::Canvas if self.preview => ("Cutting mat", "grid"),
            Panel::Canvas => ("Design page", "file"),
            Panel::Objects => ("Objects", "layers"),
            Panel::Design => ("Properties", "settings"),
            Panel::Trace => ("Trace", "scan_line"),
            Panel::Replicate => ("Replicate", "copy"),
            Panel::PageSetup => ("Page Setup", "ruler"),
            Panel::Agents => ("AI agents", "settings"),
            Panel::Send if self.laser => ("Laser operations", "layers"),
            Panel::Send => ("Send", "scissors"),
        };
        let spec = PanelSpec::new(name).icon(icon(glyph).into());
        match p {
            Panel::Canvas => spec.canvas(),
            Panel::Send => spec.footer(),
            Panel::Design if self.edit_controls => spec.footer(),
            Panel::Tools => spec.grid(DockGrid::rail(Tool::ALL.len())),
            Panel::Objects => spec.footer().heights(DockHeights::new(self.row * 5.0).compact(self.row * 3.0)),
            _ => spec,
        }
    }

    fn permissions(&self, p: &Panel) -> Permissions {
        match p {
            Panel::Canvas | Panel::Send => Permissions::PROTECTED,
            Panel::Tools => Permissions::ALL.collapses(false).shares_column(false),
            _ => Permissions::ALL,
        }
    }
}

fn workspace(sizes: &DockSizes, preview: bool) -> Arc<Workspace<Panel>> {
    if preview {
        let send = Column::new(vec![Group::new(vec![Panel::Send], 0)]).with_width(sizes.column);
        let root = Node::split(
            Axis::X, SplitSize::FixedSecond(sizes.column),
            Node::tabs(vec![Panel::Canvas], 0), Node::dock(DockEdge::End, vec![send]),
        );
        return Arc::new(Workspace::new(Layout::new(Some(root), vec![])));
    }
    let tools = Column::new(vec![Group::new(vec![Panel::Tools], 0)]).with_steps(2);
    // Leave room for all five tabs without shortening Properties and Replicate.
    let inspector_width = sizes.column + 3.0 * sizes.strip;
    let side = Column::new(vec![Group::new(vec![Panel::Objects], 0), Group::new(vec![Panel::PageSetup, Panel::Design, Panel::Trace, Panel::Replicate, Panel::Agents], 0)])
        .with_width(inspector_width);
    let centre = Node::split(
        Axis::X,
        SplitSize::FixedSecond(inspector_width),
        Node::tabs(vec![Panel::Canvas], 0),
        Node::dock(DockEdge::End, vec![side]),
    );
    let root =
        Node::split(Axis::X, SplitSize::FixedFirst(sizes.rail_first + sizes.rail_step), Node::dock(DockEdge::Start, vec![tools]), centre);
    Arc::new(Workspace::new(Layout::new(Some(root), vec![])))
}

fn slots() -> Vec<ToolSlot<Tool>> {
    Tool::ALL
        .into_iter()
        .enumerate()
        .map(|(i, t)| {
            let tools = vec![RailTool::new(t, t)];
            let slot = if matches!(t, Tool::Pan) { ToolSlot::ending_group(i as u32, tools) } else { ToolSlot::new(i as u32, tools) };
            match t {
                Tool::Select => slot.captioned("Navigate"),
                Tool::Rect => slot.captioned("Draw"),
                _ => slot,
            }
        })
        .collect()
}

/// A material: blade settings to start from. Our own starting points — a
/// test cut on the real material is the way to tune them.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Material {
    name: &'static str,
    depth: u8,
    force: u8,
    speed: u8,
    passes: u8,
}

const MATERIALS: [Material; 7] = [
    Material { name: "Copy paper", depth: 1, force: 10, speed: 5, passes: 1 },
    Material { name: "Cardstock (heavy)", depth: 3, force: 22, speed: 4, passes: 1 },
    Material { name: "Cardstock (light)", depth: 2, force: 16, speed: 5, passes: 1 },
    Material { name: "Adhesive vinyl", depth: 1, force: 8, speed: 6, passes: 1 },
    Material { name: "Heat transfer vinyl", depth: 2, force: 12, speed: 5, passes: 1 },
    Material { name: "Sticker paper", depth: 2, force: 14, speed: 5, passes: 1 },
    Material { name: "Custom", depth: 1, force: 10, speed: 5, passes: 1 },
];

#[derive(Clone, Debug, PartialEq)]
enum Conn {
    Off,
    Connecting,
    On { model: String, holders: Vec<i64> },
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Ask {
    Open,
    Import,
    SaveProject,
    PlacePicture,
    SaveSheet,
    SaveScale,
    MatPhoto,
    SavePhotoGrid,
    SaveSvg,
    SaveLaser,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum TraceSource {
    Canvas,
    Placed(u64),
    FromPreview(u64),
}

struct Studio {
    env: RootEnv,
    dock: Option<Arc<Workspace<Panel>>>,
    other_dock: Option<Arc<Workspace<Panel>>>,
    reveal: Option<Panel>,
    preview: bool,
    laser: laser::State,
    show_artwork: bool,
    cut_filter: CutFilter,
    paper: paper::Paper,
    other_view: View,
    print_job: Option<crate::sys::thread::JoinHandle<Result<String, String>>>,
    sheet_problem: Option<String>,
    review: review::Review,
    slots: Tracked<Vec<ToolSlot<Tool>>>,
    last_used: Tracked<LastUsed<Tool>>,
    command: String,
    ask: Option<Ask>,
    trace_request: Option<TraceSource>,
    trace_pick: Option<u64>,
    trace_gesture: Option<craft::behavior::GestureId>,
    svg_import: Option<svg_io::PendingImport>,
    trace_refocus: Option<u64>,
    padding_gesture: Option<craft::behavior::GestureId>,
    bleed_gesture: Option<craft::behavior::GestureId>,
    specs: Tracked<Specs>,
    agents: mcp::Agents,
    doc: Doc,
    files: files::Files,
    recovery: recovery::Recovery,
    menus: menus::Menus,
    windows: windows::Windows,
    untitled: Option<windows::Slot>,
    tabs: tabs::Tabs,
    updates: update::Updates,
    start: start::Start,
    command_states: Tracked<CommandStates>,
    view: View,
    tool: Tool,
    offset_mm: f64,
    offset_round: bool,
    weed_margin: Option<f64>,
    weed_lines: weed::Lines,
    machines: machines::Machines,
    materials: materials::Store,
    checked_setup: bool,
    cutting: bool,
    batch: mat_batch::State,
    mat_photo: mat_photo_ui::State,
    paused: bool,
    progress: Option<(usize, usize)>,
    confirm: Option<cut_plan::Confirmation>,
    highlighted_pass: Option<cut_plan::Row>,
    mark_read: Option<MarkRead>,
    note: String,
    dialogs: Option<Dialogs<Ask>>,
    /// `--connect`: connect to the cutter on the first frame
    auto_connect: bool,
    #[cfg(target_arch = "wasm32")]
    fonts_chosen: sys::fonts::Chosen,
    /// The installed font families, for the text font picker (filled on first use).
    font_entries: Vec<Entry<String>>,
    curve_gesture: Option<craft::behavior::GestureId>,
    /// Files named on the command line, opened on the first frame.
    open_args: Vec<PathBuf>,
    /// Files the OS asks the app to open (Finder double-click, Open With, a
    /// Dock drop) and its quit requests.
    intake: Option<craft::platform::open::FileIntake>,
    /// In-window dialogs (Help › About).
    dialogs_host: craft::ui::dialog::DialogHost,
    experiments: experimental::Browser,
    clipboard: clipboard::Clipboard,
    /// The Design tab's page, kept across selection changes.
    page: inspector::Page,
    align_to_page: bool,
    nesting: arrange::nesting::Nesting,
    lock_ratio: bool,
    /// Groups opened in the Objects tree.
    expanded: std::collections::HashSet<u64>,
    rep: inspector::Replicate,
    /// what the Replicate preview was made from, and how many shapes it adds
    rep_key: Option<(u64, inspector::Replicate)>,
    rep_added: usize,
    rep_ghosts: Vec<doc::Contour>,
    /// the Replicate tab showed this frame (its preview goes when it hides)
    rep_seen: bool,
    stipple_spacing: Option<f64>,
    edit_preview: Option<edit_preview::Preview>,
    edit_seen: bool,
    text_paths: text_path_ui::State,
    /// Registration marks for print and cut (printed with the sheet).
    marks: regmarks::RegMarks,
    marks_in_inches: bool,
    /// Print the cut lines on the sheet too (off: artwork and marks only).
    print_cut_lines: bool,
    scale_readings: [Option<f64>; 2],
    /// Style page: the colour channel, the hex field's last valid value, and
    /// colours typed this session (offered to the next selection)
    colour_merge: merge_colours::Choice,
    channel: doc::Channel,
    hex_last: craft::theme::Rgba,
    /// The Style colour picker was open last pass.
    color_open: bool,
    custom_colors: Vec<doc::Rgb>,
    stipple_radius: Option<f64>,
    stone_diameter: Option<f64>,
    stone_gap: Option<f64>,
}

/// An operation awaiting confirmation. Reading alone never includes a design.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Job {
    Design,
    Mat(usize),
    Test,
    ReadMarks,
}

/// Feedback only. A successful check never bypasses the next job's own scan.
enum MarkRead {
    Preparing,
    Reading,
    Checked,
    Failed(String),
}

impl Studio {
    fn new() -> Studio {
        Studio {
            env: look::appearance(craft::theme::Mode::Dark),
            dock: None,
            other_dock: None,
            reveal: None,
            preview: false,
            laser: Default::default(),
            show_artwork: true,
            cut_filter: CutFilter::All,
            paper: paper::Paper::default(),
            other_view: View::for_cutting(),
            print_job: None,
            sheet_problem: None,
            review: review::Review::default(),
            slots: Tracked::new(slots()),
            last_used: Tracked::new(LastUsed::default()),
            command: String::new(),
            ask: None,
            trace_request: None,
            trace_pick: None,
            trace_gesture: None,
            svg_import: None,
            trace_refocus: None,
            padding_gesture: None,
            bleed_gesture: None,
            specs: Tracked::new(Specs { row: 0.0, preview: false, laser: false, edit_controls: false }),
            agents: Default::default(),
            doc: Doc::default(),
            files: files::Files::default(),
            recovery: recovery::Recovery::default(),
            menus: menus::Menus::default(),
            windows: windows::Windows::default(),
            untitled: None,
            tabs: tabs::Tabs::default(),
            updates: update::Updates::default(),
            start: start::Start::default(),
            command_states: Tracked::new(CommandStates::new()),
            view: View::default(),
            tool: Tool::Select,
            offset_mm: 2.0,
            offset_round: true,
            weed_margin: Some(5.0),
            weed_lines: weed::Lines::None,
            machines: machines::Machines::default(),
            materials: materials::Store::default(),
            checked_setup: false,
            cutting: false,
            batch: Default::default(),
            mat_photo: Default::default(),
            paused: false,
            progress: None,
            confirm: None,
            highlighted_pass: None,
            mark_read: None,
            note: String::new(),
            dialogs: None,
            auto_connect: std::env::args().any(|a| a == "--connect"),
            curve_gesture: None,
            #[cfg(target_arch = "wasm32")]
            fonts_chosen: Default::default(),
            font_entries: {
                text::warm_up();
                vec![]
            },
            intake: None,
            dialogs_host: craft::ui::dialog::DialogHost::new(),
            experiments: experimental::Browser::default(),
            open_args: std::env::args_os().skip(1).filter(|a| !a.to_string_lossy().starts_with("--")).map(PathBuf::from).collect(),
            clipboard: clipboard::Clipboard::default(),
            page: inspector::Page::default(),
            align_to_page: false,
            nesting: Default::default(),
            lock_ratio: true,
            expanded: Default::default(),
            rep: Default::default(),
            rep_key: None,
            rep_added: 0,
            rep_ghosts: vec![],
            rep_seen: false,
            stipple_spacing: Some(3.0),
            edit_preview: None,
            edit_seen: false,
            text_paths: Default::default(),
            stipple_radius: Some(0.5),
            stone_diameter: Some(3.2),
            stone_gap: Some(0.8),
            marks: regmarks::RegMarks::default(),
            marks_in_inches: false,
            print_cut_lines: false,
            scale_readings: [None; 2],
            colour_merge: Default::default(),
            channel: doc::Channel::Fill,
            hex_last: craft::theme::Rgba([0x2F, 0x6B, 0xDF, 255]),
            color_open: false,
            custom_colors: vec![],
        }
    }

    fn mat_area(&self) -> (f64, f64) {
        self.machine().mat_area()
    }

    fn choose_tool(&mut self, tool: Tool) {
        if tool != self.tool {
            self.cancel_edit_preview();
            self.view.guide_pick = None;
            self.mat_photo.cancel();
        }
        if self.tool != tool && (tool == Tool::Points || self.tool == Tool::Points) {
            self.view.cancel_gesture();
        }
        self.tool = tool;
        if matches!(tool, Tool::Freehand | Tool::Points) {
            self.reveal = Some(Panel::Design);
        }
    }

    fn leave_group_on_escape(&mut self, ctx: &egui::Context) {
        use craft::ui::runtime::keys::{Intent, with_window_intents};
        if !self.preview && self.tool == Tool::Select && !self.doc.scope.is_empty() && self.edit_preview.is_none()
            && !self.prompt_pending() && !self.file_busy()
            && with_window_intents(ctx, false, |window| window.take(Intent::Cancel))
        {
            self.run(chrome::Action::LeaveGroup);
            ctx.request_repaint();
        }
    }

    /// Swap workspaces, not documents. Each keeps its own dock, grid and camera.
    fn set_preview(&mut self, preview: bool) {
        self.set_workspace(preview, false);
    }

    fn set_workspace(&mut self, preview: bool, laser: bool) {
        if self.cutting || self.laser.busy() || self.file_busy() || (self.preview == preview && self.laser.active == laser) {
            return;
        }
        let switch_dock = self.preview != preview;
        let refit = self.laser.active != laser;
        // Laser picks individual paths, including locked or hidden output.
        // Reapply the Design workspace selection rules before editing again.
        if self.laser.active && !laser { self.doc.complete_groups(); }
        self.laser.disconnect();
        self.laser.active = laser;
        self.laser.invalidate();
        self.preview = preview;
        self.mat_photo.cancel();
        self.view.guide_pick = None;
        self.cancel_edit_preview();
        if preview {
            self.materials.refresh();
        }
        self.highlighted_pass = None;
        self.trace_refocus = None;
        self.confirm = None;
        self.mark_read = None;
        self.note.clear();
        self.reveal = None;
        self.view.cancel_gesture();
        self.rep.armed = false;
        self.rep_key = None;
        if switch_dock {
            std::mem::swap(&mut self.dock, &mut self.other_dock);
            std::mem::swap(&mut self.view, &mut self.other_view);
        }
        if refit {
            if preview { self.view.refit(); } else { self.other_view.refit(); }
        }
    }

    fn page_guides(&self) -> Option<regmarks::Guides> {
        let (w, h) = self.paper.area();
        self.marks.validate(w, h).ok()?;
        self.marks.guides((w, h))
    }

    fn report_sheet_problem(&mut self, message: String) {
        self.note = message.clone();
        self.sheet_problem = Some(message);
    }

    /// Always use page coordinates for both the print dialog and PDF export.
    fn output_sheet(&mut self, save: bool) {
        if self.print_job.is_some() {
            self.note = "Finish the open print or save dialog first.".into();
            return;
        }
        let (w, h) = self.paper.area();
        if let Err(why) = print_sheet::check_artwork(&self.doc, &self.marks, w, h, self.print_cut_lines) {
            self.report_sheet_problem(why);
            return;
        }
        #[cfg(not(target_os = "macos"))]
        if save {
            self.ask = Some(Ask::SaveSheet);
            return;
        }
        if !save && !self.marks.enabled && !self.doc.shapes.iter().any(|s| {
            let visible = |((x, y), (r, b)): (doc::Pt, doc::Pt)| x <= w && y <= h && r >= 0. && b >= 0.;
            (s.has_artwork() && visible(s.world_bounds()))
                || (self.print_cut_lines && s.is_cut() && s.cut_paths().ok().and_then(|cs| doc::bounds(&cs)).is_some_and(visible))
        }) {
            self.report_sheet_problem("Add artwork on the page or choose a fill or line colour before printing.".into());
            return;
        }
        let snapshot = self.doc.scratch();
        let (marks, cuts) = (self.marks, self.print_cut_lines);
        self.note = if save { "Preparing PDF…" } else { "Preparing to print…" }.into();
        self.print_job = Some(crate::sys::thread::spawn(move || {
            let bytes = print_sheet::sheet_pdf(&snapshot, &marks, w, h, cuts);
            #[cfg(target_os = "macos")]
            if save {
                return printing::save_pdf(&bytes);
            }
            printing::print_pdf(&bytes, w, h)
        }));
    }

    fn settings(&self) -> Settings {
        Self::blade_settings(self.machine().setup)
    }

    fn blade_settings(setup: machines::Setup) -> Settings {
        Settings {
            mat: setup.mat,
            speed: setup.speed.round() as u8,
            force: setup.force.round() as u8,
            accel: setup.accel.round() as u8,
            offset: 18,
            depth: setup.depth.round() as u8,
            overlap: if setup.overlap { 1.0 } else { 0.0 },
        }
    }

    fn job_setup(&self, job: Job) -> Result<machines::Setup, String> {
        let mut setup = self.machine().setup;
        if let Job::Mat(i) = job {
            let batch = self.batch.draft.as_ref().filter(|batch| batch.current(self))
                .ok_or("The design or mat changed. Plan the batch again.")?;
            let sheet = batch.sheets.get(i).ok_or("Select a mat.")?;
            if let Some(preset) = &sheet.preset {
                preset.apply(self.machine().profile(), &mut setup)?;
            }
            setup.mirror = sheet.mirror;
        }
        Ok(setup)
    }

    fn pass_plan(&self) -> Result<cut_plan::Plan, String> {
        let setup = self.machine().setup;
        cut_plan::Plan::new(&self.doc, self.cut_filter, setup.passes, setup.mirror && !self.marks.enabled)
    }

    fn job_contours(&self, job: Job) -> Vec<doc::Contour> {
        match job {
            Job::Design => self.pass_plan().map(|plan| plan.ordered_paths()).unwrap_or_default(),
            Job::Mat(i) => self.job_setup(job).ok().and_then(|setup| {
                let paths = &self.batch.draft.as_ref()?.sheets.get(i)?.paths;
                Some((0..cut_plan::pass_count(setup.passes)).flat_map(|_| paths.iter().cloned()).collect())
            }).unwrap_or_default(),
            Job::Test => (0..cut_plan::pass_count(self.machine().setup.passes)).flat_map(|_| test_cut()).collect(),
            Job::ReadMarks => vec![],
        }
    }

    fn invalidate_confirmation(&mut self) {
        if self.confirm.as_ref().is_some_and(|pending| !pending.matches(self)) {
            self.confirm = None;
            self.checked_setup = false;
            self.note = "The job changed. Review it before sending.".into();
        }
    }

    /// Put the question in the Send panel. Nothing moves before "Cut now".
    fn review_job(&mut self, job: Job) {
        self.checked_setup = false;
        self.confirm = Some(cut_plan::Confirmation::capture(self, job));
    }

    fn confirm_job(&mut self) {
        self.invalidate_confirmation();
        if let Some(pending) = self.confirm.take() {
            self.start(pending.job);
        }
    }

    /// Why a cut can't start now, if it can't.
    fn blocked(&self, job: Job) -> Option<String> {
        self.prepare_with_review(job, review::cached_print_count(self)).err()
    }

    /// Check again at confirmation and send exactly what was checked.
    fn prepare(&self, job: Job) -> Result<Cmd, String> {
        self.prepare_with_review(job, None)
    }

    fn prepare_with_review(&self, job: Job, reviewed_print_issues: Option<usize>) -> Result<Cmd, String> {
        if self.laser.active { return Err("Switch to Cut Preview to send a blade job.".into()); }
        if self.doc.mat_photo.is_some() {
            return Err(mat_photo::OUTPUT_LOCK.into());
        }
        if self.cutting {
            return Err("Wait for the current job to finish.".into());
        }
        if job == Job::Design && self.batch.draft.is_some() {
            return Err("Select a batch mat or close the plan to send the design.".into());
        }
        let setup = self.job_setup(job)?;
        if matches!(job, Job::Mat(_)) && self.batch.draft.as_ref().and_then(|b| b.ticket(job)).is_none() {
            return Err("Select a pending mat to send.".into());
        }
        let Conn::On { model, holders } = &self.machine().conn else { return Err("Connect to the machine first.".into()) };
        if self.marks.enabled && (self.machine().usb() || !supports_registration(model)) {
            return Err("Reading registration marks requires a CAMEO 5 Alpha.".into());
        }
        match self.machine().status {
            Some(Status::Ready) => {}
            Some(Status::NoMat) => return Err("Load the mat on the machine.".into()),
            Some(s) => return Err(format!("The machine isn't ready ({s:?}).")),
            None => return Err("Reading the machine's status…".into()),
        }
        let registration = self.marks.registration(self.paper.area(), self.machine().setup.mat)?;
        if job == Job::ReadMarks {
            return registration.map(Cmd::ReadMarks).ok_or_else(|| "Enable registration marks in Page Setup.".into());
        }
        if job == Job::Test && registration.is_some() {
            return Err("Use Read marks to check a printed sheet.".into());
        }
        if job == Job::Design && registration.is_some() && self.machine().setup.mirror {
            return Err("Turn off mirroring to cut a registered sheet.".into());
        }
        let sheet_preset = if let Job::Mat(i) = job {
            self.batch.draft.as_ref().and_then(|b| b.sheets[i].preset.as_ref())
        } else { None };
        if sheet_preset.or(self.machine().preset.as_ref()).is_some_and(|preset| !preset.compatible(self.machine().profile())) {
            return Err("Choose a material preset for this cutter and tool.".into());
        }
        if !self.machine().manual() && holders.first() != Some(&2) {
            return Err("Put the AutoBlade in holder 1.".into());
        }
        if job == Job::Design && self.doc.shapes.iter().any(|x| !matches!(x.kind, Kind::Picture(_)) && x.output == doc::Output::Sketch) {
            return Err("Sketching with a pen isn't supported yet. Set sketch shapes to Cut or Skip.".into());
        }
        let contours = self.job_contours(job);
        if matches!(job, Job::Mat(_)) {
            if contours.is_empty() || review::outside_mat(&contours, self.mat_area(), setup.overlap) {
                return Err("Check the blade paths on this mat before sending.".into());
            }
        } else if let Some(reason) = self.path_problem(&contours) {
            return Err(reason);
        }
        if review::outside_registration(&contours, self.marks, self.paper.area()) {
            return Err("Move cut paths inside the red border and clear of the hatched corners in Design.".into());
        }
        // Colour and Skip filter the blade, never the printed sheet. Ink or
        // bleed from another object can still obscure a registration mark.
        if job == Job::Design && registration.is_some() {
            let issues = reviewed_print_issues.unwrap_or_else(|| {
                print_sheet::sheet_issues(&self.doc, &self.marks, self.paper.area(), self.print_cut_lines).len()
            });
            if issues > 0 {
                let noun = if issues == 1 { "issue" } else { "issues" };
                return Err(format!("Fix {issues} print {noun} in Sheet checks before cutting."));
            }
        }
        if self.machine().cricut() {
            if !self.machines.key_ready() {
                return Err("Add the machine key under Machines to draw or cut.".into());
            }
            if !self.machine().keyed {
                return Err("Disconnect and connect again to use the machine key.".into());
            }
            return Ok(Cmd::Cricut { contours, options: self.machine().cricut_options(setup) });
        }
        let settings = Self::blade_settings(setup);
        if self.machine().usb() {
            if !(1..=10).contains(&settings.speed) || !(1..=33).contains(&settings.force) {
                return Err("Use speed 1–10 and force 1–33 on a CAMEO 2.".into());
            }
            if !contours.iter().flatten().all(|(x, y)| x.is_finite() && y.is_finite()) {
                return Err("Check the cut coordinates.".into());
            }
        }
        Ok(Cmd::Cut { contours, settings, registration })
    }

    fn path_problem(&self, cs: &[doc::Contour]) -> Option<String> {
        if cs.is_empty() {
            if let Err(why) = self.cut_filter.try_paths(&self.doc) {
                return Some(why);
            }
            return Some(match self.cut_filter {
                CutFilter::Choose(_) if CutFilter::All.shapes(&self.doc).next().is_some() => {
                    "Choose a swatch to preview its cuts.".into()
                }
                CutFilter::One(..) => "No matching cut paths. Choose another swatch or All.".into(),
                _ => "No cut paths. Draw a shape or trace an image in Design.".into(),
            });
        }
        review::outside_mat(cs, self.mat_area(), self.machine().setup.overlap)
            .then(|| "Part of the design is outside the cut area.".into())
    }

    fn start(&mut self, job: Job) {
        let command = match self.prepare(job) {
            Ok(cmd) => cmd,
            Err(reason) => {
                self.note = reason;
                return;
            }
        };
        if self.machine().manual() && !std::mem::take(&mut self.checked_setup) {
            self.note = "Check the mat and the fitted tool first.".into();
            return;
        }
        if !self.machine().link.as_ref().is_some_and(|l| l.send(command)) {
            self.note = "Connection lost. Reconnect before sending.".into();
            return;
        }
        self.cutting = true;
        if let Job::Mat(i) = job && let Some(batch) = &mut self.batch.draft {
            batch.sheets[i].status = mat_batch::Status::Cutting;
            self.batch.running = Some(i);
        }
        self.materials.testing = if job == Job::Test {
            self.materials.tested = None;
            self.machine().profile().map(|profile| (profile, materials::Values::capture(profile, self.machine().setup)))
        } else { None };
        self.paused = false;
        self.progress = None;
        self.mark_read = self.marks.enabled.then_some(MarkRead::Preparing);
        self.note = match job {
            Job::Mat(i) => format!("Cutting mat {}…", i + 1),
            Job::Test => "Test cut…".into(),
            _ if self.marks.enabled => "Preparing to read registration marks…".into(),
            _ => "Cutting…".into(),
        };
    }

    fn machine_event(&mut self, e: Event) {
        self.machine_mut().update(&e);
        let check_only = matches!(e, Event::ScanDone(_));
        match e {
            Event::Connecting | Event::Disconnected(_) => {
                self.confirm = None;
                self.checked_setup = false;
                self.mark_read = None;
                self.progress = None;
                self.paused = false;
                self.cutting = false;
                self.finish_batch_mat(false);
                self.materials.testing = None;
                self.note = match e {
                    Event::Disconnected(why) => why.unwrap_or_else(|| "Disconnected".into()),
                    _ => "Bluetooth connection lost. Reconnecting to the same cutter…".into(),
                };
            }
            Event::Connected { model, .. } => {
                self.note = format!("Connected to {model}");
            }
            Event::Status(s) => {
                if s != Status::Ready && matches!(self.mark_read, Some(MarkRead::Checked)) {
                    self.mark_read = None;
                }
                if s != Status::Ready { self.checked_setup = false; }
            }
            Event::Progress { done, total } => {
                // "Press Go" has been answered.
                if self.machine().cricut() && self.progress.is_none() { self.note.clear(); }
                self.progress = Some((done, total));
            }
            Event::ReadingMarks => {
                self.mark_read = Some(MarkRead::Reading);
                self.note = "Reading registration marks…".into();
            }
            Event::MarksRead => {
                self.mark_read = None;
                self.note = "All four marks read. Cutting…".into();
            }
            Event::Paused(p) => {
                self.paused = p;
                self.note = if p { "Paused on the machine — resume there, or Stop".into() } else { "Cutting…".into() };
            }
            Event::ScanDone(r) | Event::JobDone(r) => {
                self.cutting = false;
                self.paused = false;
                self.progress = None;
                let batch_done = !check_only && self.finish_batch_mat(r.is_ok());
                let test = self.materials.testing.take();
                if !check_only && r.is_ok() && test.is_some() {
                    self.materials.tested = test;
                }
                // The worker requests fresh status immediately after every operation.
                self.note = match r {
                    Ok(()) if check_only => {
                        self.mark_read = Some(MarkRead::Checked);
                        "All four marks read. No cut made.".into()
                    }
                    Err(e) if check_only || self.mark_read.is_some() => {
                        self.mark_read = Some(MarkRead::Failed(e.clone()));
                        e
                    }
                    Ok(()) if self.machine().usb() && test.is_some() => {
                        "USB transfer finished. Check the test cut before saving the preset.".into()
                    }
                    Ok(()) if self.machine().usb() && batch_done => {
                        "USB transfer finished. Check the mat before loading the next one.".into()
                    }
                    Ok(()) if self.machine().usb() => "USB transfer finished. Check the cut on the machine.".into(),
                    Ok(()) if test.is_some() => "Test cut finished. Check the material before saving the preset.".into(),
                    Ok(()) if batch_done => "Mat finished.".into(),
                    Ok(()) if self.machine().setup.pen => "Drawing finished".into(),
                    Ok(()) => "Cut finished".into(),
                    Err(e) => e,
                };
            }
            Event::Note(n) => self.note = n,
        }
    }

    /// Drop artwork at its print size. Trace stays available as an explicit tool.
    fn open_any(&mut self, p: PathBuf) {
        if files::is_project(&p) {
            return self.open_project(p);
        }
        // Artwork opened from the Start page gets a design of its own.
        if self.tabs.start && !self.blank_tab(true) { return; }
        let ext = p.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
        match ext.as_str() {
            ext if svg_io::DRAWINGS.contains(&ext) => self.open_drawing(p),
            _ => self.place_picture(p),
        }
    }

    /// Choose a clear strip between the marks for newly placed artwork.
    fn placement_area(&self, size: doc::Pt) -> (doc::Pt, doc::Pt) {
        let (lo, hi) = self.page_guides().map_or(((0.0, 0.0), self.paper.area()), |g| g.placement_area(size));
        let x = ((hi.0 - lo.0 - size.0) / 2.0).clamp(0.0, 10.0);
        let y = ((hi.1 - lo.1 - size.1) / 2.0).clamp(0.0, 10.0);
        ((lo.0 + x, lo.1 + y), hi)
    }

    /// Places an image, or each page of a PDF, on the page for printing.
    fn place_picture(&mut self, path: PathBuf) {
        let is_pdf = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf"));
        let placed = if is_pdf { picture::load_pdf(&path) } else { picture::load_image(&path).map(|p| vec![p]) };
        let placed = match placed {
            Ok(p) => p,
            Err(e) => {
                self.note = format!("Couldn't open {}: {e:#}", sys::shown(&path));
                return;
            }
        };
        self.doc.checkpoint();
        let mut ids = vec![];
        let mut fitted = false;
        for (i, p) in placed.into_iter().enumerate() {
            let spec = picture::PictureSpec::new(p.name, p.raster);
            let id = self.doc.next_id();
            let Some(mut s) = Shape::new(id, Kind::Picture(spec.clone()), spec.outline()) else { continue };
            // its paper size, shrunk to the printable area when larger
            let ((x0, y0), (x1, y1)) = self.placement_area(p.size_mm);
            let k = ((x1 - x0) / p.size_mm.0).min((y1 - y0) / p.size_mm.1).min(1.0);
            fitted |= k < 1.0;
            (s.w, s.h) = (p.size_mm.0 * k, p.size_mm.1 * k);
            let offset = i as f64 * 5.0;
            (s.x, s.y) = ((x0 + offset).min(x1 - s.w), (y0 + offset).min(y1 - s.h));
            s.output = doc::Output::Skip;
            ids.push(s.id);
            self.doc.insert_in_scope(self.doc.append_index(), s);
        }
        let n = ids.len();
        self.doc.selected = ids;
        self.doc.touched();
        self.note = match (n, fitted) {
            (1, false) => "Placed for printing. Pictures are printed, never cut.".into(),
            (1, true) => "Placed for printing, scaled down to fit. Pictures are printed, never cut.".into(),
            (n, _) => format!("Placed {n} pages for printing. Pictures are printed, never cut."),
        };
    }

    fn save_sheet(&mut self, path: PathBuf) {
        let (w, h) = self.paper.area();
        match print_sheet::write_pdf_opts(&self.doc, &self.marks, w, h, &path, self.print_cut_lines) {
            Ok(()) => self.note = format!("Saved the print sheet to {}", sys::shown(&path)),
            Err(e) => self.report_sheet_problem(format!("Couldn't save the print sheet. {e}")),
        }
    }

    fn save_scale_check(&mut self, path: PathBuf) {
        let result = print_sheet::scale_check(self.paper.area()).and_then(|pdf| {
            crate::sys::atomic::atomic_write(&path, &pdf).map_err(|error| error.to_string())
        });
        match result {
            Ok(()) => self.note = "Scale check saved. Print at actual size and measure both sides.".into(),
            Err(reason) => self.report_sheet_problem(format!("Couldn’t save the scale check. {reason}")),
        }
    }

    fn save_photo_grid(&mut self, path: PathBuf) {
        match crate::sys::atomic::atomic_write(&path, &print_sheet::photo_grid()) {
            Ok(()) => self.note = "Calibration grid saved. Print at actual size and measure both sides.".into(),
            Err(reason) => self.report_sheet_problem(format!("Couldn’t save the calibration grid. {reason}")),
        }
    }

    fn open_drawing(&mut self, path: PathBuf) {
        match svg_io::PendingImport::open(&path) {
            Ok(import) => self.svg_import = Some(import),
            Err(reason) => self.note = reason,
        }
    }

    fn prompt_pending(&self) -> bool {
        self.trace_request.is_some() || self.svg_import.is_some() || self.sheet_problem.is_some() || self.file_prompt_pending() || self.text_paths.missing.is_some()
    }

    /// Keep the trace and print prompts separate even if a background print
    /// job reports a problem while the user is choosing a trace mode.
    fn show_prompt(&mut self, ctx: &egui::Context) {
        if !self.prompt_pending() {
            return;
        }
        let answer = WindowDialogs::of(ctx, &WindowKey::main()).with(|host| {
            if let Some(result) = host.take::<StandardPrompt>() {
                return Some(result);
            }
            if host.is_open::<StandardPrompt>() {
                return None;
            }
            if let Some(prompt) = self.file_prompt() {
                host.open(prompt);
            } else if self.trace_request.is_some() {
                host.open(
                    StandardPrompt::custom("What should the trace follow?")
                        .title(if self.trace_request == Some(TraceSource::Canvas) { "Trace Canvas" } else { "Trace for cutting" })
                        .paragraph("Image lines include interior details. Silhouettes trace only the outside of each separate object.")
                        .button(PromptChoice::Cancel, "Cancel")
                        .button(PromptChoice::Alternate, "Silhouettes")
                        .button(PromptChoice::Proceed, "Image lines")
                        .alternate_role(DialogRole::Alternative),
                );
            } else if let Some(import) = &self.svg_import {
                host.open(import.prompt(self.paper.area()));
            } else if let Some(reason) = &self.sheet_problem {
                host.open(
                    StandardPrompt::custom(reason.clone())
                        .title("Check the print sheet")
                        .button(PromptChoice::Proceed, "OK"),
                );
            } else if self.text_paths.missing.is_some() {
                host.open(
                    StandardPrompt::custom("The lettering is still in the design. Choose another path or keep its saved curve.")
                        .title("Text guide missing")
                        .button(PromptChoice::Cancel, "Later")
                        .button(PromptChoice::Alternate, "Choose guide")
                        .button(PromptChoice::Proceed, "Keep saved curve")
                        .alternate_role(DialogRole::Alternative),
                );
            }
            None
        });
        if let Some(result) = answer {
            if self.file_prompt_pending() {
                self.answer_file_prompt(match result {
                    DialogResult::Ok(answer) => answer.choice,
                    _ => PromptChoice::Cancel,
                });
                return;
            }
            if self.trace_request.is_none() && let Some(import) = self.svg_import.take() {
                if let DialogResult::Ok(answer) = result {
                    self.svg_import = import.place(self, answer.choice);
                }
                return;
            }
            if self.trace_request.is_none() {
                if self.sheet_problem.take().is_none()
                    && let Some(id) = self.text_paths.missing.take()
                    && let DialogResult::Ok(answer) = result
                    && matches!(answer.choice, PromptChoice::Proceed | PromptChoice::Alternate)
                {
                    self.answer_missing_guide(id, answer.choice == PromptChoice::Proceed);
                }
                return;
            }
            let mode = match result {
                DialogResult::Ok(answer) => match answer.choice {
                    PromptChoice::Proceed => Some(TraceMode::Lines),
                    PromptChoice::Alternate => Some(TraceMode::Silhouettes),
                    _ => None,
                },
                _ => None,
            };
            self.finish_trace_request(mode);
        }
    }

    fn finish_trace_request(&mut self, mode: Option<TraceMode>) {
        let Some(source) = self.trace_request.take() else { return };
        let Some(mode) = mode else {
            if let TraceSource::FromPreview(id) = source {
                self.trace_refocus = Some(id);
            }
            return;
        };
        match source {
            TraceSource::Canvas => self.add_canvas_trace(mode),
            TraceSource::Placed(id) => {
                if self.selected_picture().is_some_and(|p| p.id == id) {
                    self.trace_picture(id, mode);
                }
            }
            TraceSource::FromPreview(id) => {
                if self.preview_trace_targets().iter().any(|(candidate, _)| *candidate == id) {
                    self.trace_picture(id, mode);
                }
            }
        }
    }

    /// Offer a genuine trace shortcut, not a remedy for an empty filtered job
    /// or an offset that failed to generate. A skipped trace can still be edited.
    fn preview_trace_targets(&self) -> Vec<(u64, String)> {
        if !self.preview || self.cutting || self.confirm.is_some() || self.cut_filter != CutFilter::All
            || self.doc.shapes.is_empty() || self.doc.shapes.iter().any(Shape::is_cut)
        {
            return vec![];
        }
        self.doc.shapes.iter().filter_map(|shape| {
            let Kind::Picture(picture) = &shape.kind else { return None };
            if self.doc.locked(shape) { return None; }
            // The same file may be placed more than once. Only a trace in
            // the picture's own saved group belongs to this placement.
            let has_trace = !shape.group.is_empty() && self.doc.shapes.iter().any(|other| {
                shape.group == other.group && matches!(&other.kind, Kind::Trace(spec) if spec.name == picture.name)
            });
            (!has_trace).then(|| (shape.id, self.doc.object_name(shape)))
        }).collect()
    }

    fn selected_picture(&self) -> Option<&Shape> {
        let [id] = self.doc.selected.as_slice() else { return None };
        self.doc.shapes.iter().find(|s| s.id == *id && matches!(s.kind, Kind::Picture(_)))
    }

    /// Insert a cut-only trace directly above its picture without restacking
    /// other artwork. The pair uses ordinary saved groups and one undo step.
    fn trace_picture(&mut self, id: u64, mode: TraceMode) {
        let Some(index) = self.doc.shapes.iter().position(|s| s.id == id && !self.doc.locked(s)) else { return };
        let mut shape = self.doc.shapes[index].clone();
        let Kind::Picture(p) = &shape.kind else { return };
        let spec = trace::TraceSpec::new(p.name.clone(), &p.picture.0, mode);
        let contours = match trace::outline(&spec) {
            Ok(cs) => cs,
            Err(e) => {
                self.note = format!("Could not trace this picture. {e:#}");
                return;
            }
        };
        let n = contours.len();
        shape.retrace(spec, contours);
        let cut = self.doc.next_id();
        shape.id = cut;
        shape.output = doc::Output::Cut;
        shape.line = None;
        shape.fill = None;
        let pair = self.doc.next_id();
        self.doc.checkpoint();
        shape.group.push(pair);
        self.doc.shapes[index].group.push(pair);
        self.doc.shapes.insert(index + 1, shape);
        self.show_trace(cut);
        let paths = if n == 1 { "1 cut path".into() } else { format!("{n} cut paths") };
        self.note = format!("Added {paths}. The artwork and cut line move together.");
    }

    fn dialogs(&mut self, ctx: &egui::Context) -> &mut Dialogs<Ask> {
        self.dialogs.get_or_insert_with(|| {
            let ctx = ctx.clone();
            Dialogs::new(Wake::new(move || ctx.request_repaint()))
        })
    }
}

/// The test cut: a 10 mm square with a triangle inside, near the top-left.
fn test_cut() -> Vec<doc::Contour> {
    vec![vec![(5.0, 5.0), (15.0, 5.0), (15.0, 15.0), (5.0, 15.0), (5.0, 5.0)], vec![(10.0, 7.0), (13.0, 13.0), (7.0, 13.0), (10.0, 7.0)]]
}

/// The panels' bodies over the app state.
struct Bodies<'a>(&'a mut Studio);

impl DockPanels<Panel> for Bodies<'_> {
    fn body(&mut self, p: &Panel, ui: &mut Ui, _: &mut BodyCx<'_>) {
        let s = &mut *self.0;
        Stack::new().id_salt(p).fill().scroll(Scroll::vertical()).show(ui, |ui, _| match p {
            Panel::Agents => s.agent_panel(ui),
            Panel::Design => inspector::design_panel(ui, s),
            Panel::Objects => inspector::objects_panel(ui, s),
            Panel::Trace => trace_canvas::panel(ui, s),
            Panel::Replicate => inspector::replicate_panel(ui, s),
            Panel::Send if s.laser.active => laser::panel(ui, s),
            Panel::Send => send_panel(ui, s),
            Panel::PageSetup => page_setup(ui, s),
            Panel::Canvas | Panel::Tools => {}
        });
    }

    fn footer(&mut self, p: &Panel, ui: &mut Ui, _: &mut BodyCx<'_>) {
        match p {
            Panel::Objects => inspector::objects_footer(ui, self.0),
            Panel::Design => edit_preview::footer(ui, self.0),
            Panel::Send if self.0.laser.active => {
                Stack::new().id_salt("laser controls").show(ui, |ui, _| laser::footer(ui, self.0));
            }
            Panel::Send => {
                Stack::new().id_salt("send controls").show(ui, |ui, _| cut_controls(ui, self.0));
            }
            _ => {},
        }
    }

    fn group_view(&mut self, panels: &[Panel], _: usize, ui: &mut Ui, at: GroupAt, _: &mut BodyCx<'_>) -> Option<f32> {
        if panels.contains(&Panel::Tools) {
            let s = &mut *self.0;
            let rail = ToolRail::new("Tools", &s.slots, &s.tool, &s.last_used).captions();
            return Some(match at {
                GroupAt::Measure(width) => rail.measure_rail(ui, width, |_, _| {}).y,
                GroupAt::Show(rect) => {
                    let output = rail.show_rail(ui, |_, _| {});
                    if let Some(tool) = output.select {
                        s.choose_tool(tool);
                    }
                    if let Some(last) = output.last_used {
                        *s.last_used = last;
                    }
                    rect.height()
                }
            });
        }
        if !panels.contains(&Panel::Canvas) {
            return None;
        }
        let GroupAt::Show(rect) = at else { return None };
        let s = &mut *self.0;
        let photo = s.doc.mat_photo.clone();
        let surface = if s.laser.active {
            laser::surface(&s.laser)
        } else { Mat {
            page: if s.preview && s.batch.draft.is_some() { s.mat_area() } else { s.paper.area() },
            cut_area: s.preview.then(|| s.mat_area()),
            inches: !s.preview && s.paper.inches(),
            show_artwork: !s.preview || (s.show_artwork && s.batch.draft.is_none()),
            cut_filter: s.cut_filter,
            mirror_cut: s.machine().setup.mirror && !s.marks.enabled,
            blade_overlap: s.batch.draft.as_ref()
                .and_then(|batch| s.job_setup(Job::Mat(batch.selected)).ok())
                .map_or(s.settings().overlap, |setup| Studio::blade_settings(setup).overlap),
            highlight: s.highlighted_pass,
            photo: if s.preview { None } else { photo.as_ref().and_then(|photo| s.mat_photo.view(photo)) },
            batch: if s.preview {
                s.batch.draft.as_ref().map(|batch| {
                    let paths = if batch.current(s) || s.batch.running.is_some() { &batch.sheet().paths[..] } else { &[] };
                    (paths, batch.highlight.map(|path| (path as usize).saturating_sub(1)))
                })
            } else { None },
            guides: s.page_guides(),
            edit_preview: s.edit_preview.is_some(),
            laser: None,
        }};
        s.view.show(ui, rect, &mut s.doc, &surface, &mut s.tool);
        if let Some(hit) = s.view.photo_hit.take() {
            s.mat_photo.hit(hit);
            ui.ctx().request_repaint();
        }
        if let Some(e) = s.view.error.take() {
            s.note = e;
        }
        if s.view.new_text.take().is_some() {
            s.reveal = Some(Panel::Design);
            s.page = inspector::Page::Transform;
            s.note = "Edit the text in Properties.".into();
        }
        // Over the canvas after it, so its buttons get the pointer first.
        let foot = egui::Rect::from_min_max(egui::pos2(rect.left(), rect.bottom() - 64.0), rect.right_bottom());
        let centred = egui::UiBuilder::new().id_salt("view bar").max_rect(foot).layout(egui::Layout::top_down(egui::Align::Center));
        ui.scope_builder(centred, |ui| {
            Stack::new().id_salt("view tools").label("View").surface(craft::ui::style::SurfaceKind::Raised).pad(Pad::Tight)
                .show(ui, |ui, _| chrome::view_bar(ui, s));
        });
        Some(rect.height())
    }
}

fn icon(name: &'static str) -> IconId {
    IconId::new(name)
}

fn status_words(s: &Studio) -> (String, Tone) {
    // The worker suspends idle polls while a job owns the reply stream.
    // Do not show the previous Ready response as live during a scan.
    if s.cutting {
        return match s.mark_read {
            Some(MarkRead::Preparing) => ("Preparing scan…".into(), Tone::Info),
            Some(MarkRead::Reading) => ("Reading marks…".into(), Tone::Info),
            _ if s.paused => ("Paused".into(), Tone::Warn),
            _ if s.machine().cricut() && s.progress.is_none() => ("Waiting for Go".into(), Tone::Warn),
            _ if s.machine().setup.pen => ("Drawing…".into(), Tone::Info),
            _ => ("Cutting…".into(), Tone::Info),
        };
    }
    idle_status(s.machine().status)
}

fn idle_status(status: Option<Status>) -> (String, Tone) {
    match status {
        Some(Status::Ready) => ("Ready".into(), Tone::Good),
        Some(Status::Busy) => ("Busy".into(), Tone::Info),
        Some(Status::NoMat) => ("No mat loaded".into(), Tone::Warn),
        Some(Status::Paused) => ("Paused".into(), Tone::Warn),
        Some(Status::Cancelling) => ("Cancelling".into(), Tone::Warn),
        Some(Status::Rejected) => ("Rejected the job".into(), Tone::Bad),
        Some(Status::Unknown(_)) | None => ("Reading status…".into(), Tone::Neutral),
    }
}

/// Edits one number of the selected shape; returns the new value when changed.
fn num(ui: &mut Ui, label: &str, value: f64) -> Option<f64> {
    let mut v = Some((value * 100.0).round() / 100.0);
    let before = v;
    Field::new(label.to_string()).show(ui, |ui, _| {
        craft::ui::text::NumberField::new(label.to_string(), Bind::bound(&mut v)).show(ui);
    });
    (v != before).then_some(v).flatten()
}

/// The text of a text shape: what it says, the font, style and size.
/// Returns whether a change starts an undo step. All updates during
/// one curve slider drag share its gesture ID, even before the first delta.
fn text_fields(ui: &mut Ui, s: &mut Studio, spec: &text::TextSpec, edited: &mut Shape) -> bool {
    let mut t = spec.clone();
    Field::new("Text").show(ui, |ui, _| {
        TextField::new("Text", Bind::bound(&mut t.text)).show(ui);
    });
    if s.font_entries.is_empty() {
        s.font_entries = text::families().iter().map(|f| Entry::new(f.clone(), f.clone())).collect();
    }
    let fonts = &s.font_entries;
    Field::new("Font").show(ui, |ui, _| {
        ComboBox::new("Font", Bind::bound(&mut t.family), fonts).show(ui);
    });
    #[cfg(target_arch = "wasm32")]
    {
        if Button::new("Add a font…").show(ui).clicked() { s.fonts_chosen.choose(); }
        match s.fonts_chosen.take() {
            Some(Ok(family)) => {
                t.family = family;
                s.font_entries.clear();
            }
            Some(Err(why)) => s.note = why,
            None => {}
        }
    }
    let names = text::styles(&t.family);
    // Selecting a saved shape must not reshape it with a fallback font
    // just because its original family isn't installed here.
    if t.family != spec.family && !names.contains(&t.style) {
        t.style = text::regular_of(&names);
    }
    let styles: Vec<Entry<String>> = names.iter().map(|x| Entry::new(x.clone(), x.clone())).collect();
    if styles.len() > 1 {
        Field::new("Style").show(ui, |ui, _| {
            Select::new("Style", Bind::bound(&mut t.style), &styles).show(ui);
        });
    }
    if let Some(v) = num(ui, "Font size (mm)", t.size_mm) {
        t.size_mm = v.clamp(1.0, 500.0)
    }
    if let Some(v) = num(ui, "Letter spacing (mm)", t.spacing_mm) {
        t.spacing_mm = v.clamp(-50.0, 100.0)
    }
    if text_path_ui::controls(ui, s, edited.id, &mut t) {
        edited.kind = Kind::Path(format!("Outlines of {}", spec.text));
        return true;
    }
    let mut gesture = None;
    if t.path.is_none() && s.view.guide_pick != Some(edited.id) {
        let single = !t.text.contains(['\n', '\r']);
        Field::new("Curve").show(ui, |ui, _| {
            let out = SliderField::new("Curve", Bind::bound(&mut t.curve), -360.0..=360.0)
                .layout(SliderFieldLayout::Inline)
                .field_sizing(Sizing::Content)
                .unit("°")
                .step(1.0)
                .enabled(single)
                .show(ui);
            gesture = out.edit.events.iter().find_map(craft::behavior::EditEvent::id);
        });
        if single {
            Row::new().wrap(true).show(ui, |ui, _| {
                for (label, angle) in [("Curve up", 120.0), ("Straight", 0.0), ("Curve down", -120.0)] {
                    if Button::new(label).enabled(t.curve != angle).show(ui).clicked() {
                        t.curve = angle;
                    }
                }
            });
        } else {
            t.curve = 0.0;
            Text::new("Curve is available for a single line of text.").show(ui);
        }
    }
    let mut new_step = true;
    if t != *spec {
        match text_path::reshape(edited, t.clone()) {
            Ok(shape) => {
                if t.curve != spec.curve {
                    new_step = gesture.is_none() || gesture != s.curve_gesture;
                    s.curve_gesture = gesture;
                }
                *edited = shape;
            }
            Err(e) => s.note = format!("{e:#}"),
        }
    }
    new_step
}

fn send_panel(ui: &mut Ui, s: &mut Studio) {
    if s.doc.mat_photo.is_some() {
        Notice::new(Tone::Warn, mat_photo::OUTPUT_LOCK).title(experimental::PHOTO.title()).show(ui);
    } else {
        mat_batch_ui::panel(ui, s);
    }
    Section::fixed("Machines").show(ui, |ui, _| machines::panel(ui, s));
    Section::fixed("Cutting mat").show(ui, |ui, _| mat_panel(ui, s));
    if s.batch.draft.is_none() {
        Section::fixed("Cut by colour").show(ui, |ui, _| cut_colour::controls(ui, s));
        cut_plan::panel(ui, s);
        review::panel(ui, s);
    }
    Section::fixed(experimental::PRESETS.label("Material")).show(ui, |ui, _| materials::panel(ui, s));
}

fn cut_controls(ui: &mut Ui, s: &mut Studio) {
    s.invalidate_confirmation();
    if s.confirm.is_none() {
        Text::new(s.machine().name()).role(craft::ui::style::TypeRole::BodyStrong)
            .elide(craft::ui::display::Elide::End).show(ui);
    }
    if s.cutting {
        if let Some(MarkRead::Preparing | MarkRead::Reading) = s.mark_read {
            let message = if matches!(s.mark_read, Some(MarkRead::Preparing)) {
                "Preparing to read marks…"
            } else {
                "Reading the four registration marks…"
            };
            Notice::new(Tone::Info, message).announce(Politeness::Polite).show(ui);
            Progress::indeterminate().label("Registration scan").show(ui);
        } else {
            if s.machine().cricut() && s.progress.is_none() {
                Notice::new(Tone::Info, "Press Go on the machine to start. Nothing moves before that.")
                    .title("Waiting for you").announce(Politeness::Polite).show(ui);
            }
            let (done, total) = s.progress.unwrap_or((0, 1));
            if s.machine().usb() {
                let state = if done == total { "Sent. Waiting for the cutter." } else { "Sending over USB…" };
                Notice::new(Tone::Warn, format!("{state} To stop the blade, cancel on the touchscreen.")).show(ui);
            }
            Progress::new(done as f32 / total.max(1) as f32)
                .label(if s.machine().usb() { "USB transfer" } else { "Cut progress" }).show(ui);
        }
        if s.paused {
            Notice::new(Tone::Warn, "Paused on the machine. Resume there, or press Stop.").show(ui);
        }
    } else if let Some(job) = s.confirm.as_ref().map(|pending| pending.job) {
        let question = match job {
            Job::ReadMarks => "Read all four marks? The mat will move. Nothing will be cut.".to_owned(),
            Job::Test => {
                let passes = cut_plan::pass_count(s.machine().setup.passes);
                if passes == 1 { "Cut a 10 mm test square with an inner triangle?".into() }
                else { format!("Cut a 10 mm test square with an inner triangle in {passes} passes?") }
            }
            Job::Mat(i) => {
                let setup = s.job_setup(job).unwrap_or(s.machine().setup);
                let batch = s.batch.draft.as_ref().expect("batch confirmation has a plan");
                let sheet = &batch.sheets[i];
                let paths = sheet.paths.len();
                let passes = cut_plan::pass_count(setup.passes);
                let mirror = if sheet.mirror { " · Mirrored" } else { "" };
                format!("Cut mat {} of {}? Load the matching material. {paths} paths · {passes} passes{mirror}", i + 1, batch.sheets.len())
            }
            Job::Design => {
                let setup = s.machine().setup;
                let what = if setup.mirror { format!("{}, mirrored left to right", s.cut_filter.label()) } else { s.cut_filter.label() };
                let (paths, passes) = s.pass_plan().map_or((0, 0), |plan| (plan.once.len(), plan.passes));
                let path_text = if paths == 1 { "path" } else { "paths" };
                let pass_text = if passes == 1 { "pass" } else { "passes" };
                if s.marks.enabled {
                    format!("Read four marks, then cut {paths} {path_text} in {passes} {pass_text} ({what})? An unreadable mark stops the job before cutting.")
                } else {
                    format!("Cut {paths} {path_text} in {passes} {pass_text} ({what})? Check that the mat with your material is loaded.")
                }
            }
        };
        let question = if s.machine().setup.pen { question.replacen("Cut ", "Draw ", 1) } else { question };
        let why = s.blocked(job);
        let ready = why.is_none();
        Notice::new(if ready { Tone::Info } else { Tone::Warn }, why.unwrap_or(question))
            .title(s.machine().name()).announce(Politeness::Polite).show(ui);
        if ready && !s.machine().manual() && s.machine().setup.mat == JobMat::M12x24 {
            Text::new(experimental::LONG_MAT.label("Verify the 12 × 24 in mat by hand")).show(ui);
        }
        if ready && !s.machine().usb() {
            Text::new(s.machine().detail()).show(ui);
        }
        if ready && s.machine().cricut() {
            let setup = s.job_setup(job).unwrap_or(s.machine().setup);
            let (tool, clamp) = if setup.pen { ("pen", "A") } else { ("fine-point blade", "B") };
            Text::new(experimental::CRICUT.title()).role(craft::ui::style::TypeRole::BodyStrong).show(ui);
            Text::new(format!("Pressure {}. After sending, press Go on the machine. Nothing moves before that.", setup.force.round())).show(ui);
            Checkbox::new(Bind::bound(&mut s.checked_setup)).label(format!("The mat is loaded and the {tool} is in clamp {clamp}")).show(ui);
        } else if ready && job != Job::ReadMarks {
            let settings = Studio::blade_settings(s.job_setup(job).unwrap_or(s.machine().setup));
            let blade = if s.machine().usb() { "Manual blade" } else { "Blade depth" };
            Text::new(format!("{blade} {} · Force {} · Speed {}", settings.depth, settings.force, settings.speed)).show(ui);
        }
        if ready && s.machine().usb() {
            let depth = Studio::blade_settings(s.job_setup(job).unwrap_or(s.machine().setup)).depth;
            Text::new(experimental::USB.title()).role(craft::ui::style::TypeRole::BodyStrong).show(ui);
            Text::new(format!("Load the mat, check the head is parked left and set the blade to {depth} by hand.")).show(ui);
            Checkbox::new(Bind::bound(&mut s.checked_setup)).label("I checked the mat, head and blade").show(ui);
        }
        let enabled = ready && (!s.machine().manual() || s.checked_setup);
        Row::new().wrap(true).show(ui, |ui, _| {
            let action = match job {
                Job::ReadMarks => "Read now",
                _ if s.machine().cricut() => "Send to the machine",
                _ => "Cut now",
            };
            // Reading marks moves the mat, not the blade.
            let go = if job == Job::ReadMarks {
                Button::new(action).variant(Variant::PRIMARY).enabled(enabled).show(ui).clicked()
            } else {
                blade_button(ui, s, action, enabled)
            };
            if go {
                s.confirm_job();
            }
            if Button::new("Cancel").show(ui).clicked() {
                s.confirm = None;
            }
        });
    } else {
        match &s.mark_read {
            Some(MarkRead::Checked) => {
                Notice::new(Tone::Good, "All four marks read. Send will check again before cutting.").announce(Politeness::Polite).show(ui);
            }
            Some(MarkRead::Failed(reason)) => {
                Notice::new(Tone::Bad, reason.clone()).title("No cut made").announce(Politeness::Assertive).show(ui);
            }
            _ => {}
        }
        let job = s.batch.draft.as_ref().map_or(Job::Design, |batch| Job::Mat(batch.selected));
        let why = s.blocked(job);
        if let Some(w) = &why {
            Text::new(w.clone()).show(ui);
        }
        Row::new().wrap(true).show(ui, |ui, _| {
            let send = match job { Job::Mat(i) => format!("Review mat {}", i + 1), _ => "Send to machine".into() };
            if blade_button(ui, s, &send, why.is_none()) {
                s.review_job(job);
            }
            let (check, title) = if s.marks.enabled {
                (Job::ReadMarks, "Read marks")
            } else if s.batch.draft.is_some() {
                (Job::Test, "Test cutter settings")
            } else {
                (Job::Test, "Test cut")
            };
            if Button::new(title).enabled(s.blocked(check).is_none()).show(ui).clicked() {
                s.review_job(check);
            }
        });
    }
}

/// The one orange button: it leads to a moving blade.
fn blade_button(ui: &mut Ui, s: &Studio, label: &str, enabled: bool) -> bool {
    let scope = look::blade(s.env.mode == craft::theme::ModeChoice::Dark);
    let mut clicked = false;
    Stack::new().id_salt("blade").theme(scope).show(ui, |ui, _| {
        clicked = Button::new(label.to_owned()).variant(Variant::PRIMARY).enabled(enabled).show(ui).clicked();
    });
    clicked
}

fn stop_button(ui: &mut Ui, s: &mut Studio) {
    let usb = s.machine().usb();
    let stoppable = matches!(s.machine().conn, Conn::On { .. }) && (!usb || s.cutting);
    let label = if usb { "Stop sending" } else { "Stop" };
    if Button::new(label).variant(Variant::DANGER).enabled(stoppable).show(ui).clicked()
        && let Some(l) = &s.machine().link
    {
        if s.batch.running.is_some() {
            s.stop_batch();
            return;
        }
        l.stop(s.cutting);
        s.materials.testing = None;
        s.confirm = None;
        s.note = if usb { "Cancel on the touchscreen to stop the blade." } else { "Stopping…" }.into();
    }
}

fn mat_panel(ui: &mut Ui, s: &mut Studio) {
    let entries = [Entry::new(JobMat::M12x12, "12 × 12 in mat"), Entry::new(JobMat::M12x24, "12 × 24 in mat")];
    let before = s.machine().setup.mat;
    ui.add_enabled_ui(!s.cutting, |ui| {
        Select::new("Mat", Bind::bound(&mut s.machine_mut().setup.mat), &entries).sizing(Sizing::FillWidth).show(ui);
    });
    if s.machine().setup.mat != before {
        s.view.refit();
        s.confirm = None;
        s.mark_read = None;
    }
    let (w, h) = s.mat_area();
    Text::new(format!("Cut area {w:.1} × {h:.1} mm")).show(ui);
    if s.machine().setup.mat == JobMat::M12x24 && !s.machine().manual() {
        Notice::new(Tone::Warn, "Check the loaded mat. Automatic size verification is unavailable.")
            .title(experimental::LONG_MAT.title()).show(ui);
    }
    if s.batch.draft.is_some() {
        Switch::new(Bind::bound(&mut s.view.show_grid)).label("Show mat grid").show(ui);
        return;
    }
    // A lone trace is unambiguous even when grouped with its picture.
    // With several traces, only offer the selected one and name it.
    let traces: Vec<_> = s.cut_filter.shapes(&s.doc).filter_map(|shape| match &shape.kind {
        Kind::Trace(t) => Some((shape.id, t.padding.mm, &t.name)),
        _ => None,
    }).collect();
    let mut targets = traces.iter().filter(|(id, _, _)| traces.len() == 1 || s.doc.selected.contains(id));
    if let (Some(&(id, mm, name)), None) = (targets.next(), targets.next()) {
        if traces.len() > 1 {
            Text::new(format!("Trace · {name}")).show(ui);
        }
        let picture = s.doc.shapes.iter().find(|shape| shape.id == id).and_then(|shape| trace_canvas::linked_picture(&s.doc, shape));
        inspector::offset_field(ui, s, id, mm);
        if let Some(picture) = picture {
            inspector::bleed_field(ui, s, picture);
        }
    }
    Switch::new(Bind::bound(&mut s.show_artwork)).label("Show artwork").show(ui);
    Switch::new(Bind::bound(&mut s.view.show_grid)).label("Show mat grid").show(ui);
    let (pw, ph) = s.paper.area();
    if pw > w || ph > h {
        Text::new("The page extends beyond the cut area. Paths stay at actual size.").show(ui);
    }
    if s.marks.enabled {
        match s.marks.registration((pw, ph), s.machine().setup.mat) {
            Err(reason) => { Notice::new(Tone::Warn, reason).show(ui); }
            Ok(_) if s.machine().manual() => {
                Notice::new(Tone::Warn, "Four marks require a CAMEO 5 Alpha. For a plain cut, turn off marks in Page Setup.").show(ui);
            }
            Ok(_) => { Text::new("Place the printed sheet at the top left of the mat. Keep paths inside the registration border and clear of hatched areas.").show(ui); }
        }
    }
}

fn page_setup(ui: &mut Ui, s: &mut Studio) {
    mat_photo_ui::panel(ui, s);
    let before = s.paper;
    Section::fixed("Paper").show(ui, |ui, _| paper::controls(ui, &mut s.paper));
    if s.paper != before {
        if s.paper.area() != before.area() {
            s.scale_readings = [None; 2];
            s.view.refit();
            s.rep_key = None;
        }
        s.note.clear();
    }
    review::panel(ui, s);
    Section::fixed("Registration marks").show(ui, |ui, _| inspector::marks_section(ui, s));
    Section::fixed("Print").show(ui, |ui, _| {
        let (w, h) = s.paper.area();
        if !s.marks.enabled && s.doc.shapes.iter().any(|shape| {
            let outside = |(x, y): doc::Pt| x < -1e-6 || y < -1e-6 || x > w + 1e-6 || y > h + 1e-6;
            (shape.has_artwork() && shape.corners().into_iter().any(outside) && shape.world().into_iter().flatten().any(outside))
                || (s.print_cut_lines && shape.is_cut() && shape.cut_paths().is_ok_and(|cs| cs.into_iter().flatten().any(outside)))
        }) {
            Notice::new(Tone::Warn, "Artwork beyond the paper edges will be cropped when printed.").show(ui);
        }
        Switch::new(Bind::bound(&mut s.print_cut_lines)).label("Print the cut lines too").show(ui);
        if s.marks.enabled {
            Text::new("The white sheet shows the paper size. Check your printer’s margins in the print dialog.").show(ui);
        }
        Text::new("Print at actual size (100%). Measure both axes of the scale check.").show(ui);
        Row::new().wrap(true).show(ui, |ui, _| {
            Button::command(chrome::Action::Print).variant(Variant::PRIMARY).enabled(s.print_job.is_none()).show(ui);
            Button::command(chrome::Action::SaveSheet).enabled(s.print_job.is_none()).show(ui);
            if Button::new("Save scale check PDF…").enabled(print_sheet::scale_span((w, h)).is_ok() && s.print_job.is_none()).show(ui).clicked() {
                s.ask = Some(Ask::SaveScale);
            }
        });
    });
    print_scale::panel(ui, &mut s.scale_readings, s.paper.area());
    Section::new("Drawing options").initially_open(false).show(ui, |ui, _| {
        Switch::new(Bind::bound(&mut s.view.show_grid)).label("Show grid").show(ui);
        let mut snap = s.view.snap > 0.0;
        Switch::new(Bind::bound(&mut snap)).label("Snap to 1 mm").show(ui);
        s.view.snap = if snap { 1.0 } else { 0.0 };
        let mut sides = s.view.sides as f64;
        SliderField::new("Polygon and star points", Bind::bound(&mut sides), 3.0..=12.0).step(1.0).show(ui);
        s.view.sides = sides.round() as u32;
    });
}

impl ShellApp for Studio {
    fn frame_input(&mut self) -> FrameInput {
        FrameInput::new(self.env.clone()).commands(self.command_input()).external_modal(self.file_busy())
    }

    fn logic(&mut self, ctx: &egui::Context) {
        self.poll_menus(ctx);
    }

    fn close_requested(&mut self) -> CloseDecision {
        if self.allow_close() { CloseDecision::Close } else { CloseDecision::Hold }
    }

    /// Dispatch shortcuts, menu items and toolbar commands once, after Craft routes field edits.
    fn output(&mut self, output: FrameOutput) {
        for fired in output.fired {
            if self.prompt_pending() || self.file_busy() || self.recovery.showing() { break; }
            if std::env::var_os("CAMEO_DEBUG_KEYS").is_some() {
                eprintln!("fired {:?}", fired.command);
            }
            if fired.phase == craft::ui::runtime::commands::FirePhase::Release {
                continue;
            }
            if let Some(t) = Tool::from_ref(&fired.command) {
                if !self.preview && !self.tabs.start {
                    self.choose_tool(t);
                }
            } else if let Some(action) = chrome::Action::from_ref(&fired.command) {
                self.run(action);
            }
            if self.preview || self.tabs.start { continue; }
            match EditCommands::from_ref(&fired.command) {
                Some(EditCommands::Undo) => {
                    self.doc.undo();
                    self.note.clear();
                }
                Some(EditCommands::Redo) => {
                    self.doc.redo();
                    self.note.clear();
                }
                Some(EditCommands::SelectAll) => {
                    self.doc.select_all();
                    self.note.clear();
                }
                Some(EditCommands::Delete) => {
                    if self.tool == Tool::Points {
                        self.view.points.delete(&mut self.doc);
                    } else {
                        self.doc.delete_selected();
                    }
                    self.note.clear();
                }
                Some(c @ (EditCommands::Cut | EditCommands::Copy | EditCommands::Paste)) => self.clip(c),
                _ => {}
            }
        }
        // The next frame shows the file picker. Browsers allow one only soon after a key or click.
        #[cfg(target_arch = "wasm32")]
        if self.ask.is_some() { sys::wake(); }
    }

    fn ui(&mut self, ui: &mut Ui) {
        self.events(ui.ctx());
        if self.print_job.as_ref().is_some_and(|job| job.is_finished()) {
            let job = self.print_job.take().unwrap();
            match job.join() {
                Ok(Ok(msg)) => self.note = msg,
                Ok(Err(msg)) => self.report_sheet_problem(msg),
                Err(_) => self.report_sheet_problem("The print dialog stopped unexpectedly.".into()),
            }
        }
        let ctx = ui.ctx().clone();
        if let Some(intake) = &self.intake {
            for request in intake.take() {
                match request {
                    Intake::Open(paths) | Intake::OpenFor { paths, .. } => self.open_args.extend(paths),
                    Intake::Quit => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
                    _ => {}
                }
            }
        }
        // Defer external file-open requests so a pending or running colour pass
        // cannot gain paths from an incoming SVG.
        // A project gets a tab of its own, so only artwork waits for Design.
        while self.open_args.first().is_some_and(|p| !self.preview || self.tabs.start || files::is_project(p)) && !self.cutting && !self.laser.busy() && !self.prompt_pending() && !self.file_busy() && !self.recovery.showing() {
            let p = self.open_args.remove(0);
            self.open_any(p);
        }
        if !self.recovery.showing() && std::mem::take(&mut self.auto_connect) {
            self.find_machines(&ctx, true);
        }
        if std::env::var_os("CAMEO_DEBUG_KEYS").is_some() {
            ctx.input(|i| {
                for e in &i.raw.events {
                    if matches!(e, egui::Event::Key { .. } | egui::Event::Text(_) | egui::Event::AccessKitActionRequest(_)) {
                        eprintln!("raw {e:?}");
                    }
                }
            });
            ctx.input(|i| {
                for e in &i.events {
                    if matches!(e, egui::Event::Key { .. }) {
                        eprintln!("egui {e:?}");
                    }
                }
            });
        }
        self.show_prompt(&ctx);
        #[cfg(target_os = "macos")]
        self.mac_save_picker(&ctx);
        if let Some(ask) = self.ask.take() {
            let images: &[&str] = &["png", "jpg", "jpeg", "gif", "webp", "bmp", "tif", "tiff"];
            let dialog = match ask {
                Ask::Open => FileDialog::open()
                    .title("Open a project or artwork")
                    .filter("Cameo Craft projects and artwork", &[images, &svg_io::DRAWINGS, &[project::EXT, "pdf"]].concat()),
                Ask::Import => FileDialog::open().title("Import an SVG or DXF drawing").filter("SVG and DXF drawings", &svg_io::DRAWINGS),
                Ask::SaveProject => FileDialog::save().title("Save Cameo Craft project").filter("Cameo Craft project", &[project::EXT]).file_name(self.save_name()),
                Ask::MatPhoto => FileDialog::open().title("Open a mat photo").filter("Images", images),
                Ask::SavePhotoGrid => FileDialog::save().title("Save the mat photo calibration grid").filter("PDF", &["pdf"]).file_name("mat-photo-grid.pdf"),
                Ask::PlacePicture => FileDialog::open()
                    .title("Add an image or PDF to the canvas")
                    .filter("Images and PDFs", &[images, &["pdf"]].concat()),
                Ask::SaveSheet => FileDialog::save().title("Save the print sheet as PDF").filter("PDF", &["pdf"]).file_name("print-sheet.pdf"),
                Ask::SaveScale => FileDialog::save().title("Save print scale check").filter("PDF", &["pdf"]).file_name("print-scale-check.pdf"),
                Ask::SaveLaser => FileDialog::save().title("Export laser job").filter("G-code", &["gcode"]).file_name("FALCON.gcode"),
                Ask::SaveSvg => FileDialog::save().title("Export SVG paths").filter("SVG", &["svg"]).file_name(PathBuf::from(self.save_name()).with_extension("svg").to_string_lossy()),
            };
            self.dialogs(&ctx).ask(dialog, ask);
        }
        // files dropped on the window open as designs
        #[cfg(not(target_arch = "wasm32"))]
        let dropped: Vec<PathBuf> =
            ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).filter(|p| !p.as_os_str().is_empty()).collect());
        // The page reads them first and hands over its copies.
        #[cfg(target_arch = "wasm32")]
        let dropped = sys::take_incoming();
        for p in dropped {
            if self.prompt_pending() || self.file_busy() || self.recovery.showing() { break; }
            if self.preview && !self.tabs.start && !files::is_project(&p) {
                self.note = "Switch to Design to place artwork.".into();
                break;
            }
            self.open_any(p);
        }

        self.agent_events(&ctx);
        self.tend_parked(&ctx);
        // The list may change while a design is in view, here or in another window.
        if !self.tabs.start { self.start.refresh(); }
        self.mat_photo.check_source(self.doc.mat_photo.as_ref());
        self.rep_seen = false;
        self.edit_seen = false;
        AppShell::new(WindowKey::main())
            .window_title(format!("{} — Cameo Craft", self.project_name()))
            .title_bar(|_| None, |ui, _, s: &mut Studio| chrome::title_bar(ui, s))
            .top(Slot::new("ribbon").label("Tools").size(SlotSize::Content), |_| None, |ui, _, s| chrome::ribbon(ui, s))
            .bottom(Slot::new("status").label("Status").size(SlotSize::OptionsBar), |_| None, |ui, _, s| chrome::bottom_bar(ui, s))
            .page(self.tabs.start, craft::ui::runtime::commands::CommandScope::new("cameo.start"), |_| None, |ui, _, s| start::page(ui, s))
            .page_kind(PageKind::BelowTitle)
            .body_label(if self.laser.active { "Laser" } else if self.preview { "Cut Preview" } else { "Design" })
            .body(|ui, _, s| {
                if s.laser.active { s.laser.refresh(&s.doc); }
                let sizes = DockSizes::of_scope(ui);
                let layout = Specs { row: sizes.strip, preview: s.preview, laser: s.laser.active, edit_controls: s.edit_preview.is_some() };
                if *s.specs != layout {
                    *s.specs = layout;
                }
                let mut dock = s.dock.clone().unwrap_or_else(|| workspace(&sizes, s.preview));
                let specs = s.specs.clone();
                if let Some(panel) = s.reveal.take() {
                    let model = Arc::make_mut(&mut dock);
                    let _ = model.set_visible(panel, true, Some(Panel::Design), false, |p| specs.permissions(p));
                    let _ = model.apply(craft::behavior::dock::Action::reveal(panel), false, |p| specs.permissions(p));
                }
                DockArea::new(if s.preview { "Preview dock" } else { "Design dock" }, Bind::bound(&mut dock), &specs, &mut Bodies(s), DockConfig::default().native_windows(false).column_cards(ColumnCards::All).tab_look(craft::ui::tabs::PanelTabLook::Pill)).show(ui);
                s.dock = Some(dock);
            })
            .show(ui, self);
        // The title bar was drawn before the page could change what it shows.
        if self.tabs.changed() { ctx.request_repaint(); }
        review::locate_object(self, &ctx);
        self.update_text_guides(&ctx);
        self.cancel_photo_on_escape(&ctx);
        self.cancel_guide_on_escape(&ctx);

        if !self.rep_seen && !self.view.ghosts.is_empty() {
            self.view.ghosts.clear();
            self.rep_key = None;
            ctx.request_repaint();
        }
        if !self.edit_seen && self.edit_preview.is_some() {
            self.cancel_edit_preview();
            ctx.request_repaint();
        }
        if let Some(d) = &mut self.dialogs {
            #[cfg(not(target_arch = "wasm32"))]
            d.show_pending(None::<&winit::window::Window>);
            #[cfg(target_arch = "wasm32")]
            d.show_pending();
            let answers = d.take_answers();
            for (ask, answer) in answers {
                ctx.request_repaint();
                match (ask, answer) {
                    (Ask::SaveLaser, answer) => laser::export::answer(self,answer),
                    (Ask::SaveProject, answer) => self.save_answer(answer),
                    (Ask::SaveSheet, Answer::Saved { path, .. }) => self.save_sheet(path),
                    (Ask::SaveScale, Answer::Saved { path, .. }) => self.save_scale_check(path),
                    (Ask::SavePhotoGrid, Answer::Saved { path, .. }) => self.save_photo_grid(path),
                    (Ask::SaveSvg, Answer::Saved { path, .. }) => self.save_svg(path),
                    (ask, Answer::Paths(paths)) => {
                        if let Some(p) = paths.into_iter().next() {
                            match ask {
                                Ask::Open | Ask::Import => self.open_any(p),
                                Ask::MatPhoto => self.load_mat_photo(p),
                                Ask::SavePhotoGrid => self.save_photo_grid(p),
                                Ask::SaveProject | Ask::SaveLaser => unreachable!(),
                                Ask::PlacePicture => self.place_picture(p),
                                Ask::SaveSheet => self.save_sheet(p),
                                Ask::SaveScale => self.save_scale_check(p),
                                Ask::SaveSvg => self.save_svg(p),
                            }
                        }
                    }
                    (_, Answer::Unavailable(why)) => self.note = format!("File dialog unavailable: {why}"),
                    _ => {}
                }
            }
        }
        if let Err(error) = self.windows.poll(&ctx, self.env.mode == craft::theme::ModeChoice::Light) {
            self.note = format!("Couldn’t open a new window. {error}");
        }
        if self.cutting { self.experiments.open = false; }
        self.experiments.show(ui);
        self.dialogs_host.run(ui);
        let _ = self.dialogs_host.take::<craft::ui::patterns::form_dialogs::HostedAbout>();
        self.recovery_ui(ui);
        self.update_ui(ui);
        self.autosave(&ctx);
        self.cancel_edit_on_escape(&ctx);
        // Escape left over by dialogs, fields and an active canvas tool closes one group level.
        self.leave_group_on_escape(&ctx);
        if self.files.close {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        if self.print_job.is_some() || self.cutting || self.machines.working() {
            ctx.request_repaint_after(std::time::Duration::from_millis(250));
        }
        #[cfg(target_arch = "wasm32")]
        self.tend_page();
    }
}

// macOS draws the Dock icon edge to edge, so it gets the tile padded to the
// system icon grid; other systems get the full tile.
#[cfg(target_os = "macos")]
const WINDOW_ICON: &[u8] = include_bytes!("../assets/icon/mac-256.png");
#[cfg(not(target_os = "macos"))]
const WINDOW_ICON: &[u8] = include_bytes!("../assets/icon/icon-256.png");

const APP_ID: &str = "br.app.playbot.cameo-craft";

fn window_spec() -> AppSpec {
    let spec = AppSpec::new(APP_ID, "Cameo Craft", Defaults::new([1360.0, 860.0], [960.0, 640.0]))
        .icon(WINDOW_ICON);
    // The native window and AppShell must agree on who draws and handles the title bar.
    let frame = policy::decide_for(Prefix::new("CAMEO"), spec.shell_info.backend, policy::TitleBarPref::Integrated);
    spec.frame(frame)
}

/// The browser build: the same window on the page's canvas.
#[cfg(target_arch = "wasm32")]
fn main() {
    use eframe::wasm_bindgen::{JsCast as _, JsValue};
    use eframe::web_sys::{HtmlCanvasElement, window};

    wasm_bindgen_futures::spawn_local(async {
        // The page's own handler tells the user what this throws.
        let stop = |why: &str| eframe::wasm_bindgen::throw_val(js_sys::Error::new(why).into());
        if let Err(error) = sys::start().await { stop(&error); }
        let canvas = window()
            .and_then(|window| window.document())
            .and_then(|document| document.get_element_by_id("app"))
            .and_then(|element| element.dyn_into::<HtmlCanvasElement>().ok());
        let Some(canvas) = canvas else { return stop("The page has no canvas") };
        chrome::register_icons();
        let make = |ctx: &egui::Context| {
            sys::attach(ctx);
            let mut studio = Studio::new();
            look::install_fonts(ctx);
            studio.untitled = studio.windows.number();
            studio.tabs.empty = true;
            studio.tabs.start = true;
            studio.init_recovery();
            if sys::prefers_light() { studio.env = look::appearance(craft::theme::Mode::Light); }
            studio.menus.install(ctx);
            studio
        };
        match craft::ui::shell::app::start_web(canvas, window_spec(), make).await {
            // Dropping the runner would leave the app without its events.
            Ok(runner) => std::mem::forget(runner),
            Err(error) => eframe::wasm_bindgen::throw_val(JsValue::from(error)),
        }
    });
}

#[cfg(not(target_arch = "wasm32"))]
fn main() {
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--experimental")) {
        print!("{}", experimental::checklist());
        return;
    }
    if std::env::args().any(|a| a == "--version") {
        println!("{} {}\n{}", about::APP_NAME, about::version(), about::notice());
        return;
    }
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--mcp")) {
        if let Err(e) = mcp::bridge() {
            eprintln!("Cameo Craft MCP: {e}");
            std::process::exit(1);
        }
        return;
    }
    // Asked before an update can move the file.
    let _ = update::exe();
    // On macOS this same program also runs as the Cricut Bluetooth helper.
    if cameo5a::cricut::bridge() {
        return;
    }
    chrome::register_icons();
    // The intake exists before the event loop so the Apple event that launched
    // the app (a Finder double-click) is caught; it wakes the UI once the UI exists.
    let ui_ctx: Arc<std::sync::OnceLock<egui::Context>> = Arc::default();
    let woken = ui_ctx.clone();
    let (intake, sender) = FileIntake::new(craft::host::Wake::new(move || {
        if let Some(ctx) = woken.get() {
            ctx.request_repaint();
        }
    }));
    #[cfg(target_os = "macos")]
    let _apple_events = craft::platform::open::apple_events::install(sender);
    #[cfg(not(target_os = "macos"))]
    drop(sender);
    let make = move |ctx: &egui::Context| {
        let _ = ui_ctx.set(ctx.clone());
        let mut studio = Studio::new();
        studio.intake = Some(intake);
        look::install_fonts(ctx);
        studio.windows.number_designs();
        studio.untitled = studio.windows.number();
        // Nothing to show yet, so offer the last projects instead of a blank page.
        studio.tabs.empty = studio.open_args.is_empty();
        studio.tabs.start = studio.tabs.empty;
        studio.init_recovery();
        if let Some(root) = crate::sys::data_dir() {
            studio.updates.watch(ctx, root.join("Cameo Craft"), std::env::args_os().any(|arg| arg == windows::SECOND));
        }
        if std::env::args_os().any(|arg| arg == "--light") {
            studio.env = look::appearance(craft::theme::Mode::Light);
        }
        studio.menus.install(ctx);
        studio
    };
    if let Err(e) = craft::ui::shell::app::run(window_spec(), make) {
        eprintln!("{e}");
        std::process::exit(1);
    }
    update::restart_if_asked();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_and_title_bar_share_one_frame() {
        let spec = window_spec();
        let decision = spec.frame.as_ref().expect("window needs an explicit frame policy");
        let viewport = craft::ui::shell::app::native_options(&spec).viewport;
        if decision.overridden.is_none() && decision.desktop.kind != policy::DesktopKind::Tiling {
            assert!(!matches!(decision.frame, policy::Frame::Native));
        }
        match decision.frame {
            policy::Frame::Integrated(_) => assert_eq!(viewport.decorations, Some(false)),
            policy::Frame::Inset(_) => assert_eq!(viewport.fullsize_content_view, Some(true)),
            policy::Frame::Native => assert_eq!(viewport.decorations, Some(true)),
        }
    }

    fn with_rectangle() -> Studio {
        let mut s = Studio::new();
        let id = s.doc.next_id();
        s.doc.add(Shape::drawn(id, Kind::Rect, 40.0, 40.0, 20.0, 20.0));
        s
    }

    fn ready_sheet() -> Studio {
        let mut s = with_rectangle();
        s.machine_mut().conn = Conn::On { model: "CAMEO 5 ALPHA V1.02".into(), holders: vec![2, 0] };
        s.machine_mut().status = Some(Status::Ready);
        s.marks.enabled = true;
        s
    }

    #[test]
    fn a_colour_pass_keeps_cut_order_registration_and_artwork() {
        use doc::Channel::{Fill, Line};
        let mut s = ready_sheet();
        let colour = Some([0x19, 0x48, 0xb3]);
        s.doc.shapes[0].fill = colour;
        for i in 1..4 {
            let id = s.doc.next_id();
            let mut shape = Shape::drawn(id, Kind::Ellipse, 40. + i as f64 * 30., 40., 20., 20.);
            shape.line = None;
            if i != 2 { shape.fill = colour; }
            if i == 1 { shape.output = doc::Output::Skip; }
            s.doc.add(shape);
        }
        let original = s.doc.shapes.clone();
        let selected = s.doc.selected.clone();
        let ink = || print_sheet::sheet_pdf(&s.doc, &s.marks, 210., 297., true);
        let print = ink();
        s.cut_filter = CutFilter::One(Fill, colour);
        s.machines.active_mut().setup.passes = 2.;
        let once = [original[0].world(), original[3].world()].concat();
        assert_eq!(s.cut_filter.paths(&s.doc), once);
        assert_eq!(s.cut_filter.summary(&s.doc), "2 shapes (fill #1948B3)");
        let Ok(Cmd::Cut { contours, registration: Some(_), .. }) = s.prepare(Job::Design) else { panic!() };
        assert_eq!(contours, [once.clone(), once].concat());
        s.cut_filter = CutFilter::One(Line, None);
        assert_eq!(s.cut_filter.paths(&s.doc), [original[2].world(), original[3].world()].concat());
        s.cut_filter = CutFilter::One(Fill, None);
        assert_eq!(s.cut_filter.paths(&s.doc), original[2].world());
        s.cut_filter = CutFilter::One(Line, Some(doc::INK));
        assert_eq!(s.cut_filter.paths(&s.doc), original[0].world());
        assert_eq!(ink(), print);
        assert_eq!(s.doc.shapes, original);
        assert_eq!(s.doc.selected, selected);
        s.cut_filter = CutFilter::All;
        assert_eq!(s.cut_filter.paths(&s.doc).len(), 3);
    }

    #[test]
    fn six_paths_repeat_in_the_order_captured_by_the_cutter_link() {
        let mut s = ready_sheet();
        s.marks.enabled = false;
        let mut expected = vec![];
        let selected = Some([75, 124, 168]);
        s.doc = Doc::default();
        for i in 0..8 {
            let id = s.doc.next_id();
            let mut square = Shape::drawn(id, Kind::Rect, 15. + 24. * i as f64, 20., 10., 10.);
            square.fill = selected;
            if i == 2 {
                square.fill = Some([162, 64, 39]);
            } else if i == 5 {
                square.output = doc::Output::Skip;
            } else {
                expected.extend(square.world());
            }
            s.doc.add(square);
        }
        s.cut_filter = CutFilter::One(doc::Channel::Fill, selected);
        s.machine_mut().setup.passes = 2.;
        let plan = s.pass_plan().unwrap();
        assert_eq!(plan.once, expected);
        assert_eq!(plan.once.len(), 6);
        let (link, mut commands, _) = machine::test_link();
        s.machine_mut().link = Some(link);
        s.confirm = Some(cut_plan::Confirmation::capture(&s, Job::Design));
        s.confirm_job();
        let Cmd::Cut { contours, settings, registration: None } = commands.try_recv().unwrap() else { panic!("expected one design cut") };
        assert_eq!(contours, [expected.clone(), expected.clone()].concat());
        assert_eq!(contours.len(), 12);
        assert!(commands.try_recv().is_err());
        let job = cameo5a::job::build(&settings, &contours).unwrap();
        let starts = |paths: &[doc::Contour]| paths.iter().map(|path| {
            let first = cameo5a::job::with_overlap(path, settings.overlap)[0];
            let (feed, carriage) = cameo5a::job::su(first);
            format!("M{feed},{carriage}")
        }).collect::<Vec<_>>();
        let expected_starts = starts(&expected);
        let actual_starts: Vec<_> = job.body.into_iter().filter(|cmd| cmd.starts_with('M') && cmd != "M0,0").collect();
        assert_eq!(actual_starts, [expected_starts.clone(), expected_starts].concat());
    }

    #[test]
    fn a_changed_job_or_unready_device_cannot_use_the_old_confirmation() {
        let edits: [fn(&mut Studio); 6] = [
            |s| s.doc.nudge((2., 0.)),
            |s| s.cut_filter = CutFilter::One(doc::Channel::Fill, Some(doc::INK)),
            |s| s.machine_mut().setup.speed = 10.,
            |s| s.machine_mut().setup.passes = 2.,
            |s| s.machine_mut().setup.mat = JobMat::M12x24,
            |s| s.marks.enabled = false,
        ];
        for edit in edits {
            let mut s = ready_sheet();
            let (link, mut commands, _) = machine::test_link();
            s.machine_mut().link = Some(link);
            s.confirm = Some(cut_plan::Confirmation::capture(&s, Job::Design));
            s.checked_setup = true;
            edit(&mut s);
            s.confirm_job();
            assert!(s.confirm.is_none() && !s.checked_setup && !s.cutting);
            assert!(s.note.contains("job changed"));
            assert!(commands.try_recv().is_err());
        }
        let mut s = ready_sheet();
        let (link, mut commands, _) = machine::test_link();
        s.machine_mut().link = Some(link);
        s.confirm = Some(cut_plan::Confirmation::capture(&s, Job::Design));
        s.machine_mut().status = Some(Status::NoMat);
        s.confirm_job();
        assert!(commands.try_recv().is_err());
        assert!(s.note.contains("Load the mat"));
    }

    #[test]
    fn mirror_preview_matches_the_cut_and_registered_positions_stay_fixed() {
        let mut s = ready_sheet();
        s.marks.enabled = false;
        let id = s.doc.next_id();
        s.doc.add(Shape::drawn(id, Kind::Line, 95., 70., 9., 7.));
        let original = s.doc.cut_contours();
        let (link, mut commands, _) = machine::test_link();
        s.machine_mut().link = Some(link);
        s.confirm = Some(cut_plan::Confirmation::capture(&s, Job::Design));
        s.machine_mut().setup.mirror = true;
        s.confirm_job();
        assert!(commands.try_recv().is_err(), "mirror changes require a new confirmation");
        let plan = s.pass_plan().unwrap();
        assert_ne!(plan.once, original);
        assert_eq!(doc::bounds(&plan.once), doc::bounds(&original));
        assert_eq!(s.doc.cut_contours(), original);
        let Ok(Cmd::Cut { contours, .. }) = s.prepare(Job::Design) else { panic!() };
        assert_eq!(contours, plan.once);
        s.marks.enabled = true;
        assert_eq!(s.pass_plan().unwrap().once, original);
        assert!(s.blocked(Job::Design).unwrap().contains("mirroring"));
        assert!(matches!(s.prepare(Job::ReadMarks), Ok(Cmd::ReadMarks(_))));
    }

    #[test]
    fn an_unset_or_stale_swatch_never_sends_the_whole_design() {
        let mut s = ready_sheet();
        s.cut_filter = CutFilter::Choose(doc::Channel::Line);
        assert!(s.prepare(Job::Design).is_err());
        assert!(matches!(s.prepare(Job::ReadMarks), Ok(Cmd::ReadMarks(_))));
        s.cut_filter = CutFilter::One(doc::Channel::Line, Some(doc::INK));
        s.set_preview(true);
        assert!(s.prepare(Job::Design).is_ok());
        s.set_preview(false);
        s.doc.shapes[0].line = None;
        s.set_preview(true);
        assert!(s.cut_filter.paths(&s.doc).is_empty());
        assert!(s.blocked(Job::Design).unwrap().contains("No matching"));
        s.marks.enabled = false;
        let Ok(Cmd::Cut { contours, .. }) = s.prepare(Job::Test) else { panic!() };
        assert_eq!(contours, test_cut());
    }

    #[test]
    fn colour_passes_still_check_corners_mat_and_unsupported_sketches() {
        let mut s = ready_sheet();
        s.cut_filter = CutFilter::One(doc::Channel::Fill, None);
        s.doc.shapes[0].x = 20.;
        s.doc.shapes[0].y = 20.;
        assert!(s.blocked(Job::Design).unwrap().contains("corners"));
        s.marks.enabled = false;
        s.doc.shapes[0].x = -1.;
        assert!(s.blocked(Job::Design).unwrap().contains("outside"));
        s.doc.shapes[0].x = 40.;
        let id = s.doc.next_id();
        let mut sketch = Shape::drawn(id, Kind::Rect, 100., 100., 20., 20.);
        sketch.output = doc::Output::Sketch;
        sketch.fill = Some(doc::INK);
        s.doc.add(sketch);
        assert!(s.blocked(Job::Design).unwrap().contains("Sketch"));
    }

    #[test]
    fn a_registered_colour_pass_rechecks_print_only_ink_and_bleed_before_dispatch() {
        let mut s = ready_sheet();
        s.cut_filter = CutFilter::One(doc::Channel::Line, Some(doc::INK));
        let (link, mut commands, _) = machine::test_link();
        s.machine_mut().link = Some(link);
        let mut ink = Shape::drawn(s.doc.next_id(), Kind::Rect, 20., 20., 6., 6.);
        ink.output = doc::Output::Skip;
        s.doc.add(ink);
        let raster = craft::trace::Raster::from_fn(48, 48, |_, _| [26, 102, 150, 255]);
        let mut picture = picture::PictureSpec::new("Blue".into(), raster);
        picture.bleed.mm = 2.;
        let outline = picture.outline();
        let mut image = Shape::new(s.doc.next_id(), Kind::Picture(picture), outline).unwrap();
        (image.x, image.y, image.w, image.h) = (37., 22., 6., 6.);
        s.doc.add(image);

        assert_eq!(s.pass_plan().unwrap().once, s.doc.shapes[0].world());
        assert!(s.blocked(Job::Design).unwrap().contains("2 print issues"));
        assert!(matches!(s.prepare(Job::ReadMarks), Ok(Cmd::ReadMarks(_))));
        s.doc.shapes[1].y += 40.;
        s.doc.touched();
        assert!(s.blocked(Job::Design).unwrap().contains("1 print issue"));
        s.confirm = Some(cut_plan::Confirmation::capture(&s, Job::Design));
        s.confirm_job();
        assert!(commands.try_recv().is_err() && !s.cutting);
        assert!(s.note.contains("1 print issue"));

        s.doc.shapes[2].x += 40.;
        s.doc.touched();
        assert!(s.blocked(Job::Design).is_none());
        s.confirm = Some(cut_plan::Confirmation::capture(&s, Job::Design));
        s.confirm_job();
        assert!(matches!(commands.try_recv(), Ok(Cmd::Cut { registration: Some(_), .. })));
    }

    #[test]
    fn read_marks_alone_needs_a_ready_alpha_but_no_design_or_blade() {
        let mut s = ready_sheet();
        s.doc.shapes.clear();
        s.machine_mut().conn = Conn::On { model: "CAMEO 5 ALPHA".into(), holders: vec![0, 0] };
        assert!(matches!(s.prepare(Job::ReadMarks), Ok(Cmd::ReadMarks(_))));
        assert!(s.prepare(Job::Design).is_err());
        for status in [None, Some(Status::NoMat), Some(Status::Busy), Some(Status::Paused)] {
            s.machine_mut().status = status;
            assert!(s.prepare(Job::ReadMarks).is_err());
        }
        s.machine_mut().status = Some(Status::Ready);
        s.machine_mut().conn = Conn::Off;
        assert!(s.prepare(Job::ReadMarks).is_err());
    }

    #[test]
    fn every_marked_design_job_carries_one_scan_even_after_a_successful_check() {
        let mut s = ready_sheet();
        s.machine_mut().setup.passes = 2.;
        let Cmd::ReadMarks(checked) = s.prepare(Job::ReadMarks).unwrap() else { panic!() };
        s.machine_event(Event::ScanDone(Ok(())));
        assert!(matches!(s.mark_read, Some(MarkRead::Checked)));
        assert!(s.prepare(Job::Design).is_err(), "await fresh machine status");
        s.machine_event(Event::Status(Status::Ready));
        let Cmd::Cut { contours, registration, .. } = s.prepare(Job::Design).unwrap() else { panic!() };
        assert_eq!(registration, Some(checked));
        let first = s.doc.cut_contours();
        assert_eq!(contours, [first.clone(), first].concat());
        assert!(s.prepare(Job::Test).is_err());
        s.set_preview(true);
        assert!(s.mark_read.is_none());
        s.marks.enabled = false;
        assert!(s.prepare(Job::ReadMarks).is_err());
        for job in [Job::Test, Job::Design] {
            assert!(matches!(s.prepare(job), Ok(Cmd::Cut { registration: None, .. })));
        }
    }

    #[test]
    fn a_marked_job_never_falls_back_to_a_plain_cut() {
        let mut s = ready_sheet();
        s.marks.thickness_mm = s.marks.length_mm;
        assert!(s.prepare(Job::ReadMarks).is_err());
        assert!(s.prepare(Job::Design).is_err());
        s.marks.thickness_mm = 0.5;
        s.machine_mut().conn = Conn::On { model: "CAMEO 5".into(), holders: vec![2] };
        assert!(s.prepare(Job::ReadMarks).is_err());
        assert!(s.prepare(Job::Design).is_err());
        s.marks.enabled = false;
        assert!(s.prepare(Job::Design).is_ok());
        let mut s = ready_sheet();
        s.doc.shapes[0].x = 20.;
        s.doc.shapes[0].y = 20.;
        assert!(s.blocked(Job::Design).unwrap().contains("corners"));
        assert!(s.prepare(Job::ReadMarks).is_ok());
    }

    #[test]
    fn scan_failure_and_post_registration_cut_failure_are_distinct() {
        let mut s = ready_sheet();
        for done in [Event::ScanDone(Err("Unreadable".into())), Event::JobDone(Err("Unreadable".into()))] {
            s.cutting = true;
            s.machine_event(Event::ReadingMarks);
            assert_eq!(status_words(&s).0, "Reading marks…");
            assert!(s.prepare(Job::Design).is_err());
            s.machine_event(done);
            assert!(!s.cutting);
            assert!(matches!(&s.mark_read, Some(MarkRead::Failed(reason)) if reason == "Unreadable"));
        }
        s.machine_event(Event::ReadingMarks);
        s.machine_event(Event::MarksRead);
        s.machine_event(Event::JobDone(Err("Stopped".into())));
        assert!(s.mark_read.is_none());
        assert_eq!(s.note, "Stopped");
    }

    #[test]
    fn design_opens_blank_and_keeps_its_document_and_camera_across_preview() {
        let mut s = Studio::new();
        assert!(!s.preview && s.doc.shapes.is_empty() && !s.view.show_grid);
        assert_eq!(s.paper.area(), (210.0, 297.0));
        let id = s.doc.next_id();
        s.doc.add(Shape::drawn(id, Kind::Star(5), 90., 80., 50., 60.));
        let paths = s.doc.cut_contours();
        s.view.zoom_by(1.5);
        let zoom = s.view.zoom();
        s.set_preview(true);
        assert!(s.view.show_grid);
        s.run(chrome::Action::Duplicate);
        assert_eq!(s.doc.cut_contours(), paths);
        s.machine_mut().setup.mat = JobMat::M12x24;
        s.set_preview(false);
        assert_eq!(s.view.zoom(), zoom);
        assert_eq!(s.paper.area(), (210.0, 297.0));
        assert_eq!(s.doc.selected, [id]);
        s.doc.undo();
        assert!(s.doc.shapes.is_empty());
    }

    #[test]
    fn padding_is_shared_by_preview_send_and_optional_print_lines_only() {
        let mut s = with_rectangle();
        let image = craft::trace::Raster::from_fn(20, 20, |_, _| [0, 0, 0, 255]);
        let mut spec = trace::TraceSpec::new("sticker".into(), &image, TraceMode::Silhouettes);
        s.doc.shapes[0].kind = Kind::Trace(spec.clone());
        let sheet = |s: &Studio, lines| print_sheet::sheet_pdf(&s.doc, &s.marks, 210., 297., lines);
        let ink = sheet(&s, false);
        let original = sheet(&s, true);
        let unpadded = s.doc.cut_contours();
        s.doc.checkpoint();
        spec.padding.mm = 2.;
        s.doc.shapes[0].kind = Kind::Trace(spec);
        let paths = s.doc.cut_contours();
        assert_eq!(doc::bounds(&paths), Some(((38., 38.), (62., 62.))));
        assert_eq!(s.job_contours(Job::Design), paths);
        assert_eq!(sheet(&s, false), ink);
        assert_ne!(sheet(&s, true), original);
        s.doc.shapes[0].output = doc::Output::Skip;
        assert!(s.job_contours(Job::Design).is_empty());
        s.doc.undo();
        assert_eq!(s.doc.cut_contours(), unpadded);
        s.doc.redo();
        s.doc.shapes[0].output = doc::Output::Cut;
        assert_eq!(s.doc.cut_contours(), paths);
    }

    #[test]
    fn padding_is_included_in_mat_and_registration_limits() {
        let mut s = with_rectangle();
        let image = craft::trace::Raster::from_fn(20, 20, |_, _| [0, 0, 0, 255]);
        let mut spec = trace::TraceSpec::new("edge".into(), &image, TraceMode::Lines);
        spec.padding.mm = 2.;
        s.doc.shapes[0].kind = Kind::Trace(spec);
        s.doc.shapes[0].x = 1.;
        assert!(s.path_problem(&s.job_contours(Job::Design)).unwrap().contains("outside"));
        s.marks.enabled = true;
        s.doc.shapes[0].x = s.marks.inset_mm + 1.;
        assert!(print_sheet::check_artwork(&s.doc, &s.marks, 210., 297., false).unwrap_err().contains("edge"));
        s.doc.shapes[0].x += 2.;
        assert!(print_sheet::check_artwork(&s.doc, &s.marks, 210., 297., false).is_ok());
    }

    #[test]
    fn tracing_placed_art_follows_its_margins_flips_and_rotation_without_adding_ink() {
        let mut s = Studio::new();
        let image = craft::trace::Raster::from_fn(100, 100, |x, y| {
            if (10..40).contains(&x) && (20..60).contains(&y) { [0, 0, 0, 255] } else { [255; 4] }
        });
        let p = picture::PictureSpec::new("label".into(), image);
        let mut art = Shape::new(s.doc.next_id(), Kind::Picture(p.clone()), p.outline()).unwrap();
        (art.x, art.y, art.w, art.h) = (10., 20., 200., 100.);
        art.flip_x = true;
        art.rot = 90.;
        let expected = art.turn((160., 60.));
        s.doc.add(art);
        assert!(s.doc.cut_contours().is_empty());
        let sheet = |s: &Studio| print_sheet::sheet_pdf(&s.doc, &s.marks, 210., 297., false);
        let before = sheet(&s);
        let undo_steps = s.doc.undo_depth();
        s.run(chrome::Action::TraceSelected);
        s.finish_trace_request(None);
        assert_eq!(s.doc.undo_depth(), undo_steps);
        assert_eq!(s.doc.shapes.len(), 1);
        s.run(chrome::Action::TraceSelected);
        assert!(s.doc.cut_contours().is_empty());
        s.finish_trace_request(Some(TraceMode::Silhouettes));
        assert_eq!(s.doc.cut_contours().len(), 1);
        let traced = &s.doc.shapes[1];
        assert!(!traced.has_artwork());
        let actual = traced.center();
        assert!((expected.0 - actual.0).abs() < 2. && (expected.1 - actual.1).abs() < 2., "{actual:?}");
        assert_eq!(before, sheet(&s));
        s.doc.undo();
        assert_eq!(s.doc.shapes.len(), 1);
    }

    #[test]
    fn cut_preview_traces_six_stickers_as_one_undoable_group() {
        let mut s = Studio::new();
        let image = craft::trace::Raster::from_fn(180, 120, |x, y| {
            let dot = [30_i32, 90, 150].iter().any(|&cx| {
                [30_i32, 90].iter().any(|&cy| (x as i32 - cx).pow(2) + (y as i32 - cy).pow(2) < 16 * 16)
            });
            if dot { [0, 0, 0, 255] } else { [255; 4] }
        });
        let picture = picture::PictureSpec::new("Six stickers".into(), image);
        let id = s.doc.next_id();
        let mut art = Shape::new(id, Kind::Picture(picture.clone()), picture.outline()).unwrap();
        (art.x, art.y, art.w, art.h) = (30., 30., 120., 80.);
        s.doc.add(art);
        s.set_preview(true);
        s.view.zoom_by(1.25);
        let zoom = s.view.zoom();
        let undo_depth = s.doc.undo_depth();
        s.cut_filter = CutFilter::Choose(doc::Channel::Fill);
        assert!(s.preview_trace_targets().is_empty());
        s.cut_filter = CutFilter::One(doc::Channel::Fill, Some([9, 9, 9]));
        assert!(s.preview_trace_targets().is_empty());
        s.cut_filter = CutFilter::All;
        assert_eq!(s.preview_trace_targets(), [(id, "Six stickers".into())]);

        let request = Some(TraceSource::FromPreview(id));
        s.trace_request = request;
        s.finish_trace_request(None);
        assert_eq!(s.doc.undo_depth(), undo_depth);
        assert_eq!(s.doc.shapes.len(), 1);
        assert_eq!(s.trace_refocus.take(), Some(id));

        let (w, h) = s.paper.area();
        let ink = print_sheet::sheet_pdf(&s.doc, &s.marks, w, h, false);
        s.trace_request = request;
        s.finish_trace_request(Some(TraceMode::Silhouettes));
        assert!(s.preview && s.view.zoom() == zoom);
        assert_eq!(s.doc.undo_depth(), undo_depth + 1);
        assert_eq!(s.doc.units().len(), 1);
        assert_eq!(s.doc.selected.len(), 2);
        assert_eq!(s.doc.cut_contours().len(), 6);
        assert_eq!(print_sheet::sheet_pdf(&s.doc, &s.marks, w, h, false), ink);
        assert!(s.preview_trace_targets().is_empty());

        s.doc.undo();
        assert_eq!(s.doc.selected, [id]);
        assert!(s.doc.cut_contours().is_empty() && s.doc.shapes[0].group.is_empty());
        s.doc.redo();
        assert_eq!(s.doc.cut_contours().len(), 6);
        s.doc.shapes[1].output = doc::Output::Skip;
        assert!(s.preview_trace_targets().is_empty());
        s.doc.shapes[1].output = doc::Output::Cut;
        s.doc.nudge((12., 8.));
        s.doc.rotate_selected(90.);
        let paths = s.doc.cut_contours();
        let artwork = s.doc.shapes[0].world_bounds();
        let file = tempfile::NamedTempFile::new().unwrap();
        project::write(file.path(), &s.doc, s.paper, s.marks, false).unwrap();
        let (mut saved, ..) = project::read(file.path()).unwrap();
        assert_eq!(saved.cut_contours(), paths);
        assert_eq!(saved.shapes[0].world_bounds(), artwork);
        let (lo, hi) = doc::bounds(&paths).unwrap();
        assert!(lo.0 > artwork.0.0 && lo.1 > artwork.0.1 && hi.0 < artwork.1.0 && hi.1 < artwork.1.1);
        saved.select_unit(id, false);
        assert_eq!(saved.units().len(), 1);
        assert_eq!(saved.selected.len(), 2);
        assert!(saved.ungroup_selected());
        assert_eq!(saved.cut_contours(), paths);
        assert_eq!(saved.units().len(), 2);
    }

    #[test]
    fn a_skipped_trace_only_hides_the_shortcut_for_its_own_placement() {
        let mut s = Studio::new();
        let image = craft::trace::Raster::from_fn(50, 50, |x, y| {
            if (10..40).contains(&x) && (10..40).contains(&y) { [0, 0, 0, 255] } else { [255; 4] }
        });
        let picture = picture::PictureSpec::new("Repeat.png".into(), image);
        let first = s.doc.next_id();
        let mut art = Shape::new(first, Kind::Picture(picture.clone()), picture.outline()).unwrap();
        s.doc.add(art.clone());
        let second = s.doc.next_id();
        art.id = second;
        art.x += 60.;
        s.doc.add(art);
        s.set_preview(true);
        s.trace_picture(first, TraceMode::Silhouettes);
        assert!(s.preview_trace_targets().is_empty());
        assert!(matches!(s.doc.shapes[1].kind, Kind::Trace(_)));
        s.doc.shapes[1].output = doc::Output::Skip;
        assert_eq!(s.preview_trace_targets(), [(second, "Repeat.png".into())]);
        s.trace_request = Some(TraceSource::FromPreview(second));
        s.finish_trace_request(Some(TraceMode::Silhouettes));
        assert_ne!(s.doc.shapes[0].group, s.doc.shapes[2].group);
        assert_eq!(s.doc.cut_contours().len(), 1);
    }

    #[test]
    fn open_lines_with_only_a_fill_do_not_print_blank_pages() {
        let mut line = Shape::drawn(1, Kind::Line, 0., 0., 50., 50.);
        line.fill = line.line.take();
        assert!(!line.has_artwork());
        let mut s = with_rectangle();
        s.doc.shapes[0].x = 211.;
        s.run(chrome::Action::Print);
        assert!(s.print_job.is_none());
        assert!(s.note.contains("on the page"));
        assert_eq!(s.sheet_problem.as_ref(), Some(&s.note));
    }

    #[test]
    fn overlapping_artwork_is_reported_before_the_save_dialog() {
        let mut s = with_rectangle();
        s.marks.enabled = true;
        s.doc.shapes[0].x = 0.0;
        s.run(chrome::Action::SaveSheet);
        assert!(s.ask.is_none());
        assert!(s.note.contains(&s.doc.shapes[0].name()));
        assert_eq!(s.sheet_problem.as_ref(), Some(&s.note));
        #[cfg(not(target_os = "macos"))]
        {
            s.doc.shapes.clear();
            s.run(chrome::Action::SaveSheet);
            assert!(matches!(s.ask, Some(Ask::SaveSheet)));
        }
    }

    #[test]
    fn a_hidden_confirmation_rechecks_the_current_mat_before_sending() {
        let mut s = with_rectangle();
        s.machine_mut().conn = Conn::On { model: String::new(), holders: vec![2] };
        s.machine_mut().status = Some(Status::Ready);
        s.machine_mut().setup.mat = JobMat::M12x24;
        s.doc.shapes[0].y = 400.0;
        assert!(s.blocked(Job::Design).is_none());
        s.machine_mut().setup.mat = JobMat::M12x12;
        s.start(Job::Design);
        assert!(!s.cutting);
        assert_eq!(s.note, "Part of the design is outside the cut area.");
    }
}

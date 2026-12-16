//! A design and cut studio for the CAMEO 5 Alpha. Craft owns the window,
//! dock and canvas. Machine access goes through the cameo5a core.

mod canvas;
mod chrome;
mod clipboard;
mod doc;
mod inspector;
mod machine;
mod arrange;
mod ops;
mod picture;
mod regmarks;
mod print_sheet;
mod replicate;
mod text;
mod trace;

use cameo5a::job::{Mat as JobMat, Settings};
use cameo5a::protocol::Status;
use canvas::{Mat, Tool, View};
use craft::behavior::IconId;
use craft::behavior::dock::{Column, DockEdge, Group, Layout, Node, Permissions, SplitSize, Workspace};
use craft::behavior::flow::Axis;
use craft::behavior::placement::Defaults;
use craft::dialogs::{Answer, Dialogs, FileDialog, Wake};
use craft::egui::{self, Ui};
use craft::theme::Variant;
use craft::theme::variant::Tone;
use craft::ui::buttons::Button;
use craft::ui::choice::Switch;
use craft::ui::contract::CommandSet as _;
use craft::ui::contract::Entry;
use craft::ui::contract::{Bind, BodyCx, Props as _, Scroll, Show as _, ShowContainer as _, Sizing, Tracked};
use craft::ui::display::{Progress, Text};
use craft::ui::docking::{DockConfig, DockGrid, DockHeights, DockPanels, DockSizes, GroupAt, PanelSpec, PanelSpecs};
use craft::ui::form::{Field, SliderField};
use craft::ui::layout_components::{Row, Stack};
use craft::ui::notices::Notice;
use craft::ui::patterns::dock::DockArea;
use craft::ui::pickers::{ComboBox, Select};
use craft::ui::rails::{LastUsed, RailTool, ToolRail, ToolSlot};
use craft::ui::runtime::commands::EditCommands;
use craft::ui::runtime::env::{RootEnv, WindowKey};
use craft::ui::runtime::frame::{FrameInput, FrameOutput};
use craft::ui::sections::Section;
use craft::ui::shell::app::{AppSpec, ShellApp};
use craft::ui::shell::{AppShell, Slot, SlotSize};
use craft::ui::text::TextField;
use doc::{Doc, Kind, Shape};
use machine::{Cmd, Event, Link};
use std::path::PathBuf;
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, craft::ui::contract::PlainData)]
enum Panel {
    Tools,
    Canvas,
    Objects,
    Design,
    Replicate,
    Mat,
    Send,
}

#[derive(Clone, Copy, Debug, PartialEq, craft::ui::contract::PlainData)]
struct Specs {
    row: f32,
}

impl PanelSpecs<Panel> for Specs {
    fn spec(&self, p: &Panel) -> PanelSpec {
        let (name, glyph) = match p {
            Panel::Tools => ("Tools", "move"),
            Panel::Canvas => ("Cutting mat", "grid"),
            Panel::Objects => ("Objects", "layers"),
            Panel::Design => ("Design", "settings"),
            Panel::Replicate => ("Replicate", "copy"),
            Panel::Mat => ("Mat", "ruler"),
            Panel::Send => ("Send", "scissors"),
        };
        let spec = PanelSpec::new(name).icon(icon(glyph).into());
        match p {
            Panel::Canvas => spec.canvas(),
            Panel::Tools => spec.grid(DockGrid::rail(Tool::ALL.len())),
            Panel::Objects => spec.footer().heights(DockHeights::new(self.row * 5.0).compact(self.row * 3.0)),
            _ => spec,
        }
    }

    fn permissions(&self, p: &Panel) -> Permissions {
        match p {
            Panel::Canvas => Permissions::PROTECTED,
            Panel::Tools => Permissions::ALL.collapses(false).shares_column(false),
            _ => Permissions::ALL,
        }
    }
}

fn workspace(sizes: &DockSizes) -> Arc<Workspace<Panel>> {
    let tools = Column::new(vec![Group::new(vec![Panel::Tools], 0)]).with_steps(2);
    let side = Column::new(vec![Group::new(vec![Panel::Objects], 0), Group::new(vec![Panel::Design, Panel::Replicate, Panel::Mat, Panel::Send], 0)])
        .with_width(sizes.column);
    let centre = Node::split(
        Axis::X,
        SplitSize::FixedSecond(sizes.column),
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
    OpenSvg,
    TraceImage,
    PlacePicture,
    SaveSheet,
}

struct Studio {
    env: RootEnv,
    dock: Option<Arc<Workspace<Panel>>>,
    slots: Tracked<Vec<ToolSlot<Tool>>>,
    last_used: Tracked<LastUsed<Tool>>,
    command: String,
    ask: Option<Ask>,
    specs: Tracked<Specs>,
    doc: Doc,
    view: View,
    tool: Tool,
    mat: JobMat,
    // cut settings, as f64 for the slider fields
    material: usize,
    depth: f64,
    force: f64,
    speed: f64,
    accel: f64,
    passes: f64,
    overlap: bool,
    offset_mm: f64,
    offset_round: bool,
    link: Option<Link>,
    conn: Conn,
    status: Option<Status>,
    cutting: bool,
    paused: bool,
    progress: Option<(usize, usize)>,
    confirm: Option<Job>,
    note: String,
    dialogs: Option<Dialogs<Ask>>,
    /// `--connect`: connect to the cutter on the first frame
    auto_connect: bool,
    /// The installed font families, for the text font picker (filled on first use).
    font_entries: Vec<Entry<String>>,
    /// Files named on the command line, opened on the first frame.
    open_args: Vec<PathBuf>,
    clipboard: clipboard::Clipboard,
    /// The Design tab's page, kept across selection changes.
    page: inspector::Page,
    align_to_page: bool,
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
    /// Registration marks for print and cut (printed with the sheet).
    marks: regmarks::RegMarks,
    marks_in_inches: bool,
    /// Print the cut lines on the sheet too (off: artwork and marks only).
    print_cut_lines: bool,
    /// Style page: the colour channel, the hex field's last valid value, and
    /// colours typed this session (offered to the next selection)
    channel: doc::Channel,
    hex_last: craft::theme::Rgba,
    custom_colors: Vec<doc::Rgb>,
    stipple_radius: Option<f64>,
}

/// A cut the user is about to confirm.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Job {
    Design,
    Test,
}

impl Studio {
    fn new() -> Studio {
        let mut doc = Doc::default();
        // a first design to cut: the verified test square with a circle
        let a = doc.next_id();
        doc.shapes.push(Shape::drawn(a, Kind::Rect, 10.0, 10.0, 50.0, 50.0));
        let b = doc.next_id();
        doc.shapes.push(Shape::drawn(b, Kind::Ellipse, 25.0, 25.0, 20.0, 20.0));
        let m = MATERIALS[0];
        Studio {
            env: chrome::appearance(craft::theme::Mode::Dark),
            dock: None,
            slots: Tracked::new(slots()),
            last_used: Tracked::new(LastUsed::default()),
            command: String::new(),
            ask: None,
            specs: Tracked::new(Specs { row: 0.0 }),
            doc,
            view: View::default(),
            tool: Tool::Select,
            mat: JobMat::M12x12,
            material: 0,
            depth: m.depth as f64,
            force: m.force as f64,
            speed: m.speed as f64,
            accel: 3.0,
            passes: m.passes as f64,
            overlap: true,
            offset_mm: 2.0,
            offset_round: true,
            link: None,
            conn: Conn::Off,
            status: None,
            cutting: false,
            paused: false,
            progress: None,
            confirm: None,
            note: "Not connected".into(),
            dialogs: None,
            auto_connect: std::env::args().any(|a| a == "--connect"),
            font_entries: {
                text::warm_up();
                vec![]
            },
            open_args: std::env::args_os().skip(1).filter(|a| !a.to_string_lossy().starts_with("--")).map(PathBuf::from).collect(),
            clipboard: clipboard::Clipboard::default(),
            page: inspector::Page::default(),
            align_to_page: false,
            lock_ratio: true,
            expanded: Default::default(),
            rep: Default::default(),
            rep_key: None,
            rep_added: 0,
            rep_ghosts: vec![],
            rep_seen: false,
            stipple_spacing: Some(3.0),
            stipple_radius: Some(0.5),
            marks: regmarks::RegMarks::default(),
            marks_in_inches: false,
            print_cut_lines: false,
            channel: doc::Channel::Fill,
            hex_last: craft::theme::Rgba([0x2F, 0x6B, 0xDF, 255]),
            custom_colors: vec![],
        }
    }

    fn mat_area(&self) -> (f64, f64) {
        self.mat.area_mm()
    }

    fn settings(&self) -> Settings {
        Settings {
            mat: self.mat,
            speed: self.speed.round() as u8,
            force: self.force.round() as u8,
            accel: self.accel.round() as u8,
            offset: 18,
            depth: self.depth.round() as u8,
            overlap: if self.overlap { 1.0 } else { 0.0 },
        }
    }

    fn job_contours(&self, job: Job) -> Vec<doc::Contour> {
        let once = match job {
            Job::Design => self.doc.cut_contours(),
            Job::Test => test_cut(),
        };
        let n = if job == Job::Test { 1 } else { self.passes.round().max(1.0) as usize };
        (0..n).flat_map(|_| once.clone()).collect()
    }

    /// Why a cut can't start now, if it can't.
    fn blocked(&self, job: Job) -> Option<String> {
        let Conn::On { holders, .. } = &self.conn else { return Some("Connect to the machine first.".into()) };
        if holders.first() != Some(&2) {
            return Some("Put the AutoBlade in holder 1.".into());
        }
        match self.status {
            Some(Status::Ready) => {}
            Some(Status::NoMat) => return Some("Load the mat on the machine.".into()),
            Some(s) => return Some(format!("The machine isn't ready ({s:?}).")),
            None => return Some("Reading the machine's status…".into()),
        }
        if job == Job::Design && self.doc.shapes.iter().any(|x| x.output == doc::Output::Sketch) {
            return Some("Sketching with a pen isn't supported yet. Set sketch shapes to Cut or Skip.".into());
        }
        let cs = self.job_contours(job);
        if cs.is_empty() {
            return Some("Nothing to cut: every shape is set to Skip.".into());
        }
        let (w, h) = self.mat_area();
        let margin = if self.overlap { 1.0 } else { 0.0 };
        let out = cs.iter().flatten().any(|&(x, y)| x < margin || y < margin || x > w - margin || y > h - margin);
        out.then(|| "Part of the design is outside the cut area.".into())
    }

    fn start(&mut self, job: Job) {
        // The Send tab may have been hidden while the mat, design or connection changed.
        if let Some(reason) = self.blocked(job) {
            self.note = reason;
            return;
        }
        let Some(link) = &self.link else { return };
        self.cutting = true;
        self.paused = false;
        self.progress = None;
        self.note = if job == Job::Test { "Test cut…".into() } else { "Cutting…".into() };
        link.send(Cmd::Cut { contours: self.job_contours(job), settings: self.settings() });
    }

    fn events(&mut self) {
        let Some(link) = &mut self.link else { return };
        for e in link.drain() {
            match e {
                Event::Connecting => {
                    self.conn = Conn::Connecting;
                    self.note = "Looking for the CAMEO…".into();
                }
                Event::Connected { model, holders, .. } => {
                    self.note = format!("Connected to {model}");
                    self.conn = Conn::On { model, holders };
                }
                Event::Disconnected(why) => {
                    self.conn = Conn::Off;
                    self.confirm = None;
                    self.status = None;
                    self.cutting = false;
                    self.note = why.unwrap_or_else(|| "Disconnected".into());
                }
                Event::Status(s) => self.status = Some(s),
                Event::Progress { done, total } => self.progress = Some((done, total)),
                Event::Paused(p) => {
                    self.paused = p;
                    self.note = if p { "Paused on the machine — resume there, or Stop".into() } else { "Cutting…".into() };
                }
                Event::JobDone(r) => {
                    self.cutting = false;
                    self.paused = false;
                    self.note = match r {
                        Ok(()) => "Cut finished".into(),
                        Err(e) => e,
                    };
                }
                Event::Note(n) => self.note = n,
            }
        }
    }

    /// A dropped or named file: SVG opens as cut lines, PDF is placed for
    /// printing, other pictures are traced.
    fn open_any(&mut self, p: PathBuf) {
        let ext = p.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
        match ext.as_str() {
            "svg" => self.open_svg(p),
            "pdf" => self.place_picture(p),
            _ => self.trace_image(p),
        }
    }

    /// Choose a clear strip between the marks for newly placed artwork.
    fn placement_area(&self, size: doc::Pt) -> (doc::Pt, doc::Pt) {
        let (w, h) = self.mat_area();
        match self.marks.guides((w, h)) {
            Some(guides) => guides.placement_area(size),
            None => ((10.0, 10.0), (w - 10.0, h - 10.0)),
        }
    }

    /// Places an image, or each page of a PDF, on the mat for printing.
    fn place_picture(&mut self, path: PathBuf) {
        let is_pdf = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf"));
        let placed = if is_pdf { picture::load_pdf(&path) } else { picture::load_image(&path).map(|p| vec![p]) };
        let placed = match placed {
            Ok(p) => p,
            Err(e) => {
                self.note = format!("Couldn't open {}: {e:#}", path.display());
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
            (s.x, s.y) = (x0 + offset, y0 + offset);
            if self.marks.enabled {
                s.x = s.x.min(x1 - s.w);
                s.y = s.y.min(y1 - s.h);
            }
            s.output = doc::Output::Skip;
            ids.push(s.id);
            self.doc.shapes.push(s);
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
        let (w, h) = self.mat_area();
        self.note = match print_sheet::write_pdf_opts(&self.doc, &self.marks, w, h, &path, self.print_cut_lines) {
            Ok(()) => format!("Saved the print sheet to {}", path.display()),
            Err(e) => format!("Couldn't save the print sheet: {e}"),
        };
    }

    fn open_svg(&mut self, path: PathBuf) {
        match cameo5a::svg::load(&path, 0.05, (0.0, 0.0)) {
            Ok(cs) if !cs.is_empty() => {
                let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                let id = self.doc.next_id();
                if let Some(mut s) = Shape::new(id, Kind::Imported(name.clone()), cs) {
                    // land it at the top-left of the mat, inside the margin
                    (s.x, s.y) = self.placement_area((s.w, s.h)).0;
                    self.doc.add(s);
                    self.note = format!("Opened {name}");
                }
            }
            Ok(_) => self.note = "That SVG has no paths to cut".into(),
            Err(e) => self.note = format!("Couldn't open the SVG: {e:#}"),
        }
    }

    /// Traces a picture into a new shape, 100 mm on its longest side.
    fn trace_image(&mut self, path: PathBuf) {
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let picture = match std::fs::read(&path).map_err(anyhow::Error::from).and_then(|b| trace::load(&b)) {
            Ok(r) => r,
            Err(e) => {
                self.note = format!("Couldn't open {name}: {e:#}");
                return;
            }
        };
        let (pw, ph) = (picture.width as f64, picture.height as f64);
        let spec = trace::TraceSpec::new(name.clone(), picture);
        match trace::outline(&spec) {
            Ok(cs) => {
                let id = self.doc.next_id();
                if let Some(mut s) = Shape::new(id, Kind::Trace(spec), cs) {
                    // pixels → mm: the picture's longest side becomes 100 mm
                    let k = 100.0 / pw.max(ph).max(1.0);
                    (s.w, s.h) = (s.w * k, s.h * k);
                    (s.x, s.y) = self.placement_area((s.w, s.h)).0;
                    self.doc.add(s);
                    self.note = format!("Traced {name}. Adjust it in the Design panel.");
                }
            }
            Err(e) => self.note = format!("Couldn't trace {name}: {e:#}"),
        }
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
            Panel::Design => inspector::design_panel(ui, s),
            Panel::Objects => inspector::objects_panel(ui, s),
            Panel::Replicate => inspector::replicate_panel(ui, s),
            Panel::Send => send_panel(ui, s),
            Panel::Mat => mat_panel(ui, s),
            Panel::Canvas | Panel::Tools => {}
        });
    }

    fn footer(&mut self, p: &Panel, ui: &mut Ui, _: &mut BodyCx<'_>) {
        if *p == Panel::Objects {
            inspector::objects_footer(ui, self.0);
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
                        s.tool = tool;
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
        let area = s.mat_area();
        let mat = Mat { area, guides: s.marks.guides(area) };
        s.view.show(ui, rect, &mut s.doc, &mat, &mut s.tool);
        if let Some(e) = s.view.error.take() {
            s.note = e;
        }
        if s.view.new_text.take().is_some() {
            s.note = "Edit the text in the Design panel.".into();
        }
        Some(rect.height())
    }
}

fn icon(name: &'static str) -> IconId {
    IconId::new(name)
}

fn machine_panel(ui: &mut Ui, s: &mut Studio) {
    match s.conn.clone() {
        Conn::Off => {
            Text::new("Not connected").show(ui);
            if Button::new("Connect").variant(Variant::PRIMARY).show(ui).clicked() {
                let ctx = ui.ctx().clone();
                s.link.get_or_insert_with(|| Link::spawn(ctx)).send(Cmd::Connect);
                s.conn = Conn::Connecting;
            }
        }
        Conn::Connecting => {
            Text::new("Looking for the CAMEO…").show(ui);
        }
        Conn::On { model, holders } => {
            Text::new(model).show(ui);
            Text::new(format!("Holder 1: {}", machine::holder_name(&holders))).show(ui);
            let (txt, tone) = status_words(s.status);
            Notice::new(tone, txt).show(ui);
            ui.add_enabled_ui(!s.cutting, |ui| {
                if Button::new("Disconnect").show(ui).clicked()
                    && let Some(l) = &s.link
                {
                    l.send(Cmd::Disconnect);
                }
            });
        }
    }
}

fn status_words(st: Option<Status>) -> (String, Tone) {
    match st {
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

/// The settings of a traced picture.
fn trace_fields(ui: &mut Ui, s: &mut Studio, spec: &trace::TraceSpec, edited: &mut Shape) {
    let mut t = spec.clone();
    let mut threshold = t.threshold as f64;
    SliderField::new("Threshold", Bind::bound(&mut threshold), 1.0..=254.0).step(1.0).show(ui);
    t.threshold = threshold.round() as u8;
    let mut noise = t.noise as f64;
    SliderField::new("Ignore specks (px)", Bind::bound(&mut noise), 0.0..=500.0).step(5.0).show(ui);
    t.noise = noise.round() as u32;
    SliderField::new("Smoothness", Bind::bound(&mut t.smooth), 0.0..=100.0).step(5.0).show(ui);
    Switch::new(Bind::bound(&mut t.invert)).label("Cut around the light parts").show(ui);
    if t != *spec {
        match trace::outline(&t) {
            Ok(cs) => {
                edited.rebase(cs);
            }
            Err(e) => s.note = format!("{e:#}"),
        }
        edited.kind = Kind::Trace(t);
    }
}

/// The text of a text shape: what it says, the font, style and size.
fn text_fields(ui: &mut Ui, s: &mut Studio, spec: &text::TextSpec, edited: &mut Shape) {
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
    let names = text::styles(&t.family);
    if !names.contains(&t.style) {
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
    if t != *spec {
        match text::outline(&t) {
            Ok(cs) => {
                edited.rebase(cs);
            }
            Err(e) => s.note = format!("{e:#}"),
        }
        edited.kind = Kind::Text(t);
    }
}

fn send_panel(ui: &mut Ui, s: &mut Studio) {
    Section::fixed("Machine").show(ui, |ui, _| machine_panel(ui, s));
    Section::fixed("Material").show(ui, |ui, _| cut_settings(ui, s));
    Section::fixed("Cut").show(ui, |ui, _| cut_controls(ui, s));
}

fn cut_settings(ui: &mut Ui, s: &mut Studio) {
    let entries: Vec<Entry<usize>> = MATERIALS.iter().enumerate().map(|(i, m)| Entry::new(i, m.name)).collect();
    let before = s.material;
    ui.add_enabled_ui(!s.cutting, |ui| {
        Select::new("Material", Bind::bound(&mut s.material), &entries).sizing(Sizing::FillWidth).show(ui);
        if s.material != before {
            let m = MATERIALS[s.material];
            (s.depth, s.force, s.speed, s.passes) = (m.depth as f64, m.force as f64, m.speed as f64, m.passes as f64);
        }
        let snapshot = (s.depth, s.force, s.speed, s.passes);
        SliderField::new("Blade depth", Bind::bound(&mut s.depth), 0.0..=10.0).step(1.0).show(ui);
        SliderField::new("Force", Bind::bound(&mut s.force), 1.0..=40.0).step(1.0).show(ui);
        SliderField::new("Speed", Bind::bound(&mut s.speed), 1.0..=30.0).step(1.0).show(ui);
        SliderField::new("Passes", Bind::bound(&mut s.passes), 1.0..=5.0).step(1.0).show(ui);
        Section::new("More").initially_open(false).show(ui, |ui, _| {
            SliderField::new("Acceleration", Bind::bound(&mut s.accel), 1.0..=10.0).step(1.0).show(ui);
            Switch::new(Bind::bound(&mut s.overlap)).label("Overlap closed shapes by 1 mm").show(ui);
        });
        if snapshot != (s.depth, s.force, s.speed, s.passes) {
            s.material = MATERIALS.len() - 1; // edited by hand: Custom
        }
    });
}

fn cut_controls(ui: &mut Ui, s: &mut Studio) {
    if s.cutting {
        let (done, total) = s.progress.unwrap_or((0, 1));
        Progress::new(done as f32 / total.max(1) as f32).show(ui);
        if s.paused {
            Notice::new(Tone::Warn, "Paused on the machine. Resume there, or press Stop.").show(ui);
        }
    } else if let Some(job) = s.confirm {
        let what = if job == Job::Test {
            "a test cut (10 mm square)".to_string()
        } else {
            format!("{} shapes", s.doc.shapes.iter().filter(|x| x.output == doc::Output::Cut).count())
        };
        Notice::new(Tone::Info, format!("Cut {what}? Check that the mat with your material is loaded.")).show(ui);
        Row::new().wrap(true).show(ui, |ui, _| {
            if Button::new("Cut now").variant(Variant::PRIMARY).show(ui).clicked() {
                s.confirm = None;
                s.start(job);
            }
            if Button::new("Cancel").show(ui).clicked() {
                s.confirm = None;
            }
        });
    } else {
        let why = s.blocked(Job::Design);
        if let Some(w) = &why {
            Text::new(w.clone()).show(ui);
        }
        Row::new().wrap(true).show(ui, |ui, _| {
            if Button::new("Send to machine").variant(Variant::PRIMARY).enabled(why.is_none()).show(ui).clicked() {
                s.confirm = Some(Job::Design);
            }
            if Button::new("Test cut").enabled(s.blocked(Job::Test).is_none()).show(ui).clicked() {
                s.confirm = Some(Job::Test);
            }
        });
    }
    stop_button(ui, s);
}

fn stop_button(ui: &mut Ui, s: &mut Studio) {
    let stoppable = matches!(s.conn, Conn::On { .. });
    if Button::new("Stop").variant(Variant::DANGER).enabled(stoppable).show(ui).clicked()
        && let Some(l) = &s.link
    {
        l.stop(s.cutting);
        s.note = "Stopping…".into();
    }
}

fn mat_panel(ui: &mut Ui, s: &mut Studio) {
    let entries = [Entry::new(JobMat::M12x12, "12 × 12 in mat"), Entry::new(JobMat::M12x24, "12 × 24 in mat")];
    let before = s.mat;
    ui.add_enabled_ui(!s.cutting, |ui| {
        Select::new("Mat", Bind::bound(&mut s.mat), &entries).sizing(Sizing::FillWidth).show(ui);
    });
    if s.mat != before {
        s.view.refit();
    }
    let (w, h) = s.mat_area();
    Text::new(format!("Cut area {w:.1} × {h:.1} mm")).show(ui);
    Switch::new(Bind::bound(&mut s.view.show_grid)).label("Show grid").show(ui);
    let mut snap = s.view.snap > 0.0;
    Switch::new(Bind::bound(&mut snap)).label("Snap to 1 mm").show(ui);
    s.view.snap = if snap { 1.0 } else { 0.0 };
    let mut sides = s.view.sides as f64;
    SliderField::new("Polygon and star points", Bind::bound(&mut sides), 3.0..=12.0).step(1.0).show(ui);
    s.view.sides = sides.round() as u32;
    Section::fixed("Registration marks").show(ui, |ui, _| inspector::marks_section(ui, s));
}

impl ShellApp for Studio {
    fn frame_input(&mut self) -> FrameInput {
        FrameInput::new(self.env.clone())
    }

    /// Dispatch shortcuts, menu items and toolbar commands once, after Craft routes field edits.
    fn output(&mut self, output: FrameOutput) {
        for fired in output.fired {
            if std::env::var_os("CAMEO_DEBUG_KEYS").is_some() {
                eprintln!("fired {:?}", fired.command);
            }
            if fired.phase == craft::ui::runtime::commands::FirePhase::Release {
                continue;
            }
            if let Some(t) = Tool::from_ref(&fired.command) {
                self.tool = t;
            } else if let Some(action) = chrome::Action::from_ref(&fired.command) {
                self.run(action);
            }
            match EditCommands::from_ref(&fired.command) {
                Some(EditCommands::Undo) => self.doc.undo(),
                Some(EditCommands::Redo) => self.doc.redo(),
                Some(EditCommands::SelectAll) => self.doc.select_all(),
                Some(EditCommands::Delete) => self.doc.delete_selected(),
                Some(c @ (EditCommands::Cut | EditCommands::Copy | EditCommands::Paste)) => self.clip(c),
                _ => {}
            }
        }
    }

    fn ui(&mut self, ui: &mut Ui) {
        self.events();
        let ctx = ui.ctx().clone();
        if !self.open_args.is_empty() {
            for p in std::mem::take(&mut self.open_args) {
                self.open_any(p);
            }
        }
        if std::mem::take(&mut self.auto_connect) {
            self.conn = Conn::Connecting;
            self.link.get_or_insert_with(|| Link::spawn(ctx.clone())).send(Cmd::Connect);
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
        if let Some(ask) = self.ask.take() {
            let dialog = match ask {
                Ask::OpenSvg => FileDialog::open().title("Open SVG").filter("SVG", &["svg"]),
                Ask::TraceImage => FileDialog::open()
                    .title("Trace an image")
                    .filter("Images", &["png", "jpg", "jpeg", "gif", "webp", "bmp", "tif", "tiff"]),
                Ask::PlacePicture => FileDialog::open()
                    .title("Place a picture or PDF for printing")
                    .filter("Pictures and PDFs", &["pdf", "png", "jpg", "jpeg", "gif", "webp", "bmp", "tif", "tiff"]),
                Ask::SaveSheet => FileDialog::save().title("Save the print sheet as PDF").filter("PDF", &["pdf"]).file_name("print-sheet.pdf"),
            };
            self.dialogs(&ctx).ask(dialog, ask);
        }
        // files dropped on the window open as designs
        let dropped: Vec<PathBuf> =
            ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).filter(|p| !p.as_os_str().is_empty()).collect());
        for p in dropped {
            self.open_any(p);
        }

        self.rep_seen = false;
        AppShell::new(WindowKey::main())
            .title_bar(|_| None, |ui, _, s: &mut Studio| chrome::title_bar(ui, s))
            .options_bar(true, |_| None, |ui, _, s| chrome::options_bar(ui, s))
            .status(true, |_| None, |ui, _, s| chrome::status_bar(ui, s))
            .bottom(Slot::new("command").label("Command line").size(SlotSize::OptionsBar), |_| None, |ui, _, s| chrome::command_bar(ui, s))
            .body_label("Design")
            .body(|ui, _, s| {
                let sizes = DockSizes::of_scope(ui);
                if s.specs.row != sizes.strip {
                    s.specs.row = sizes.strip;
                }
                let mut dock = s.dock.clone().unwrap_or_else(|| workspace(&sizes));
                let specs = s.specs.clone();
                DockArea::new("Dock", Bind::bound(&mut dock), &specs, &mut Bodies(s), DockConfig::default().native_windows(false)).show(ui);
                s.dock = Some(dock);
            })
            .show(ui, self);

        if !self.rep_seen && !self.view.ghosts.is_empty() {
            self.view.ghosts.clear();
            self.rep_key = None;
            ctx.request_repaint();
        }
        if let Some(d) = &mut self.dialogs {
            d.show_pending(None::<&winit::window::Window>);
            let answers = d.take_answers();
            for (ask, answer) in answers {
                match (ask, answer) {
                    (Ask::SaveSheet, Answer::Saved { path, .. }) => self.save_sheet(path),
                    (ask, Answer::Paths(paths)) => {
                        if let Some(p) = paths.into_iter().next() {
                            match ask {
                                Ask::OpenSvg => self.open_svg(p),
                                Ask::TraceImage => self.trace_image(p),
                                Ask::PlacePicture => self.place_picture(p),
                                Ask::SaveSheet => self.save_sheet(p),
                            }
                        }
                    }
                    (_, Answer::Unavailable(why)) => self.note = format!("File dialog unavailable: {why}"),
                    _ => {}
                }
            }
        }
        if self.cutting || matches!(self.conn, Conn::Connecting) {
            ctx.request_repaint_after(std::time::Duration::from_millis(250));
        }
    }
}

fn main() {
    let spec = AppSpec::new("br.app.playbot.cameo-craft", "Cameo Craft", Defaults::new([1360.0, 860.0], [960.0, 640.0]));
    if let Err(e) = craft::ui::shell::app::run(spec, |_| Studio::new()) {
        eprintln!("{e}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlapping_artwork_is_reported_before_the_save_dialog() {
        let mut s = Studio::new();
        s.marks.enabled = true;
        s.doc.shapes[0].x = 0.0;
        s.run(chrome::Action::SaveSheet);
        assert!(s.ask.is_none());
        assert!(s.note.contains(&s.doc.shapes[0].name()));
        s.doc.shapes.clear();
        s.run(chrome::Action::SaveSheet);
        assert!(matches!(s.ask, Some(Ask::SaveSheet)));
    }

    #[test]
    fn a_hidden_confirmation_rechecks_the_current_mat_before_sending() {
        let mut s = Studio::new();
        s.conn = Conn::On { model: String::new(), holders: vec![2] };
        s.status = Some(Status::Ready);
        s.mat = JobMat::M12x24;
        s.doc.shapes[0].y = 400.0;
        assert!(s.blocked(Job::Design).is_none());
        s.mat = JobMat::M12x12;
        s.start(Job::Design);
        assert!(!s.cutting);
        assert_eq!(s.note, "Part of the design is outside the cut area.");
    }
}

//! Cameo Craft — a Silhouette-style cut studio on the Craft framework.
//!
//! MVP: a dock with the mat canvas, a Design panel (cut settings) and a
//! Machine panel (status and Send). The layout follows the familiar cut
//! studio: settings on the left, the mat in the middle, machine and Send on
//! the right, status bar at the bottom. Machine access goes through the
//! `cameo5a` protocol crate over BLE.

#![warn(missing_docs)]

use std::sync::Arc;

use craft::behavior::dock::{Column, DockEdge, Group, Layout, Node, SplitSize, Workspace};
use craft::behavior::flow::Axis;
use craft::behavior::placement::Defaults;
use craft::behavior::dock::Permissions as DockPermissions;
use craft::ui::contract::{Bind, BodyCx, Tracked};
use craft::ui::patterns::dock::DockArea;
use craft::ui::docking::{DockConfig, GroupAt, PanelSpec, PanelSpecs};
use craft::ui::contract::SizeLimits;
use craft::ui::runtime::env::{RootEnv, WindowKey};
use craft::ui::runtime::frame::{FrameInput, FrameOutput};
use craft::ui::shell::AppShell;
use craft::ui::shell::app::{AppSpec, ShellApp};
use craft::ui::shell::embed::CloseDecision;
use egui::Ui;

mod machine;
use cameo5a::job::Mat;
use machine::{Cmd, Event, Link};

/// The window's default size, in points.
const WINDOW: [f32; 2] = [1280.0, 800.0];
const WINDOW_MIN: [f32; 2] = [960.0, 640.0];

/// The side columns' width, in points.
const SIDE_WIDTH: f32 = 260.0;

fn spec() -> AppSpec {
    AppSpec::new("br.app.playbot.cameo-craft", "Cameo Craft", Defaults::new(WINDOW, WINDOW_MIN))
}

/// The dock's panels.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, craft::ui::contract::PlainData)]
enum Panel {
    /// Cut settings: mat, speed, force, tool, depth.
    Settings,
    /// The mat canvas with the design.
    Mat,
    /// Machine status and Send.
    Machine,
}

/// One closed/open polyline on the mat, in millimetres.
type Contour = Vec<(f64, f64)>;

/// The design on the mat and the cut settings.
#[derive(Default)]
struct Doc {
    /// Design contours in mm, mat coordinates (0,0 at top-left).
    contours: Vec<Contour>,
    /// Mat size in mm: 12x12 in = 304.8.
    mat_mm: f64,
    speed: u8,
    force: u8,
    accel: u8,
    depth: u8,
}

impl Doc {
    fn default_with_design() -> Self {
        Doc { contours: demo_design(), mat_mm: 304.8, speed: 5, force: 10, accel: 3, depth: 1 }
    }
}

/// A 50 mm square with a 20 mm circle inside, the test design.
fn demo_design() -> Vec<Contour> {
    let square = [(10.0, 10.0), (60.0, 10.0), (60.0, 60.0), (10.0, 60.0), (10.0, 10.0)];
    let circle: Contour = (0..=48)
        .map(|i| {
            let t = i as f64 / 48.0 * std::f64::consts::TAU;
            let (s, c) = t.sin_cos();
            (45.0 + 10.0 * c, 45.0 + 10.0 * s)
        })
        .collect();
    vec![square.to_vec(), circle]
}

/// The app state.
struct App {
    env: RootEnv,
    doc: Doc,
    note: String,
    workspace: Arc<Workspace<Panel>>,
    specs: Tracked<Specs>,
    link: Link,
    model: Option<String>,
    holder1: Option<String>,
    status: Option<cameo5a::protocol::Status>,
    position: Option<Vec<i64>>,
    cutting: bool,
}

impl App {
    fn new() -> Self {
        // Settings | Mat | Machine: the cut-studio layout.
        let settings = Column::new(vec![Group::new(vec![Panel::Settings], 0)]).with_width(SIDE_WIDTH);
        let machine = Column::new(vec![Group::new(vec![Panel::Machine], 0)]).with_width(SIDE_WIDTH);
        let root = Node::split(Axis::X, SplitSize::FixedFirst(SIDE_WIDTH), Node::dock(DockEdge::Start, vec![settings]), Node::dock(DockEdge::End, vec![machine]));
        App {
            env: RootEnv::default(),
            doc: Doc::default_with_design(),
            note: "Not connected".into(),
            workspace: Arc::new(Workspace::new(Layout::new(Some(root), Vec::new()))),
            specs: Tracked::new(Specs),
            link: machine::link(),
            model: None,
            holder1: None,
            status: None,
            position: None,
            cutting: false,
        }
    }

    /// Applies worker events, returns whether the machine state changed.
    fn apply_events(&mut self) -> bool {
        let mut changed = false;
        for event in machine::drain(&self.link, std::time::Duration::ZERO) {
            match event {
                Event::Connected { model, holder1 } => { self.model = Some(model); self.holder1 = Some(holder1); self.note = "Connected".into(); changed = true; }
                Event::Disconnected => { self.model = None; self.holder1 = None; self.status = None; self.note = "Not connected".into(); changed = true; }
                Event::Status(s) => { self.status = Some(s); changed = true; }
                Event::Position(p) => self.position = Some(p),
                Event::Note(n) => { self.note = n; changed = true; }
                Event::Progress { done, total } => { self.note = format!("Cutting… batch {done}/{total}"); changed = true; }
                Event::JobDone(r) => {
                    self.cutting = false;
                    self.note = match r { Ok(()) => "Cut finished".into(), Err(e) => format!("Cut failed: {e}") };
                    changed = true;
                }
            }
        }
        changed
    }
}

/// The dock's panel specs.
#[derive(Clone, Copy, Debug, Default, PartialEq, craft::ui::contract::PlainData)]
struct Specs;

impl PanelSpecs<Panel> for Specs {
    fn spec(&self, panel: &Panel) -> PanelSpec {
        let spec = PanelSpec::new(match panel {
            Panel::Settings => "Cut Settings",
            Panel::Mat => "Mat",
            Panel::Machine => "Machine",
        })
        .limits(SizeLimits::default());
        match panel {
            Panel::Mat => spec.canvas(),
            _ => spec,
        }
    }

    fn permissions(&self, panel: &Panel) -> DockPermissions {
        match panel {
            Panel::Mat => DockPermissions::PROTECTED,
            _ => DockPermissions::ALL,
        }
    }
}

/// The left panel: cut settings.
fn settings_body(ui: &mut Ui, doc: &mut Doc) {
    ui.heading("Cut Settings");
    ui.separator();
    ui.add_space(4.0);
    ui.label("Material");
    egui::ComboBox::from_label("Mat")
        .selected_text(format!("{:.0} mm mat", doc.mat_mm))
        .show_ui(ui, |ui| {
            ui.selectable_value(&mut doc.mat_mm, 304.8, "12 × 12 in (304.8 mm)");
            ui.selectable_value(&mut doc.mat_mm, 609.6, "12 × 24 in (609.6 mm)");
        });
    ui.add_space(8.0);
    ui.label("Tool");
    ui.add(egui::Slider::new(&mut doc.speed, 1..=30u8).text("Speed (cm/s)"));
    ui.add(egui::Slider::new(&mut doc.force, 1..=40u8).text("Force"));
    ui.add(egui::Slider::new(&mut doc.accel, 1..=10u8).text("Acceleration"));
    ui.add(egui::Slider::new(&mut doc.depth, 0..=10u8).text("Blade depth (0.1 mm)"));
    ui.add_space(8.0);
    let pts: usize = doc.contours.iter().map(Vec::len).sum();
    ui.label(format!("{} contours, {pts} points", doc.contours.len()));
}

/// The right panel: machine state and Send.
fn machine_body(ui: &mut Ui, app: &mut MachineView) {
    let out = machine_body_inner(ui, &MachineViewRef { model: app.model, holder1: app.holder1, status: app.status, position: app.position, note: app.note, contours: app.contours, settings: app.settings.clone(), mat: app.mat });
    *app.cmd = out;
}

fn machine_body_inner(ui: &mut Ui, app: &MachineViewRef) -> Option<Cmd> {
    ui.heading("Machine");
    ui.separator();
    match (&app.model, &app.status) {
        (Some(model), Some(status)) => {
            ui.strong(model);
            if let Some(t) = &app.holder1 { ui.label(format!("Holder 1: {t}")); }
            ui.label(format!("Status: {status:?}"));
            if let Some(p) = &app.position { ui.label(format!("Position: {:?}", p)); }
        }
        (Some(_), None) => { ui.label("Reading status…"); }
        _ => { ui.label("Not connected"); }
    }
    ui.colored_label(egui::Color32::GRAY, app.note);
    ui.add_space(8.0);
    let mut cmd = None;
    ui.horizontal(|ui| {
        if app.model.is_none() {
            if ui.button("Connect").clicked() { cmd = Some(Cmd::Connect); }
        } else if ui.button("Disconnect").clicked() { cmd = Some(Cmd::Disconnect); }
        if ui.button("Refresh").clicked() { cmd = Some(Cmd::Refresh); }
    });
    ui.add_space(8.0);
    let ready = app.model.is_some() && matches!(app.status, Some(cameo5a::protocol::Status::Ready));
    if ui.add_enabled(ready, egui::Button::new(egui::RichText::new("⬇ Send to Machine").size(14.0))).clicked() {
        cmd = Some(Cmd::Cut { contours: app.contours.to_vec(), settings: app.settings.clone(), mat: app.mat });
    }
    cmd
}

/// What the machine panel needs each frame.
struct MachineView<'a> {
    model: &'a Option<String>,
    holder1: &'a Option<String>,
    status: &'a Option<cameo5a::protocol::Status>,
    position: &'a Option<Vec<i64>>,
    note: &'a mut String,
    contours: &'a [Vec<(f64, f64)>],
    settings: cameo5a::job::Settings,
    mat: cameo5a::job::Mat,
    cmd: &'a mut Option<Cmd>,
}

/// The machine panel's read-only view for drawing.
struct MachineViewRef<'a> {
    model: &'a Option<String>,
    holder1: &'a Option<String>,
    status: &'a Option<cameo5a::protocol::Status>,
    position: &'a Option<Vec<i64>>,
    note: &'a str,
    contours: &'a [Vec<(f64, f64)>],
    settings: cameo5a::job::Settings,
    mat: cameo5a::job::Mat,
}

impl ShellApp for App {
    fn frame_input(&mut self) -> FrameInput {
        FrameInput::new(self.env.clone())
    }

    fn output(&mut self, _output: FrameOutput) {}

    fn ui(&mut self, ui: &mut Ui) {
        self.apply_events();
        if self.cutting {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(300));
        }
        let App { doc, note, workspace, specs, link, model, holder1, status, position, cutting, .. } = self;
        let contours = doc.contours.clone();
        let cutting_now = *cutting;
        let note_text = note.clone();
        let settings_job = cameo5a::job::Settings { mat: if doc.mat_mm > 400.0 { Mat::M12x24 } else { Mat::M12x12 }, speed: doc.speed, force: doc.force, accel: doc.accel, offset: 18, depth: doc.depth, overlap: 1.0 };
        let mat_job = if doc.mat_mm > 400.0 { Mat::M12x24 } else { Mat::M12x12 };
        let mut cmd: Option<Cmd> = None;
        let mut panels = PanelViews {
            doc,
            machine: MachineView { model, holder1, status, position, note, contours: &contours, settings: settings_job, mat: mat_job, cmd: &mut cmd },
        };
        AppShell::new(WindowKey::main())
            .status(true, move |_| Some(0), move |ui, _, _: &mut ()| {
                ui.horizontal(|ui| {
                    ui.label(if cutting_now { "Busy" } else { "Ready" });
                    ui.separator();
                    ui.label(note_text.as_str());
                });
            })
            .body(|ui, _, _| {
                let mut area = DockArea::new("Dock", Bind::bound(workspace), specs, &mut panels, DockConfig::default().native_windows(false));
                area.show(ui);
            })
            .show(ui, &mut ());
        if let Some(cmd) = cmd.take() {
            match cmd {
                Cmd::Connect => { *note = "Connecting…".into(); *cutting = false; }
                Cmd::Cut { .. } => { *note = "Sending…".into(); *cutting = true; }
                _ => {}
            }
            let _ = link.tx.send(cmd);
        }
    }

    fn close_requested(&mut self) -> CloseDecision {
        CloseDecision::Close
    }
}

/// Adapts the app state to the dock's per-panel bodies.
struct PanelViews<'a> {
    doc: &'a mut Doc,
    machine: MachineView<'a>,
}

impl craft::ui::docking::DockPanels<Panel> for PanelViews<'_> {
    fn body(&mut self, panel: &Panel, ui: &mut Ui, _cx: &mut BodyCx<'_>) {
        match panel {
            Panel::Settings => settings_body(ui, self.doc),
            Panel::Machine => machine_body(ui, &mut MachineView { model: self.machine.model, holder1: self.machine.holder1, status: self.machine.status, position: self.machine.position, note: self.machine.note, contours: self.machine.contours, settings: self.machine.settings.clone(), mat: self.machine.mat, cmd: &mut *self.machine.cmd }),
            Panel::Mat => mat_body(ui, self.doc),
        }
    }

    fn group_view(&mut self, panels: &[Panel], _: usize, ui: &mut Ui, at: GroupAt, _cx: &mut BodyCx<'_>) -> Option<f32> {
        let GroupAt::Show(rect) = at else { return None };
        if !panels.contains(&Panel::Mat) {
            return None;
        }
        mat_body(ui, self.doc);
        Some(rect.height())
    }
}

/// Draws the mat with the design, scaled to fit.
fn mat_body(ui: &mut Ui, doc: &Doc) {
    let (avail_w, avail_h) = ui.available_size().into();
    let margin = 40.0;
    let scale = ((avail_w.min(avail_h) - margin) / doc.mat_mm as f32).min(6.0).max(0.5);
    let mat_px = doc.mat_mm as f32 * scale;
    let (rect, _) = ui.allocate_exact_size(egui::Vec2::splat(mat_px), egui::Sense::hover());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 4.0, egui::Color32::from_rgb(38, 42, 48));
    let inches = (doc.mat_mm / 25.4).round() as i32;
    for i in 0..=inches {
        let t = (i as f64 * 25.4) as f32 * scale;
        let color = if i % 2 == 0 { egui::Color32::from_rgb(70, 76, 86) } else { egui::Color32::from_rgb(56, 61, 70) };
        painter.line_segment([egui::Pos2::new(rect.left() + t, rect.top()), egui::Pos2::new(rect.left() + t, rect.bottom())], egui::Stroke::new(1.0, color));
        painter.line_segment([egui::Pos2::new(rect.left(), rect.top() + t), egui::Pos2::new(rect.right(), rect.top() + t)], egui::Stroke::new(1.0, color));
    }
    for c in &doc.contours {
        for pair in c.windows(2) {
            let a = egui::Pos2::new(rect.left() + pair[0].0 as f32 * scale, rect.top() + pair[0].1 as f32 * scale);
            let b = egui::Pos2::new(rect.left() + pair[1].0 as f32 * scale, rect.top() + pair[1].1 as f32 * scale);
            painter.line_segment([a, b], egui::Stroke::new(1.5, egui::Color32::from_rgb(255, 90, 120)));
        }
    }
    ui.ctx().request_repaint();
}

fn main() {
    if let Err(error) = craft::ui::shell::app::run(spec(), |_| App::new()) {
        eprintln!("{error}");
        std::process::exit(1);
    }
}

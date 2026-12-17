//! Desktop app for the CAMEO 5 Alpha: open an SVG, place it on the mat,
//! pick settings, cut, stop. BLE runs on a worker thread; the UI never
//! blocks on the machine.
//!
//! `cameo5a-app [design.svg] [--demo]` — `--demo` fakes a machine (no BLE).

use cameo5a::ble::{Cancelled, Cutter, Progress};
use cameo5a::job::{self, Contour, Mat, Settings};
use cameo5a::protocol::{self, parse_numbers, tool_name, Esc, Status};
use eframe::egui::{self, Color32, Pos2, Rect, RichText, Stroke, StrokeKind, Vec2};
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::mpsc;
use std::time::Duration;

enum Cmd {
    Connect,
    Disconnect,
    Cut(job::Job, Mat),
    Stop,
}

enum Event {
    Log(String),
    Connected { model: String, holders: Vec<i64>, cancel: cameo5a::ble::Cancel },
    Disconnected,
    Status(Status),
    Progress(Progress),
    JobDone(Result<(), String>),
}

#[derive(PartialEq)]
enum Conn {
    Off,
    Connecting,
    On,
}

struct Design {
    path: PathBuf,
    raw: Vec<Contour>,
    /// Bounding box of `raw` in mm (min, max).
    bbox: ((f64, f64), (f64, f64)),
}

struct App {
    tx: tokio::sync::mpsc::UnboundedSender<Cmd>,
    rx: mpsc::Receiver<Event>,
    conn: Conn,
    model: String,
    holders: Vec<i64>,
    status: Option<Status>,
    cancel: Option<cameo5a::ble::Cancel>,
    cutting: bool,
    progress: Option<(usize, usize)>,
    paused: bool,
    confirm: bool,
    design: Option<Design>,
    settings: Settings,
    pos: (f64, f64),
    log: Vec<String>,
}

fn main() -> eframe::Result {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let demo = args.iter().any(|a| a == "--demo");
    let svg = args.iter().find(|a| !a.starts_with("--")).map(PathBuf::from);
    let opts = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("CAMEO 5 Alpha")
            .with_inner_size([1100.0, 760.0])
            .with_min_inner_size([820.0, 560.0]),
        ..Default::default()
    };
    eframe::run_native(
        "cameo5a",
        opts,
        Box::new(move |cc| {
            let (tx, cmd_rx) = tokio::sync::mpsc::unbounded_channel();
            let (ev_tx, rx) = mpsc::channel();
            let ctx = cc.egui_ctx.clone();
            std::thread::spawn(move || worker(cmd_rx, ev_tx, ctx, demo));
            let mut app = App {
                tx,
                rx,
                conn: Conn::Off,
                model: String::new(),
                holders: vec![],
                status: None,
                cancel: None,
                cutting: false,
                progress: None,
                paused: false,
                confirm: false,
                design: None,
                settings: Settings { mat: Mat::M12x12, speed: 5, force: 10, accel: 3, offset: 18, depth: 1, overlap: 1.0 },
                pos: (10.0, 10.0),
                log: vec![],
            };
            if let Some(p) = svg {
                app.open(p);
            }
            if demo {
                app.connect();
            }
            Ok(Box::new(app))
        }),
    )
}

// ---------------------------------------------------------------- worker

fn worker(mut rx: tokio::sync::mpsc::UnboundedReceiver<Cmd>, tx: mpsc::Sender<Event>, ctx: egui::Context, demo: bool) {
    let send = move |e: Event| {
        let _ = tx.send(e);
        ctx.request_repaint();
    };
    let rt = tokio::runtime::Runtime::new().expect("tokio runtime");
    rt.block_on(async move {
        let mut cutter: Option<Cutter> = None;
        let mut demo_on = false;
        let mut tick = tokio::time::interval(Duration::from_secs(2));
        loop {
            tokio::select! {
                cmd = rx.recv() => {
                    let Some(cmd) = cmd else { break };
                    match cmd {
                        Cmd::Connect if demo => {
                            demo_on = true;
                            send(Event::Connected { model: "CAMEO 5 ALPHA V1.02 (demo)".into(), holders: vec![2, 0], cancel: Default::default() });
                            send(Event::Status(Status::Ready));
                        }
                        Cmd::Connect => {
                            send(Event::Log("Looking for the CAMEO…".into()));
                            match connect().await {
                                Ok((c, model, holders)) => {
                                    send(Event::Log(format!("Connected to {model}")));
                                    send(Event::Connected { model, holders, cancel: c.cancel.clone() });
                                    cutter = Some(c);
                                    tick.reset_immediately();
                                }
                                Err(e) => {
                                    send(Event::Log(format!("Couldn't connect: {e:#}")));
                                    send(Event::Disconnected);
                                }
                            }
                        }
                        Cmd::Disconnect => {
                            if let Some(c) = cutter.take() { let _ = c.disconnect().await; }
                            demo_on = false;
                            send(Event::Disconnected);
                        }
                        Cmd::Stop => {
                            if let Some(c) = cutter.as_mut() {
                                let r = c.stop().await;
                                send(Event::Log(match r { Ok(()) => "Stop sent".into(), Err(e) => format!("Stop failed: {e:#}") }));
                            }
                        }
                        Cmd::Cut(j, mat) if demo_on => {
                            let total = protocol::pack(&j.body).map(|b| b.len()).unwrap_or(1);
                            for done in 1..=total {
                                tokio::time::sleep(Duration::from_millis(500)).await;
                                send(Event::Progress(Progress::Batch { done, total }));
                            }
                            let _ = mat;
                            send(Event::JobDone(Ok(())));
                        }
                        Cmd::Cut(j, mat) => {
                            let Some(c) = cutter.as_mut() else { send(Event::JobDone(Err("not connected".into()))); continue };
                            let s2 = send.clone();
                            let r = c.run_job(&j, mat, &mut move |p| s2(Event::Progress(p))).await;
                            send(Event::JobDone(r.map_err(|e| if e.is::<Cancelled>() { "Stopped".into() } else { format!("{e:#}") })));
                            tick.reset_immediately();
                        }
                    }
                }
                _ = tick.tick() => {
                    if let Some(c) = cutter.as_mut() {
                        match c.status().await {
                            Ok(s) => send(Event::Status(s)),
                            Err(e) => {
                                send(Event::Log(format!("Lost the machine: {e:#}")));
                                if let Some(c) = cutter.take() { let _ = c.disconnect().await; }
                                send(Event::Disconnected);
                            }
                        }
                    }
                }
            }
        }
    });
}

async fn connect() -> anyhow::Result<(Cutter, String, Vec<i64>)> {
    let mut c = Cutter::connect(None, 10, false).await?;
    let model = String::from_utf8_lossy(&c.query("FG").await?).trim_end_matches('\x03').trim().to_string();
    let holders = parse_numbers(&c.esc_query(Esc::Tool).await?);
    Ok((c, model, holders))
}

// ---------------------------------------------------------------- UI

impl App {
    fn log(&mut self, s: impl Into<String>) {
        let s = s.into();
        append_log_file(&s);
        self.log.push(s);
        if self.log.len() > 200 {
            self.log.remove(0);
        }
    }

    fn connect(&mut self) {
        self.conn = Conn::Connecting;
        let _ = self.tx.send(Cmd::Connect);
    }

    fn open(&mut self, path: PathBuf) {
        match cameo5a::svg::load(&path, 0.05, (0.0, 0.0)) {
            Ok(raw) if raw.is_empty() => self.log(format!("{}: no paths to cut", path.display())),
            Ok(raw) => {
                let pts = raw.iter().flatten();
                let (mut lo, mut hi) = ((f64::MAX, f64::MAX), (f64::MIN, f64::MIN));
                for &(x, y) in pts {
                    lo = (lo.0.min(x), lo.1.min(y));
                    hi = (hi.0.max(x), hi.1.max(y));
                }
                self.log(format!("Opened {} ({} shapes, {:.1} × {:.1} mm)", name(&path), raw.len(), hi.0 - lo.0, hi.1 - lo.1));
                self.design = Some(Design { path, raw, bbox: (lo, hi) });
            }
            Err(e) => self.log(format!("Couldn't open {}: {e:#}", path.display())),
        }
    }

    /// Design moved so its bounding box's top-left sits at `self.pos`.
    fn placed(&self) -> Vec<Contour> {
        let Some(d) = &self.design else { return vec![] };
        let (dx, dy) = (self.pos.0 - d.bbox.0 .0, self.pos.1 - d.bbox.0 .1);
        d.raw.iter().map(|c| c.iter().map(|&(x, y)| (x + dx, y + dy)).collect()).collect()
    }

    fn fits(&self) -> bool {
        let Some(d) = &self.design else { return false };
        let (w, h) = self.settings.mat.area_mm();
        let (sw, sh) = (d.bbox.1 .0 - d.bbox.0 .0, d.bbox.1 .1 - d.bbox.0 .1);
        // leave room for the overlap lead-in
        let m = self.settings.overlap;
        self.pos.0 >= m && self.pos.1 >= m && self.pos.0 + sw + m <= w && self.pos.1 + sh + m <= h
    }

    fn can_cut(&self) -> bool {
        self.conn == Conn::On && !self.cutting && self.status == Some(Status::Ready) && self.fits()
            && self.holders.first() == Some(&2)
    }

    fn start_cut(&mut self) {
        match job::build(&self.settings, &self.placed()) {
            Ok(j) => {
                self.cutting = true;
                self.progress = None;
                self.paused = false;
                if let Some(c) = &self.cancel {
                    c.store(false, Ordering::SeqCst);
                }
                self.log("Cutting…");
                let _ = self.tx.send(Cmd::Cut(j, self.settings.mat));
            }
            Err(e) => self.log(format!("Can't build the job: {e:#}")),
        }
    }

    fn stop(&mut self) {
        if self.cutting {
            if let Some(c) = &self.cancel {
                c.store(true, Ordering::SeqCst);
            }
            self.log("Stopping…");
        } else {
            let _ = self.tx.send(Cmd::Stop);
        }
    }

    fn drain_events(&mut self) {
        while let Ok(e) = self.rx.try_recv() {
            match e {
                Event::Log(s) => self.log(s),
                Event::Connected { model, holders, cancel } => {
                    self.conn = Conn::On;
                    self.model = model;
                    self.holders = holders;
                    self.cancel = Some(cancel);
                }
                Event::Disconnected => {
                    self.conn = Conn::Off;
                    self.status = None;
                    self.cutting = false;
                    self.cancel = None;
                }
                Event::Status(s) => self.status = Some(s),
                Event::Progress(Progress::Batch { done, total }) => self.progress = Some((done, total)),
                Event::Progress(Progress::ReadingMarks) => self.log("Reading registration marks…"),
                Event::Progress(Progress::MarksRead) => self.log("Registration marks found"),
                Event::Progress(Progress::Paused) => {
                    self.paused = true;
                    self.log("Paused on the machine — resume there, or press Stop");
                }
                Event::Progress(Progress::Resumed) => {
                    self.paused = false;
                    self.log("Resumed");
                }
                Event::JobDone(r) => {
                    self.cutting = false;
                    self.paused = false;
                    match r {
                        Ok(()) => self.log("Cut finished"),
                        Err(e) => self.log(e),
                    }
                }
            }
        }
    }

    fn side(&mut self, ui: &mut egui::Ui) {
        ui.add_space(8.0);
        section(ui, "Machine");
        match self.conn {
            Conn::Off => {
                if ui.button("Connect").clicked() {
                    self.connect();
                }
            }
            Conn::Connecting => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("Connecting…");
                });
            }
            Conn::On => {
                ui.label(RichText::new(&self.model).strong());
                let blade = self.holders.first().map(|&t| tool_name(t)).unwrap_or("?");
                ui.label(format!("Holder 1: {blade}"));
                if self.holders.first() != Some(&2) {
                    ui.colored_label(Color32::from_rgb(200, 120, 0), "Put the AutoBlade in holder 1");
                }
                let (txt, col) = status_label(self.status);
                ui.horizontal(|ui| {
                    ui.label("Status:");
                    ui.colored_label(col, txt);
                });
                if !self.cutting && ui.small_button("Disconnect").clicked() {
                    let _ = self.tx.send(Cmd::Disconnect);
                }
            }
        }

        ui.add_space(12.0);
        section(ui, "Design");
        ui.horizontal(|ui| {
            if ui.add_enabled(!self.cutting, egui::Button::new("Open SVG…")).clicked() {
                if let Some(p) = rfd::FileDialog::new().add_filter("SVG", &["svg"]).pick_file() {
                    self.open(p);
                }
            }
            if let Some(d) = &self.design {
                ui.label(name(&d.path));
            }
        });
        if let Some(d) = &self.design {
            let (w, h) = (d.bbox.1 .0 - d.bbox.0 .0, d.bbox.1 .1 - d.bbox.0 .1);
            ui.label(format!("{} shapes · {w:.1} × {h:.1} mm", d.raw.len()));
            ui.add_enabled_ui(!self.cutting, |ui| {
                egui::Grid::new("pos").num_columns(2).show(ui, |ui| {
                    ui.label("From left");
                    ui.add(egui::DragValue::new(&mut self.pos.0).speed(0.5).range(0.0..=600.0).suffix(" mm"));
                    ui.end_row();
                    ui.label("From top");
                    ui.add(egui::DragValue::new(&mut self.pos.1).speed(0.5).range(0.0..=600.0).suffix(" mm"));
                    ui.end_row();
                });
            });
            if !self.fits() {
                ui.colored_label(Color32::from_rgb(210, 60, 60), "Doesn't fit inside the cut area");
            }
        } else {
            ui.weak("Open an SVG — every outline gets cut. Units in the file are kept.");
        }

        ui.add_space(12.0);
        section(ui, "Settings");
        ui.add_enabled_ui(!self.cutting, |ui| {
            let s = &mut self.settings;
            egui::Grid::new("settings").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
                ui.label("Mat");
                egui::ComboBox::from_id_salt("mat")
                    .selected_text(match s.mat { Mat::M12x12 => "12 × 12 in", Mat::M12x24 => "12 × 24 in" })
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut s.mat, Mat::M12x12, "12 × 12 in");
                        ui.selectable_value(&mut s.mat, Mat::M12x24, "12 × 24 in");
                    });
                ui.end_row();
                ui.label("Blade depth");
                ui.add(egui::Slider::new(&mut s.depth, 0..=10));
                ui.end_row();
                ui.label("Force");
                ui.add(egui::Slider::new(&mut s.force, 1..=40));
                ui.end_row();
                ui.label("Speed");
                ui.add(egui::Slider::new(&mut s.speed, 1..=30));
                ui.end_row();
                ui.label("Acceleration");
                ui.add(egui::Slider::new(&mut s.accel, 1..=10));
                ui.end_row();
                ui.label("Blade offset");
                ui.add(egui::Slider::new(&mut s.offset, 0..=99));
                ui.end_row();
                ui.label("Overlap");
                ui.add(egui::Slider::new(&mut s.overlap, 0.0..=3.0).suffix(" mm").step_by(0.1));
                ui.end_row();
            });
        });

        ui.add_space(16.0);
        ui.horizontal(|ui| {
            let cut = egui::Button::new(RichText::new("Cut").strong().size(16.0)).min_size(Vec2::new(110.0, 34.0));
            let r = ui.add_enabled(self.can_cut(), cut);
            if r.clicked() {
                self.confirm = true;
            }
            if !self.can_cut() && !self.cutting {
                r.on_disabled_hover_text(self.why_not());
            }
            let stop = egui::Button::new(RichText::new("Stop").strong().size(16.0).color(Color32::WHITE))
                .fill(Color32::from_rgb(196, 48, 48))
                .min_size(Vec2::new(90.0, 34.0));
            if ui.add_enabled(self.conn == Conn::On, stop).clicked() {
                self.stop();
            }
        });
        if !self.cutting && !self.can_cut() {
            ui.weak(self.why_not());
        }
        if self.cutting {
            let (done, total) = self.progress.unwrap_or((0, 1));
            let mut bar = egui::ProgressBar::new(done as f32 / total.max(1) as f32).show_percentage();
            if self.paused {
                bar = bar.text("Paused on the machine");
            }
            ui.add(bar);
        }

        ui.add_space(12.0);
        section(ui, "Log");
        egui::ScrollArea::vertical().stick_to_bottom(true).max_height(ui.available_height() - 8.0).show(ui, |ui| {
            for l in &self.log {
                ui.label(RichText::new(l).small());
            }
        });
    }

    fn why_not(&self) -> &'static str {
        if self.conn != Conn::On {
            "Connect to the machine first"
        } else if self.design.is_none() {
            "Open a design"
        } else if !self.fits() {
            "Move the design inside the cut area"
        } else if self.holders.first() != Some(&2) {
            "Put the AutoBlade in holder 1"
        } else if self.status == Some(Status::NoMat) {
            "Load a mat on the machine"
        } else if self.status != Some(Status::Ready) {
            "Waiting for the machine to be ready"
        } else {
            ""
        }
    }

    fn mat_view(&mut self, ui: &mut egui::Ui) {
        let (w, h) = self.settings.mat.area_mm();
        let avail = ui.available_size() - Vec2::splat(32.0);
        let scale = (avail.x / w as f32).min(avail.y / h as f32).max(0.1);
        let size = Vec2::new(w as f32 * scale, h as f32 * scale);
        let (resp, painter) = ui.allocate_painter(ui.available_size(), egui::Sense::drag());
        let origin = resp.rect.center() - size / 2.0;
        let mat = Rect::from_min_size(origin, size);
        let dark = ui.visuals().dark_mode;
        let mat_fill = if dark { Color32::from_rgb(38, 52, 60) } else { Color32::from_rgb(214, 232, 238) };
        let grid = if dark { Color32::from_rgb(56, 74, 84) } else { Color32::from_rgb(186, 208, 216) };
        painter.rect_filled(mat.expand(6.0), 6.0, if dark { Color32::from_rgb(28, 36, 42) } else { Color32::from_rgb(196, 214, 222) });
        painter.rect_filled(mat, 2.0, mat_fill);
        let to = |p: (f64, f64)| Pos2::new(origin.x + p.0 as f32 * scale, origin.y + p.1 as f32 * scale);
        let mut i = 25.4;
        while i < w.max(h) {
            if i < w {
                painter.line_segment([to((i, 0.0)), to((i, h))], Stroke::new(1.0, grid));
            }
            if i < h {
                painter.line_segment([to((0.0, i)), to((w, i))], Stroke::new(1.0, grid));
            }
            i += 25.4;
        }
        painter.text(mat.left_top() + Vec2::new(6.0, 4.0), egui::Align2::LEFT_TOP, "top-left = origin · material feeds toward the bottom", egui::FontId::proportional(11.0), grid.gamma_multiply(2.0));

        if let Some(d) = &self.design {
            let (bw, bh) = (d.bbox.1 .0 - d.bbox.0 .0, d.bbox.1 .1 - d.bbox.0 .1);
            // drag the design around the mat
            if resp.dragged() && !self.cutting {
                let d = resp.drag_delta() / scale;
                self.pos.0 = (self.pos.0 + d.x as f64).max(0.0);
                self.pos.1 = (self.pos.1 + d.y as f64).max(0.0);
            }
            let ok = self.fits();
            let ink = if ok { if dark { Color32::from_rgb(240, 240, 240) } else { Color32::from_rgb(20, 24, 28) } } else { Color32::from_rgb(220, 60, 60) };
            for c in self.placed() {
                painter.line(c.iter().map(|&p| to(p)).collect(), Stroke::new(1.5, ink));
            }
            let bb = Rect::from_min_max(to(self.pos), to((self.pos.0 + bw, self.pos.1 + bh)));
            painter.rect_stroke(bb.expand(3.0), 2.0, Stroke::new(1.0, ink.gamma_multiply(0.4)), StrokeKind::Outside);
        } else {
            painter.text(mat.center(), egui::Align2::CENTER_CENTER, "Open an SVG to place it on the mat", egui::FontId::proportional(15.0), grid.gamma_multiply(2.5));
        }
        if self.design.is_some() && !self.cutting {
            resp.on_hover_cursor(egui::CursorIcon::Grab);
        }
    }

    fn confirm_dialog(&mut self, ctx: &egui::Context) {
        if !self.confirm {
            return;
        }
        let modal = egui::Modal::new(egui::Id::unique("confirm")).show(ctx, |ui| {
            ui.set_width(340.0);
            ui.heading("Start cutting?");
            ui.add_space(6.0);
            let n = self.design.as_ref().map_or(0, |d| d.raw.len());
            ui.label(format!(
                "{n} shapes on a {} mat · depth {} · force {} · speed {}.",
                match self.settings.mat { Mat::M12x12 => "12 × 12 in", Mat::M12x24 => "12 × 24 in" },
                self.settings.depth, self.settings.force, self.settings.speed
            ));
            ui.label("Check that the mat with your material is loaded.");
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if ui.button(RichText::new("Cut").strong()).clicked() {
                    self.confirm = false;
                    self.start_cut();
                }
                if ui.button("Cancel").clicked() {
                    self.confirm = false;
                }
            });
        });
        if modal.should_close() {
            self.confirm = false;
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.drain_events();
        let ctx = ui.ctx().clone();
        // dropped files open as designs
        let dropped: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).filter(|p| !p.as_os_str().is_empty()).collect());
        if let Some(p) = dropped.into_iter().next() {
            if !self.cutting {
                self.open(p);
            }
        }
        egui::Panel::left("side").exact_size(330.0).resizable(false).show(ui, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| self.side(ui));
        });
        egui::CentralPanel::default().show(ui, |ui| self.mat_view(ui));
        self.confirm_dialog(&ctx);
        if self.cutting || self.conn == Conn::Connecting {
            ctx.request_repaint_after(Duration::from_millis(250));
        }
    }
}

/// Mirror log lines to ~/Library/Logs/cameo5a.log (macOS) or the temp dir,
/// so problems can be read without the window.
fn append_log_file(line: &str) {
    use std::io::Write;
    let dir = std::env::var_os("HOME")
        .map(|h| PathBuf::from(h).join("Library/Logs"))
        .filter(|d| d.is_dir())
        .unwrap_or_else(std::env::temp_dir);
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("cameo5a.log")) {
        let _ = writeln!(f, "{secs} {line}");
    }
}

fn section(ui: &mut egui::Ui, title: &str) {
    ui.label(RichText::new(title).small().strong().weak());
    ui.add_space(2.0);
}

fn name(p: &std::path::Path) -> String {
    p.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
}

fn status_label(s: Option<Status>) -> (&'static str, Color32) {
    match s {
        Some(Status::Ready) => ("Ready", Color32::from_rgb(60, 170, 90)),
        Some(Status::Busy) => ("Busy", Color32::from_rgb(220, 160, 40)),
        Some(Status::NoMat) => ("No mat loaded", Color32::from_rgb(220, 160, 40)),
        Some(Status::Paused) => ("Paused", Color32::from_rgb(220, 160, 40)),
        Some(Status::Cancelling) => ("Cancelling", Color32::from_rgb(220, 160, 40)),
        Some(Status::Rejected) => ("Rejected", Color32::from_rgb(210, 60, 60)),
        Some(Status::Unknown(_)) | None => ("…", Color32::GRAY),
    }
}

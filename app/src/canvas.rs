//! The mat is a Craft Canvas. Its view, rulers, grid and gestures share one
//! transform from document millimetres to screen points.

use crate::doc::{Contour, Doc, Kind, Output, Pt, Shape, rotate};
use craft::behavior::kurbo::{Point, Size};
use craft::behavior::{
    CanvasView, CursorIcon, CursorPriority, Intent, NavMove, PointerButton, PressPhase, RulerUnits, TickLabels, Ticks, ZoomFloor,
    ZoomScheme,
};
use craft::egui::{Color32, ColorImage, CornerRadius, Pos2, Rect, TextureHandle, TextureOptions, Ui, Vec2};
use craft::theme::Srgba;
use craft::ui::canvas::{
    Canvas, NavigationOptions, PageFrame, Pasteboard, PasteboardColor, RulerText, Rulers, ViewTarget, WheelScheme, pan,
};
use craft::ui::canvas_controls::CanvasGrid;
use craft::ui::contract::{Bind, Show as _, ShowContainer as _};
use craft::ui::primitives::{DataWidth, HandleShape, PaintShape, StrokeColor, StrokeWidth};
use craft::ui::runtime::env::{Env, UnitKind, with_env};
use craft::ui::runtime::{cursor, keys, measure, pointer};
use craft::ui::style::{DataColor, StateSet, rgba_color};

const MM_PER_INCH: f64 = 25.4;
/// Logical screen points per mm at the studio's 100% zoom.
pub const POINTS_PER_MM: f64 = 96.0 / MM_PER_INCH;
const MIN_ZOOM: f64 = 0.2;
const MAX_ZOOM: f64 = 80.0;

/// Craft measures its zoom limits in device pixels. Keep the same logical
/// scale for wheel, pinch, fit and toolbar commands on every display.
fn mat_zoom(pixels_per_point: f32) -> ZoomScheme {
    ZoomScheme::new(ZoomScheme::PHOTOSHOP.rungs, ZoomFloor::Fixed(MIN_ZOOM / POINTS_PER_MM), MAX_ZOOM / POINTS_PER_MM)
        .with_hundred(POINTS_PER_MM * f64::from(pixels_per_point))
}

#[derive(
    Clone, Copy, Debug, PartialEq, Eq, Hash, craft::ui::contract::CommandSet, craft::ui::contract::MemoProps, craft::ui::contract::PlainData,
)]
#[command(prefix = "cameoTool")]
pub enum Tool {
    #[command(label = "Select", icon = "selection_arrow", kind = "tool", group = "tools", default = "V")]
    Select,
    #[command(label = "Pan", icon = "hand", kind = "tool", group = "tools", default = "H")]
    Pan,
    #[command(label = "Rectangle", icon = "rectangle", kind = "tool", group = "tools", default = "R")]
    Rect,
    #[command(label = "Ellipse", icon = "circle", kind = "tool", group = "tools", default = "E")]
    Ellipse,
    #[command(label = "Line", icon = "slash", kind = "tool", group = "tools", default = "L")]
    Line,
    #[command(label = "Polygon", icon = "pentagon", kind = "tool", group = "tools", default = "P")]
    Polygon,
    #[command(label = "Star", icon = "star", kind = "tool", group = "tools", default = "S")]
    Star,
    #[command(label = "Text", icon = "text", kind = "tool", group = "tools", default = "T")]
    Text,
}

impl Tool {
    pub const ALL: [Tool; 8] = [Tool::Select, Tool::Pan, Tool::Rect, Tool::Ellipse, Tool::Line, Tool::Polygon, Tool::Star, Tool::Text];

    pub fn label(self) -> &'static str {
        match self {
            Tool::Select => "Select",
            Tool::Pan => "Pan",
            Tool::Rect => "Rectangle",
            Tool::Ellipse => "Ellipse",
            Tool::Line => "Line",
            Tool::Polygon => "Polygon",
            Tool::Star => "Star",
            Tool::Text => "Text",
        }
    }

    fn kind(self, sides: u32) -> Option<Kind> {
        Some(match self {
            Tool::Rect => Kind::Rect,
            Tool::Ellipse => Kind::Ellipse,
            Tool::Line => Kind::Line,
            Tool::Polygon => Kind::Polygon(sides),
            Tool::Star => Kind::Star(sides),
            Tool::Select | Tool::Pan | Tool::Text => return None,
        })
    }
}

/// A resize handle: which box corner/edge it moves (-1, 0 or 1 on each axis).
#[derive(Clone, Copy, Debug, PartialEq)]
struct Handle(i8, i8);

const HANDLES: [Handle; 8] =
    [Handle(-1, -1), Handle(0, -1), Handle(1, -1), Handle(1, 0), Handle(1, 1), Handle(0, 1), Handle(-1, 1), Handle(-1, 0)];

enum Drag {
    None,
    Pan { last: Pos2 },
    Move { from: Pt, orig: Vec<Shape> },
    Resize { handle: Handle, orig: Shape },
    Rotate { from: f64, orig: Vec<Shape>, center: Pt },
    Create { kind: Kind, from: Pt },
    Marquee { from: Pt },
}

pub struct View {
    camera: CanvasView,
    /// Keep the whole mat in view as the dock changes until the user navigates.
    fitted: bool,
    drag: Drag,
    /// Where the pointer is on the mat, for the status bar.
    pub pointer: Option<Pt>,
    pub show_grid: bool,
    /// Snap step in mm (0 = off).
    pub snap: f64,
    pub sides: u32,
    /// The last drag's marquee/new-shape box, drawn while dragging.
    rubber: Option<(Pt, Pt)>,
    /// A text just placed, for the properties panel to focus.
    pub new_text: Option<u64>,
    /// A problem to show in the status bar (e.g. no fonts).
    pub error: Option<String>,
    /// Outlines previewed by a panel (Replicate), drawn faintly; never cut.
    pub ghosts: Vec<Contour>,
    /// Uploaded pictures, by their raster's address.
    textures: std::collections::HashMap<usize, TextureHandle>,
}

impl Default for View {
    fn default() -> Self {
        Self {
            camera: CanvasView::new(Rect::NOTHING, Point::ZERO, POINTS_PER_MM),
            fitted: true,
            drag: Drag::None,
            pointer: None,
            show_grid: true,
            snap: 0.0,
            sides: 5,
            rubber: None,
            new_text: None,
            ghosts: vec![],
            textures: Default::default(),
            error: None,
        }
    }
}

pub struct Mat {
    /// Cut area (width, height) in mm.
    pub area: (f64, f64),
    pub guides: Option<crate::regmarks::Guides>,
}

impl View {
    /// Screen points per mm.
    pub fn zoom(&self) -> f32 {
        self.camera.zoom as f32
    }

    /// A toolbar zoom keeps the point at the centre of this dock pane still.
    pub fn zoom_by(&mut self, factor: f32) {
        self.camera.zoom = (self.camera.zoom * f64::from(factor)).clamp(MIN_ZOOM, MAX_ZOOM);
        self.fitted = false;
    }

    pub fn refit(&mut self) {
        self.fitted = true;
    }

    fn snap_pt(&self, p: Pt) -> Pt {
        snap_to(self.snap, p)
    }

    /// Shows the view; returns true when the document changed.
    pub fn show(&mut self, ui: &mut Ui, rect: Rect, doc: &mut Doc, mat: &Mat, tool: &mut Tool) -> bool {
        let scheme = mat_zoom(ui.pixels_per_point());
        let target = ViewTarget::new(Size::new(mat.area.0, mat.area.1)).fit_ceiling(scheme.max_device());
        let axis = RulerText::new(RulerUnits::new(1.0, Ticks::decimal(false)).with_labels(TickLabels::Signed), UnitKind::Millimetres);
        let rulers = Rulers::new("Mat rulers (mm)", Bind::given(Point::ZERO)).interactive(false);
        let mut navigation = NavigationOptions::default();
        navigation.wheel = WheelScheme::Zoom;
        navigation.zoom_at_pointer_off_document = true;
        navigation.overscroll = true;
        let env = Env::of(ui);
        let tokens = &env.tokens;
        let colors = &tokens.color;
        // Paper and ink here are document colours, independent of the shell theme.
        let paper = DataColor::new(rgba_color(if mat.guides.is_some() { Srgba::WHITE.to_rgba() } else { colors.surface.lane }));
        let grid = if mat.guides.is_some() {
            rgba_color(colors.overlay.grid).linear_multiply(0.18)
        } else {
            rgba_color(colors.line.control_edge)
        };
        let sheet = PageFrame::new(target.bounds()).active(true).fill(paper);
        let shown = with_env(
            ui,
            |scope| {
                scope.values.set(scheme);
            },
            |ui| {
                Canvas::new("Cutting mat")
                    .document(target)
                    .pasteboard(PasteboardColor::Custom(DataColor::new(rgba_color(colors.surface.control))))
                    .view(Bind::bound(&mut self.camera))
                    .fitted(self.fitted)
                    .navigation(navigation)
                    .keys_to_body(true)
                    .with_rulers(Some(rulers))
                    .rulers(axis, axis)
                    .show_at(ui, rect, |ui, body| {
                        let _ = Pasteboard::new("Mat", std::slice::from_ref(&sheet)).show_at(ui, body.rect);
                        if self.show_grid {
                            // Inch markings on the physical mat, subdivided into quarters.
                            let _ = CanvasGrid::new("Mat grid")
                                .spacing((MM_PER_INCH, MM_PER_INCH).into())
                                .subdivisions(4)
                                .bounds(target.bounds())
                                .color(DataColor::new(grid))
                                .picture()
                                .show_at(ui, body.rect);
                        }
                    })
            },
        )
        .output;
        if measure::active(ui.ctx()) {
            return false;
        }
        let Some(space) = shown.space else { return false };
        self.fitted &= !shown.navigated;
        let view = space.view;
        let to_s = |p: Pt| view.to_screen(Point::new(p.0, p.1));
        let to_m = |p: Pos2| {
            let point = view.to_doc(p);
            (point.x, point.y)
        };
        let mut changed = false;
        let mut placed = false;

        // pictures: upload each raster once, drop the ones no longer used
        let mut used = std::collections::HashSet::new();
        for shape in &doc.shapes {
            if let Kind::Picture(p) = &shape.kind {
                let key = std::sync::Arc::as_ptr(&p.picture.0) as usize;
                used.insert(key);
                self.textures.entry(key).or_insert_with(|| {
                    let r = &p.picture.0;
                    let image = ColorImage::from_rgba_unmultiplied([r.width as usize, r.height as usize], &r.rgba);
                    ui.ctx().load_texture(format!("picture-{key}"), image, TextureOptions::LINEAR)
                });
            }
        }
        self.textures.retain(|k, _| used.contains(k));
        let single = if doc.selected.len() == 1 { doc.selection().next().cloned() } else { None };
        let mut handle_pts = Vec::new();
        let mut rot_handle = None;
        let handles = tokens.size.handle;
        space.paint_overlay(ui, |draw, style| {
            for shape in &doc.shapes {
                if let Kind::Picture(p) = &shape.kind
                    && let Some(tex) = self.textures.get(&(std::sync::Arc::as_ptr(&p.picture.0) as usize))
                {
                    let [tl, tr, br, bl] = shape.corners().map(to_s);
                    let quad = match (shape.flip_x, shape.flip_y) {
                        (false, false) => [tl, tr, br, bl],
                        (true, false) => [tr, tl, bl, br],
                        (false, true) => [bl, br, tr, tl],
                        (true, true) => [br, bl, tl, tr],
                    };
                    draw.texture_quad(quad, tex.id(), Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)));
                    continue;
                }
                let world = shape.world();
                if let Some([r, g, b]) = shape.fill {
                    // even-odd: a contour inside an odd number of others is a hole
                    let fill = DataColor::new(Color32::from_rgb(r, g, b));
                    let mut order: Vec<(usize, &Contour)> = world.iter().map(|c| (nesting(c, &world), c)).collect();
                    order.sort_by_key(|(depth, _)| *depth);
                    for (depth, c) in order {
                        let pts: Vec<Pos2> = c.iter().copied().map(to_s).collect();
                        if pts.len() >= 3 {
                            draw.data_fill(&PaintShape::Polygon(pts), if depth % 2 == 0 { fill } else { paper });
                        }
                    }
                }
                let ink: StrokeColor = match shape.line {
                    Some([r, g, b]) => DataColor::new(Color32::from_rgb(r, g, b)).into(),
                    // Unstyled outlines need contrast against the white print sheet even in dark mode.
                    None if mat.guides.is_some() => style
                        .color(match shape.output {
                            Output::Cut => colors.data.red,
                            Output::Sketch => colors.data.blue,
                            Output::Skip => colors.overlay.grid,
                        })
                        .into(),
                    None => style
                        .color(match shape.output {
                            Output::Cut => colors.status.bad.fg,
                            Output::Sketch => colors.status.info.fg,
                            Output::Skip => colors.text.muted,
                        })
                        .into(),
                };
                for contour in world {
                    draw.stroke_path(contour.into_iter().map(to_s).collect(), StrokeWidth::Medium, ink);
                }
            }

            let accent = style.color(colors.overlay.line);
            if let Some(guides) = mat.guides {
                // Keep the hatch phase anchored to the page. Clip each band first,
                // so even at high zoom we only generate the visible diagonals.
                let origin = to_s((0.0, 0.0));
                let pitch = tokens.typography.label.size;
                let hatch = DataColor::new(rgba_color(colors.overlay.grid).linear_multiply(0.35));
                for (lo, hi) in guides.hatched() {
                    let area = Rect::from_min_max(to_s(lo), to_s(hi)).intersect(draw.clip_rect());
                    if !area.is_positive() {
                        continue;
                    }
                    draw.clipped(area, |pen| {
                        for sign in [-1.0, 1.0] {
                            let dx = sign * area.height();
                            let base = origin.x + sign * (area.top() - origin.y);
                            let first = ((area.left() - dx.max(0.0) - base) / pitch).floor() as i32;
                            let last = ((area.right() - dx.min(0.0) - base) / pitch).ceil() as i32;
                            for n in first..=last {
                                let x = base + n as f32 * pitch;
                                pen.stroke_path(vec![Pos2::new(x, area.top()), Pos2::new(x + dx, area.bottom())], StrokeWidth::Hairline, hatch);
                            }
                        }
                    });
                }
                // Align thin marks with device pixels at fit zoom. Draw the red
                // guide only between the black tips to avoid colouring the ink.
                let pixel = draw.width(StrokeWidth::Hairline);
                let width = (guides.thickness() * view.zoom) as f32;
                let screen = |p| {
                    let pos = to_s(p);
                    let snap = |v: f32| ((v / pixel).floor() + 0.5) * pixel;
                    if width < 1.5 * pixel { Pos2::new(snap(pos.x), snap(pos.y)) } else { pos }
                };
                let corners = guides.corners().map(|c| c.map(screen));
                let [tl, tr, br, bl] = corners;
                for ends in [[tl[0], tr[0]], [tr[2], br[2]], [br[0], bl[0]], [bl[2], tl[2]]] {
                    draw.stroke_path(ends.to_vec(), StrokeWidth::Hairline, style.color(colors.data.red));
                }
                let stroke = DataWidth::points(width.max(pixel));
                let ink = DataColor::new(rgba_color(Srgba::BLACK.to_rgba()));
                for corner in corners {
                    draw.stroke_path(corner.to_vec(), stroke, ink);
                }
            }
            for contour in &self.ghosts {
                draw.stroke_path(contour.iter().copied().map(to_s).collect(), StrokeWidth::Thin, accent);
            }
            if let Some(s) = &single {
                let handle = style.handle();
                draw.stroke(&PaintShape::Polygon(s.corners().map(to_s).to_vec()), StrokeWidth::Thin, accent);
                let top = rotate((s.x + s.w / 2.0, s.y), s.center(), s.rot);
                let dir = rotate((0.0, -1.0), (0.0, 0.0), s.rot);
                let rp = to_s(top) + Vec2::new(dir.0 as f32, dir.1 as f32) * handles.ring;
                draw.stroke_path(vec![to_s(top), rp], StrokeWidth::Thin, accent);
                draw.handle(&handle, HandleShape::Circle, rp, &StateSet::default());
                rot_handle = Some(rp);
                for h in HANDLES {
                    let p = rotate((s.x + (h.0 as f64 + 1.0) / 2.0 * s.w, s.y + (h.1 as f64 + 1.0) / 2.0 * s.h), s.center(), s.rot);
                    let at = to_s(p);
                    draw.handle(&handle, HandleShape::Square, at, &StateSet::default());
                    handle_pts.push((h, at));
                }
            } else if let Some((lo, hi)) = doc.selection_bounds() {
                let bounds = PaintShape::Rect(Rect::from_min_max(to_s(lo), to_s(hi)), CornerRadius::ZERO);
                draw.stroke(&bounds, StrokeWidth::Thin, accent);
            }
            if let Some((a, b)) = self.rubber {
                let bounds = PaintShape::Rect(Rect::from_two_pos(to_s(a), to_s(b)), CornerRadius::ZERO);
                draw.fill(&bounds, style.color(colors.state.text_selection));
                draw.stroke(&bounds, StrokeWidth::Thin, accent);
            }
        });

        // Canvas captures the middle button, wheel and pinch. Only primary
        // gestures starting inside the rulers belong to the document.
        let press = shown.press;
        let hover = pointer::hover_point_in(ui.ctx(), view.rect).filter(|_| press.captured || pointer::hovers(ui.ctx(), shown.response.id));
        self.pointer = hover.map(to_m);
        let tol = view.doc_len(tokens.size.hit.target / 2.0);
        let near = |a: Pos2, b: Pos2| a.distance(b) <= handles.md / 2.0 + tokens.size.hit.slop;
        if let Some(h) = hover {
            let cursor = if *tool == Tool::Pan || matches!(self.drag, Drag::Pan { .. }) {
                CursorIcon::Grab
            } else if *tool != Tool::Select {
                CursorIcon::Crosshair
            } else if rot_handle.is_some_and(|r| near(r, h)) {
                CursorIcon::Alias
            } else if let Some((hd, _)) = handle_pts.iter().find(|(_, p)| near(*p, h)) {
                match hd {
                    Handle(0, _) => CursorIcon::ResizeVertical,
                    Handle(_, 0) => CursorIcon::ResizeHorizontal,
                    Handle(a, b) if a == b => CursorIcon::ResizeNwSe,
                    _ => CursorIcon::ResizeNeSw,
                }
            } else if doc.pick(to_m(h), tol).is_some() {
                CursorIcon::Move
            } else {
                CursorIcon::Default
            };
            cursor::request(ui.ctx(), cursor.into(), CursorPriority::Tool);
        }

        let phase = press.phase;
        let primary = phase.start().filter(|start| start.button == PointerButton::Primary && view.rect.contains(start.origin));
        let click = shown.click_at().filter(|_| primary.is_some());
        let started = primary.filter(|_| matches!(phase, PressPhase::DragStart { .. })).map(|start| start.origin);
        let shift = press.mods.shift;
        if let Some(p) = started
            && *tool == Tool::Pan
        {
            self.drag = Drag::Pan { last: p };
        } else if *tool == Tool::Text
            && let Some(p) = click.or(started)
        {
            let at = self.snap_pt(to_m(p));
            let spec = crate::text::TextSpec::new("Text");
            match crate::text::outline(&spec) {
                Ok(cs) => {
                    let id = doc.next_id();
                    if let Some(mut s) = Shape::new(id, Kind::Text(spec), cs) {
                        (s.x, s.y) = at;
                        doc.add(s);
                        self.new_text = Some(id);
                        changed = true;
                    }
                }
                Err(e) => self.error = Some(format!("{e:#}")),
            }
            *tool = Tool::Select;
            placed = true;
        } else if let Some(p) = started {
            let m = to_m(p);
            if let Some(kind) = tool.kind(self.sides) {
                self.drag = Drag::Create { kind, from: self.snap_pt(m) };
            } else if rot_handle.is_some_and(|r| near(r, p)) {
                let s = single.clone().expect("rotation handle implies one shape");
                let c = s.center();
                doc.checkpoint();
                self.drag = Drag::Rotate { from: (m.1 - c.1).atan2(m.0 - c.0).to_degrees(), orig: vec![s], center: c };
            } else if let Some((h, _)) = handle_pts.iter().find(|(_, hp)| near(*hp, p)) {
                doc.checkpoint();
                self.drag = Drag::Resize { handle: *h, orig: single.clone().expect("handles imply one shape") };
            } else if let Some(id) = doc.pick(m, tol) {
                if !doc.is_selected(id) {
                    doc.select_unit(id, shift);
                }
                doc.checkpoint();
                self.drag = Drag::Move { from: m, orig: doc.selection().cloned().collect() };
            } else {
                if !shift {
                    doc.selected.clear();
                }
                self.drag = Drag::Marquee { from: m };
            }
        }

        // Include the release position, even if the last move and release
        // arrived in the same frame.
        if let PressPhase::DragStart { pos: p, .. } | PressPhase::Drag { pos: p, .. } | PressPhase::Release { pos: p, click: false, .. } =
            phase
        {
            let m = to_m(p);
            let snap = self.snap;
            match &mut self.drag {
                Drag::Pan { last } => {
                    pan(&mut self.camera, p - *last);
                    self.fitted = false;
                    *last = p;
                }
                Drag::Move { from, orig } => {
                    let mut d = (m.0 - from.0, m.1 - from.1);
                    if shift {
                        if d.0.abs() > d.1.abs() { d.1 = 0.0 } else { d.0 = 0.0 }
                    }
                    if self.snap > 0.0
                        && let Some(o) = orig.first()
                    {
                        let t = snap_to(snap, (o.x + d.0, o.y + d.1));
                        d = (t.0 - o.x, t.1 - o.y);
                    }
                    for o in orig.iter() {
                        if let Some(s) = doc.shapes.iter_mut().find(|s| s.id == o.id) {
                            s.x = o.x + d.0;
                            s.y = o.y + d.1;
                        }
                    }
                    changed = true;
                }
                Drag::Resize { handle, orig } => {
                    let r = resize(orig, *handle, snap_to(snap, m), shift);
                    if let Some(s) = doc.shapes.iter_mut().find(|s| s.id == orig.id) {
                        *s = r;
                    }
                    changed = true;
                }
                Drag::Rotate { from, orig, center } => {
                    let mut a = (m.1 - center.1).atan2(m.0 - center.0).to_degrees() - *from;
                    if shift {
                        a = (a / 15.0).round() * 15.0;
                    }
                    for o in orig.iter() {
                        if let Some(s) = doc.shapes.iter_mut().find(|s| s.id == o.id) {
                            s.rot = (o.rot + a).rem_euclid(360.0);
                        }
                    }
                    changed = true;
                }
                Drag::Create { from, .. } => {
                    let mut to = snap_to(snap, m);
                    if shift {
                        let side = (to.0 - from.0).abs().max((to.1 - from.1).abs());
                        to = (from.0 + side * (to.0 - from.0).signum(), from.1 + side * (to.1 - from.1).signum());
                    }
                    self.rubber = Some((*from, to));
                }
                Drag::Marquee { from } => self.rubber = Some((*from, m)),
                Drag::None => {}
            }
        }

        if matches!(phase, PressPhase::Cancel { .. }) {
            self.drag = Drag::None;
            self.rubber = None;
        }
        if matches!(phase, PressPhase::Release { .. }) {
            match std::mem::replace(&mut self.drag, Drag::None) {
                Drag::Create { kind, from } => {
                    if let Some((a, b)) = self.rubber.take() {
                        let (x, y, w, h) = (a.0.min(b.0), a.1.min(b.1), (b.0 - a.0).abs(), (b.1 - a.1).abs());
                        if w.max(h) > 0.5 {
                            let id = doc.next_id();
                            let mut s = Shape::drawn(id, kind.clone(), x, y, w, h);
                            // a line keeps the direction it was drawn in
                            if kind == Kind::Line {
                                s.flip_x = b.0 < from.0;
                                s.flip_y = b.1 < from.1;
                            }
                            doc.add(s);
                            changed = true;
                            *tool = Tool::Select;
                        }
                    }
                }
                Drag::Marquee { .. } => {
                    if let Some((a, b)) = self.rubber.take() {
                        let r = (a.0.min(b.0), a.1.min(b.1), a.0.max(b.0), a.1.max(b.1));
                        for s in &doc.shapes {
                            let (lo, hi) = s.world_bounds();
                            if lo.0 >= r.0 && lo.1 >= r.1 && hi.0 <= r.2 && hi.1 <= r.3 && !doc.selected.contains(&s.id) {
                                doc.selected.push(s.id);
                            }
                        }
                        doc.complete_groups();
                        doc.touched();
                    }
                }
                _ => {}
            }
            self.rubber = None;
        }

        if let Some(p) = click
            && *tool == Tool::Select
            && !placed
        {
            let m = to_m(p);
            match doc.pick(m, tol) {
                Some(id) => doc.select_unit(id, shift),
                None if !shift => doc.selected.clear(),
                None => {}
            }
            doc.touched();
        }
        if matches!(space.keys().page, Some((NavMove::Start, _)))
            || (press.double_pressed() && *tool == Tool::Select && primary.is_some_and(|start| doc.pick(to_m(start.origin), tol).is_none()))
        {
            self.refit();
            ui.ctx().request_repaint();
        }

        // Leave text-field arrows and Escape with their owner. Edit commands
        // such as Undo and Delete are routed to Studio::output.
        if let Some((direction, mods)) = space.take_nudge(ui.ctx())
            && !doc.selected.is_empty()
        {
            let step = if mods.shift { 10.0 } else { 1.0 };
            doc.checkpoint();
            doc.nudge((f64::from(direction.x) * step, f64::from(direction.y) * step));
            changed = true;
        }
        if keys::with_canvas_window_intents(ui.ctx(), false, |window| window.take(Intent::Cancel)) {
            doc.selected.clear();
            *tool = Tool::Select;
            ui.ctx().request_repaint();
        }
        if changed || phase.is_press() || !matches!(self.drag, Drag::None) {
            ui.ctx().request_repaint();
        }
        changed
    }
}

/// How many other contours of `all` contain `c` (by its first point).
fn nesting(c: &Contour, all: &[Contour]) -> usize {
    let Some(&p) = c.first() else { return 0 };
    all.iter().filter(|o| !std::ptr::eq(*o, c) && inside(p, o)).count()
}

fn inside(p: Pt, poly: &Contour) -> bool {
    let mut odd = false;
    let n = poly.len();
    for i in 0..n {
        let (a, b) = (poly[i], poly[(i + n - 1) % n]);
        if (a.1 > p.1) != (b.1 > p.1) && p.0 < (b.0 - a.0) * (p.1 - a.1) / (b.1 - a.1) + a.0 {
            odd = !odd;
        }
    }
    odd
}

fn snap_to(step: f64, p: Pt) -> Pt {
    if step > 0.0 { ((p.0 / step).round() * step, (p.1 / step).round() * step) } else { p }
}

/// `orig` resized by dragging `handle` to `m` (mat mm); the opposite side stays put.
fn resize(orig: &Shape, h: Handle, m: Pt, keep_aspect: bool) -> Shape {
    let mut s = orig.clone();
    // work in the shape's unrotated frame
    let c = orig.center();
    let lm = rotate(m, c, -orig.rot);
    let (mut x0, mut y0, mut x1, mut y1) = (orig.x, orig.y, orig.x + orig.w, orig.y + orig.h);
    match h.0 {
        -1 => x0 = lm.0.min(x1 - 0.1),
        1 => x1 = lm.0.max(x0 + 0.1),
        _ => {}
    }
    match h.1 {
        -1 => y0 = lm.1.min(y1 - 0.1),
        1 => y1 = lm.1.max(y0 + 0.1),
        _ => {}
    }
    if keep_aspect && orig.w > 0.0 && orig.h > 0.0 && h.0 != 0 && h.1 != 0 {
        let k = ((x1 - x0) / orig.w).max((y1 - y0) / orig.h);
        let (w, hh) = (orig.w * k, orig.h * k);
        if h.0 < 0 {
            x0 = x1 - w
        } else {
            x1 = x0 + w
        }
        if h.1 < 0 { y0 = y1 - hh } else { y1 = y0 + hh }
    }
    // The corner opposite the handle stays where it is on the mat: the new
    // centre C' satisfies C' + R·(fixed − centre_local) = fixed_world.
    let fixed_local = (if h.0 < 0 { x1 } else { x0 }, if h.1 < 0 { y1 } else { y0 });
    let fixed_world = rotate(fixed_local, c, orig.rot);
    let (w, hh) = (x1 - x0, y1 - y0);
    let arm = rotate((fixed_local.0 - (x0 + w / 2.0), fixed_local.1 - (y0 + hh / 2.0)), (0.0, 0.0), orig.rot);
    let centre = (fixed_world.0 - arm.0, fixed_world.1 - arm.1);
    s.w = w;
    s.h = hh;
    s.x = centre.0 - w / 2.0;
    s.y = centre.1 - hh / 2.0;
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn corner_resize_keeps_opposite_corner() {
        for rot in [0.0, 30.0, 90.0] {
            let mut s = Shape::drawn(1, Kind::Rect, 10.0, 10.0, 20.0, 10.0);
            s.rot = rot;
            let fixed = s.corners()[0];
            let r = resize(&s, Handle(1, 1), rotate((40.0, 30.0), s.center(), 0.0), false);
            let after = r.corners()[0];
            assert!((fixed.0 - after.0).abs() < 1e-6 && (fixed.1 - after.1).abs() < 1e-6, "rot {rot}: {fixed:?} vs {after:?}");
            assert!(r.w != s.w || r.h != s.h);
        }
    }

    #[test]
    fn mat_scale_and_limits_are_independent_of_display_density() {
        for density in [1.0, 1.5, 2.0] {
            let scheme = mat_zoom(density);
            let size = Size::new(304.8, 304.8);
            assert!((CanvasView::points_per_unit(scheme.device(100.0), density) * MM_PER_INCH - 96.0).abs() < 1e-9);
            assert!((CanvasView::points_per_unit(scheme.min(size), density) - MIN_ZOOM).abs() < 1e-9);
            assert!((CanvasView::points_per_unit(scheme.max_device(), density) - MAX_ZOOM).abs() < 1e-9);
        }
    }

    #[test]
    fn toolbar_zoom_keeps_the_panned_mat_center_and_leaves_fit() {
        let mut view = View::default();
        view.camera.center = Point::new(97.0, 52.0);
        view.zoom_by(1.25);
        assert!(!view.fitted);
        assert_eq!(view.camera.center, Point::new(97.0, 52.0));
        assert!((view.camera.zoom - POINTS_PER_MM * 1.25).abs() < 1e-9);
        view.refit();
        assert!(view.fitted);
    }
}

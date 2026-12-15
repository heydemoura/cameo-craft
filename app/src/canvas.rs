//! The design view: the mat, its grid and the shapes, with the select and
//! drawing tools. Plain egui painting inside the dock's canvas group; colours
//! come from the window's visuals so every theme applies.

use crate::doc::{Doc, Kind, Pt, Shape, rotate};
use craft::keymap::{Chord, Key, Mods};
use craft::ui::runtime::focus::{KeyUse, host_canvas};
use craft::egui::{self, Color32, CursorIcon, Pos2, Rect, Sense, Shape as EShape, Stroke, StrokeKind, Ui, Vec2};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    Select,
    Pan,
    Rect,
    Ellipse,
    Line,
    Polygon,
    Star,
    Text,
}

impl Tool {
    pub const ALL: [Tool; 8] = [Tool::Select, Tool::Pan, Tool::Text, Tool::Rect, Tool::Ellipse, Tool::Line, Tool::Polygon, Tool::Star];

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

    pub fn icon(self) -> &'static str {
        match self {
            Tool::Select => "pointer",
            Tool::Pan => "hand",
            Tool::Rect => "rectangle",
            Tool::Ellipse => "circle",
            Tool::Line => "slash",
            Tool::Polygon => "pentagon",
            Tool::Star => "star",
            Tool::Text => "text",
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
    Pan,
    Move { from: Pt, orig: Vec<Shape> },
    Resize { handle: Handle, orig: Shape },
    Rotate { from: f64, orig: Vec<Shape>, center: Pt },
    Create { kind: Kind, from: Pt },
    Marquee { from: Pt },
}

pub struct View {
    /// Screen points per mm.
    pub zoom: f32,
    /// Screen offset of the mat origin from the canvas rect's top-left.
    pub pan: Vec2,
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
    /// A text just placed, for the Shape panel to focus.
    pub new_text: Option<u64>,
    /// A problem to show in the status bar (e.g. no fonts).
    pub error: Option<String>,
}

impl Default for View {
    fn default() -> Self {
        View { zoom: 2.0, pan: Vec2::new(40.0, 40.0), fitted: false, drag: Drag::None, pointer: None, show_grid: true, snap: 0.0, sides: 5, rubber: None, new_text: None, error: None }
    }
}

/// What the view needs to draw beyond the document.
pub struct Mat {
    /// Cut area (width, height) in mm.
    pub area: (f64, f64),
    /// The window's theme is dark.
    pub dark: bool,
}

/// The view's colours for one appearance.
struct Ink {
    back: Color32,
    frame: Color32,
    sheet: Color32,
    edge: Color32,
    label: Color32,
    minor: Color32,
    major: Color32,
    cut: Color32,
    nocut: Color32,
    accent: Color32,
    handle: Color32,
}

impl Ink {
    fn of(dark: bool) -> Ink {
        if dark {
            Ink {
                back: Color32::from_rgb(24, 26, 29),
                frame: Color32::from_rgb(40, 66, 82),
                sheet: Color32::from_rgb(33, 37, 41),
                edge: Color32::from_rgb(70, 78, 86),
                label: Color32::from_rgb(150, 158, 166),
                minor: Color32::from_rgb(44, 49, 54),
                major: Color32::from_rgb(64, 71, 78),
                cut: Color32::from_rgb(255, 104, 116),
                nocut: Color32::from_rgb(140, 146, 152),
                accent: Color32::from_rgb(88, 166, 255),
                handle: Color32::from_rgb(24, 26, 29),
            }
        } else {
            Ink {
                back: Color32::from_rgb(232, 234, 237),
                frame: Color32::from_rgb(132, 178, 202),
                sheet: Color32::from_rgb(252, 252, 250),
                edge: Color32::from_rgb(160, 168, 176),
                label: Color32::from_rgb(92, 100, 108),
                minor: Color32::from_rgb(233, 236, 239),
                major: Color32::from_rgb(206, 212, 218),
                cut: Color32::from_rgb(208, 36, 54),
                nocut: Color32::from_rgb(130, 136, 142),
                accent: Color32::from_rgb(20, 110, 230),
                handle: Color32::WHITE,
            }
        }
    }
}

impl View {
    pub fn fit(&mut self, rect: Rect, mat: &Mat) {
        let pad = 48.0;
        let z = ((rect.width() - 2.0 * pad) / mat.area.0 as f32).min((rect.height() - 2.0 * pad) / mat.area.1 as f32).max(0.2);
        self.zoom = z;
        let size = Vec2::new(mat.area.0 as f32, mat.area.1 as f32) * z;
        self.pan = (rect.size() - size) / 2.0;
        self.fitted = true;
    }

    pub fn zoom_by(&mut self, factor: f32, about: Vec2) {
        let z = (self.zoom * factor).clamp(0.2, 80.0);
        let k = z / self.zoom;
        self.pan = about - (about - self.pan) * k;
        self.zoom = z;
    }

    pub fn refit(&mut self) {
        self.fitted = false;
    }

    fn snap_pt(&self, p: Pt) -> Pt {
        snap_to(self.snap, p)
    }

    /// Shows the view; returns true when the document changed.
    pub fn show(&mut self, ui: &mut Ui, rect: Rect, doc: &mut Doc, mat: &Mat, tool: &mut Tool) -> bool {
        if !self.fitted {
            self.fit(rect, mat);
        }
        let id = ui.scope_id().with("design-view");
        let resp = ui.interact(rect, id, Sense::click_and_drag());
        // The window's document canvas. Edit keys (undo, select all, delete)
        // fire the framework's edit commands, handled in `Studio::output`;
        // Ctrl+D (duplicate) is claimed for the canvas.
        const CLAIMS: &[Chord] = &[Chord::new(Mods::CMD, Key::D)];
        host_canvas(ui.ctx(), id, KeyUse::CANVAS.with_claims(CLAIMS));
        let painter = ui.painter_at(rect);
        let ink = Ink::of(mat.dark);
        let origin = rect.min + self.pan;
        let z = self.zoom;
        let to_s = |p: Pt| Pos2::new(origin.x + p.0 as f32 * z, origin.y + p.1 as f32 * z);
        let to_m = |p: Pos2| (((p.x - origin.x) / z) as f64, ((p.y - origin.y) / z) as f64);
        let mut changed = false;
        let mut placed = false;

        // --- mat and grid
        painter.rect_filled(rect, 0.0, ink.back);
        let area = Rect::from_min_max(to_s((0.0, 0.0)), to_s(mat.area));
        let frame = area.expand(12.0 * z.min(2.0));
        painter.rect_filled(frame, 6.0, ink.frame);
        painter.rect_filled(area, 0.0, ink.sheet);
        if self.show_grid {
            let (minor, major) = (ink.minor, ink.major);
            let step = if z * 25.4 / 4.0 > 6.0 { 25.4 / 4.0 } else { 25.4 };
            let mut i = 0;
            loop {
                let d = i as f64 * step;
                if d > mat.area.0.max(mat.area.1) {
                    break;
                }
                let is_major = (d / 25.4).fract().abs() < 1e-6 || (d / 25.4).fract() > 0.9999;
                let s = Stroke::new(1.0, if is_major { major } else { minor });
                if d <= mat.area.0 {
                    painter.line_segment([to_s((d, 0.0)), to_s((d, mat.area.1))], s);
                }
                if d <= mat.area.1 {
                    painter.line_segment([to_s((0.0, d)), to_s((mat.area.0, d))], s);
                }
                i += 1;
            }
        }
        painter.rect_stroke(area, 0.0, Stroke::new(1.0, ink.edge), StrokeKind::Outside);
        // inch numbers along the top and left
        let font = egui::FontId::proportional(10.0);
        let label = ink.label;
        let mut n = 0;
        while n as f64 * 25.4 <= mat.area.0.max(mat.area.1) + 0.01 {
            let d = n as f64 * 25.4;
            if d <= mat.area.0 + 0.01 {
                painter.text(to_s((d, 0.0)) - Vec2::new(0.0, 4.0), egui::Align2::CENTER_BOTTOM, n.to_string(), font.clone(), label);
            }
            if d <= mat.area.1 + 0.01 && n > 0 {
                painter.text(to_s((0.0, d)) - Vec2::new(6.0, 0.0), egui::Align2::RIGHT_CENTER, n.to_string(), font.clone(), label);
            }
            n += 1;
        }

        // --- shapes
        let (cut, nocut) = (ink.cut, ink.nocut);
        for s in &doc.shapes {
            let col = if s.cut { cut } else { nocut };
            for c in s.world() {
                let pts: Vec<Pos2> = c.iter().map(|&p| to_s(p)).collect();
                painter.add(EShape::line(pts, Stroke::new(1.5, col)));
            }
        }

        // --- selection chrome
        let accent = ink.accent;
        let single = if doc.selected.len() == 1 { doc.selection().next().cloned() } else { None };
        let mut handle_pts: Vec<(Handle, Pos2)> = vec![];
        let mut rot_handle: Option<Pos2> = None;
        if let Some(s) = &single {
            let c = s.corners().map(to_s);
            painter.add(EShape::closed_line(c.to_vec(), Stroke::new(1.0, accent)));
            for h in HANDLES {
                let p = rotate((s.x + (h.0 as f64 + 1.0) / 2.0 * s.w, s.y + (h.1 as f64 + 1.0) / 2.0 * s.h), s.center(), s.rot);
                handle_pts.push((h, to_s(p)));
            }
            let top = rotate((s.x + s.w / 2.0, s.y), s.center(), s.rot);
            let dir = rotate((0.0, -1.0), (0.0, 0.0), s.rot);
            let rp = to_s(top) + Vec2::new(dir.0 as f32, dir.1 as f32) * 24.0;
            painter.line_segment([to_s(top), rp], Stroke::new(1.0, accent));
            painter.circle(rp, 5.0, ink.handle, Stroke::new(1.5, accent));
            rot_handle = Some(rp);
            for (_, p) in &handle_pts {
                painter.rect(Rect::from_center_size(*p, Vec2::splat(8.0)), 1.0, ink.handle, Stroke::new(1.5, accent), StrokeKind::Middle);
            }
        } else if let Some((lo, hi)) = doc.selection_bounds() {
            painter.rect_stroke(Rect::from_min_max(to_s(lo), to_s(hi)), 0.0, Stroke::new(1.0, accent), StrokeKind::Outside);
        }
        if let Some((a, b)) = self.rubber {
            let r = Rect::from_two_pos(to_s(a), to_s(b));
            painter.rect(r, 0.0, accent.gamma_multiply(0.08), Stroke::new(1.0, accent), StrokeKind::Middle);
        }

        // --- input
        let hover = resp.hover_pos();
        self.pointer = hover.map(to_m);
        let tol = 5.0 / z as f64;
        let near = |a: Pos2, b: Pos2| a.distance(b) <= 7.0;
        if let Some(h) = hover {
            let cursor = if *tool == Tool::Pan || matches!(self.drag, Drag::Pan) {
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
            ui.ctx().set_cursor_icon(cursor);
        }

        // wheel: zoom about the pointer
        if let Some(h) = hover {
            let (scroll, zoom) = ui.input(|i| (i.smooth_scroll_delta, i.zoom_delta()));
            if zoom != 1.0 {
                self.zoom_by(zoom, h - rect.min);
            } else if scroll.y != 0.0 {
                self.zoom_by((scroll.y / 400.0).exp(), h - rect.min);
            }
        }

        if std::env::var_os("CAMEO_DEBUG_KEYS").is_some() && (resp.drag_started() || resp.drag_stopped() || resp.clicked()) {
            eprintln!("canvas: started={} stopped={} clicked={} tool={:?}", resp.drag_started(), resp.drag_stopped(), resp.clicked(), tool);
        }
        let shift = ui.input(|i| i.modifiers.shift);
        if resp.drag_started_by(egui::PointerButton::Middle) || (resp.drag_started() && *tool == Tool::Pan) {
            self.drag = Drag::Pan;
        } else if *tool == Tool::Text && (resp.clicked() || resp.drag_started_by(egui::PointerButton::Primary)) {
            // place a text where clicked, then edit it in the Shape panel
            let p = resp.interact_pointer_pos().unwrap_or(rect.center());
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
        } else if resp.drag_started_by(egui::PointerButton::Primary) {
            let p = resp.interact_pointer_pos().unwrap_or(rect.center());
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
                    if shift {
                        doc.selected.push(id);
                    } else {
                        doc.selected = vec![id];
                    }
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

        if resp.dragged() {
            let p = resp.interact_pointer_pos().unwrap_or(rect.center());
            let m = to_m(p);
            let snap = self.snap;
            match &mut self.drag {
                Drag::Pan => self.pan += resp.drag_delta(),
                Drag::Move { from, orig } => {
                    let mut d = (m.0 - from.0, m.1 - from.1);
                    if shift {
                        if d.0.abs() > d.1.abs() { d.1 = 0.0 } else { d.0 = 0.0 }
                    }
                    if self.snap > 0.0 && let Some(o) = orig.first() {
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

        if resp.drag_stopped() {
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
                        doc.touched();
                    }
                }
                _ => {}
            }
            self.rubber = None;
        }

        if resp.clicked() && *tool == Tool::Select && !placed {
            let m = to_m(resp.interact_pointer_pos().unwrap_or(rect.center()));
            match doc.pick(m, tol) {
                Some(id) if shift => {
                    if let Some(i) = doc.selected.iter().position(|&s| s == id) {
                        doc.selected.remove(i);
                    } else {
                        doc.selected.push(id);
                    }
                }
                Some(id) => doc.selected = vec![id],
                None if !shift => doc.selected.clear(),
                None => {}
            }
            doc.touched();
        }
        if resp.double_clicked() && *tool == Tool::Select && !placed && doc.pick(to_m(resp.interact_pointer_pos().unwrap_or(rect.center())), tol).is_none() {
            self.refit();
        }

        // keys, while the pointer is over the view
        if resp.hovered() || resp.has_focus() {
            let (del, arrows, esc) = ui.input(|i| {
                let step = if i.modifiers.shift { 10.0 } else { 1.0 };
                let mut d = (0.0, 0.0);
                if i.key_pressed(egui::Key::ArrowLeft) { d.0 -= step }
                if i.key_pressed(egui::Key::ArrowRight) { d.0 += step }
                if i.key_pressed(egui::Key::ArrowUp) { d.1 -= step }
                if i.key_pressed(egui::Key::ArrowDown) { d.1 += step }
                (false, d, i.key_pressed(egui::Key::Escape))
            });
            if del {
                doc.delete_selected();
                changed = true;
            }
            if arrows != (0.0, 0.0) && !doc.selected.is_empty() {
                doc.checkpoint();
                doc.nudge(arrows);
                changed = true;
            }
            if esc {
                doc.selected.clear();
                *tool = Tool::Select;
            }
        }
        if self.rubber.is_some() || !matches!(self.drag, Drag::None) {
            ui.ctx().request_repaint();
        }
        changed
    }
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
        if h.0 < 0 { x0 = x1 - w } else { x1 = x0 + w }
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
}

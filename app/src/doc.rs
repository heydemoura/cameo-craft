//! The design document: shapes on the mat, the selection and undo.
//!
//! Every shape keeps its outline once, in its own units (`base`), and a box
//! on the mat it is fitted to (`x`, `y`, `w`, `h`), turned by `rot` degrees
//! about the box centre and optionally mirrored. Moving, resizing, turning
//! and mirroring only edit the box, so nothing degrades with repeated edits.

use crate::laser_setup::LaserSetup;
use crate::layers::Layers;

/// A point in millimetres: x to the right, y down, (0,0) at the mat's top-left.
pub type Pt = (f64, f64);
/// A polyline; closed when its last point equals its first.
pub type Contour = Vec<Pt>;

/// What a shape was made as: decides its name and how it redraws.
#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    Rect,
    Ellipse,
    Line,
    Polygon(u32),
    Star(u32),
    Imported(String),
    /// The result of an operation (weld, offset…), named after it.
    Path(String),
    /// Text in an installed font; its outline is redone when it changes.
    Text(crate::text::TextSpec),
    /// A traced picture; its outline is redone when a trace setting changes.
    Trace(crate::trace::TraceSpec),
    /// A picture placed for printing (an image or a PDF page); never cut.
    Picture(crate::picture::PictureSpec),
}

impl Kind {
    pub fn name(&self) -> String {
        match self {
            Kind::Rect => "Rectangle".into(),
            Kind::Ellipse => "Ellipse".into(),
            Kind::Line => "Line".into(),
            Kind::Polygon(n) => format!("Polygon ({n} sides)"),
            Kind::Star(n) => format!("Star ({n} points)"),
            Kind::Imported(f) | Kind::Path(f) => f.clone(),
            Kind::Trace(t) if t.mode == crate::trace::TraceMode::Silhouettes => format!("Silhouette of {}", t.name),
            Kind::Trace(t) => format!("Trace of {}", t.name),
            Kind::Picture(p) => p.name.clone(),
            Kind::Text(t) => {
                let first = t.text.lines().next().unwrap_or("");
                let short: String = first.chars().take(24).collect();
                format!("Text \u{201c}{short}{}\u{201d}", if short.len() < t.text.len() { "\u{2026}" } else { "" })
            }
        }
    }

    /// The outline in a unit box (0..1), for the drawn kinds.
    pub fn outline(&self) -> Vec<Contour> {
        use std::f64::consts::{FRAC_PI_2, TAU};
        let ring = |n: u32, r: &dyn Fn(u32) -> f64| -> Contour {
            let mut c: Contour = (0..n)
                .map(|i| {
                    let a = i as f64 / n as f64 * TAU - FRAC_PI_2;
                    let k = r(i);
                    (0.5 + 0.5 * k * a.cos(), 0.5 + 0.5 * k * a.sin())
                })
                .collect();
            c.push(c[0]);
            c
        };
        match self {
            Kind::Rect => vec![vec![(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0), (0.0, 0.0)]],
            Kind::Ellipse => vec![ring(96, &|_| 1.0)],
            Kind::Line => vec![vec![(0.0, 0.0), (1.0, 1.0)]],
            Kind::Polygon(n) => vec![ring((*n).max(3), &|_| 1.0)],
            Kind::Star(n) => vec![ring((*n).max(3) * 2, &|i| if i % 2 == 0 { 1.0 } else { 0.45 })],
            Kind::Imported(_) | Kind::Path(_) | Kind::Text(_) | Kind::Trace(_) | Kind::Picture(_) => vec![],
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Shape {
    pub id: u64,
    pub kind: Kind,
    /// Outline in its own units; `bounds` is its box.
    pub base: Vec<Contour>,
    bounds: (Pt, Pt),
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    /// Degrees, clockwise on screen, about the box centre.
    pub rot: f64,
    pub flip_x: bool,
    pub flip_y: bool,
    /// What the machine does with this shape.
    pub output: Output,
    /// Print colours. None omits that channel independently of the machine output.
    pub fill: Option<Rgb>,
    pub line: Option<Rgb>,
    /// The groups it belongs to, outermost first (empty: not grouped).
    pub group: Vec<u64>,
}

/// An sRGB colour, 8 bits a channel.
pub type Rgb = [u8; 3];
/// Printable black from the Style palette.
pub const INK: Rgb = [0x1F; 3];

/// Which colour of a shape: its fill or its line.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Channel {
    #[default]
    Fill,
    Line,
}

impl Shape {
    pub fn color(&self, c: Channel) -> Option<Rgb> {
        match c {
            Channel::Fill => self.fill,
            Channel::Line => self.line,
        }
    }
    pub fn set_color(&mut self, c: Channel, v: Option<Rgb>) {
        match c {
            Channel::Fill => self.fill = v,
            Channel::Line => self.line = v,
        }
    }
}

impl Doc {
    /// The distinct colours the document uses on `c`, in stack order.
    pub fn colors(&self, c: Channel) -> Vec<Rgb> {
        let mut out: Vec<Rgb> = vec![];
        for s in &self.shapes {
            if let Some(v) = s.color(c)
                && !out.contains(&v)
            {
                out.push(v);
            }
        }
        out
    }

    /// Selects the shapes whose `c` colour is `v` (with their outer groups);
    /// `add` keeps the current selection. Returns how many leaves matched;
    /// none leaves the selection alone.
    pub fn select_by_color(&mut self, c: Channel, v: Option<Rgb>, add: bool) -> usize {
        let hits: Vec<u64> = self.shapes.iter().filter(|s| self.in_scope(s) && s.color(c) == v).map(|s| s.id).collect();
        if hits.is_empty() {
            return 0;
        }
        if !add {
            self.selected.clear();
        }
        for id in &hits {
            if !self.selected.contains(id) {
                self.selected.push(*id);
            }
        }
        self.complete_groups();
        self.touched();
        hits.len()
    }

    /// Sets the selection's `c` colour, one undo step.
    pub fn set_selection_color(&mut self, c: Channel, v: Option<Rgb>) {
        if self.selection().all(|s| s.color(c) == v) {
            return;
        }
        self.checkpoint();
        for s in self.selection_mut() {
            s.set_color(c, v);
        }
        self.touched();
    }
}

/// What the machine does with a shape: cut it with the blade in holder 1,
/// draw it with a pen in holder 2, or leave it (shown, never sent).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum Output {
    #[default]
    Cut,
    Sketch,
    Skip,
}

impl Output {
    pub fn label(self) -> &'static str {
        match self {
            Output::Cut => "Cut · 1",
            Output::Sketch => "Sketch · 2",
            Output::Skip => "Skip",
        }
    }

    /// The output of a shape made from several: the first that reaches the
    /// machine wins, cut before sketch.
    pub fn merge(all: impl IntoIterator<Item = Output>) -> Output {
        let all: Vec<Output> = all.into_iter().collect();
        [Output::Cut, Output::Sketch].into_iter().find(|o| all.contains(o)).unwrap_or(Output::Skip)
    }
}

pub fn bounds(cs: &[Contour]) -> Option<(Pt, Pt)> {
    let mut it = cs.iter().flatten();
    let first = *it.next()?;
    Some(it.fold((first, first), |(lo, hi), &(x, y)| ((lo.0.min(x), lo.1.min(y)), (hi.0.max(x), hi.1.max(y)))))
}

impl Shape {
    /// A shape whose outline `base` is placed at its own size and position.
    pub fn new(id: u64, kind: Kind, base: Vec<Contour>) -> Option<Shape> {
        let b = bounds(&base)?;
        let (fill, line, output) = match &kind {
            Kind::Text(_) => (Some(INK), None, Output::Cut),
            Kind::Picture(_) => (None, None, Output::Skip),
            _ => (None, Some(INK), Output::Cut),
        };
        Some(Shape {
            id,
            kind,
            base,
            bounds: b,
            x: b.0.0,
            y: b.0.1,
            w: b.1.0 - b.0.0,
            h: b.1.1 - b.0.1,
            rot: 0.0,
            flip_x: false,
            flip_y: false,
            output,
            fill,
            line,
            group: vec![],
        })
    }

    pub fn has_artwork(&self) -> bool {
        matches!(self.kind, Kind::Picture(_))
            || self.line.is_some()
            || (self.fill.is_some() && self.base.iter().any(|c| c.len() > 2 && c.first() == c.last()))
    }

    /// Map pixel outlines through the original image transform. Trimming white
    /// margins changes the bounding box, but must not move the traced artwork.
    pub fn retrace(&mut self, spec: crate::trace::TraceSpec, base: Vec<Contour>) {
        let Some((lo, hi)) = bounds(&base) else { return };
        let (a, b) = if matches!(self.kind, Kind::Picture(_)) {
            ((0., 0.), (spec.picture.0.width as f64, spec.picture.0.height as f64))
        } else {
            self.bounds
        };
        let sx = self.w / (b.0 - a.0).max(f64::EPSILON);
        let sy = self.h / (b.1 - a.1).max(f64::EPSILON);
        let dx = (lo.0 + hi.0 - a.0 - b.0) * sx / 2.;
        let dy = (lo.1 + hi.1 - a.1 - b.1) * sy / 2.;
        let (x, y) = self.center();
        let center = self.turn((if self.flip_x { x - dx } else { x + dx }, if self.flip_y { y - dy } else { y + dy }));
        self.w = (hi.0 - lo.0) * sx;
        self.h = (hi.1 - lo.1) * sy;
        self.x = center.0 - self.w / 2.;
        self.y = center.1 - self.h / 2.;
        self.kind = Kind::Trace(spec);
        self.bounds = (lo, hi);
        self.base = base;
    }

    pub fn is_cut(&self) -> bool {
        self.output == Output::Cut && !matches!(self.kind, Kind::Picture(_))
    }

    pub fn padded(&self) -> bool {
        self.is_cut() && matches!(&self.kind, Kind::Trace(t) if t.padding.mm > 0.)
    }

    /// Only the blade path is padded. Keep the ink, selection bounds and
    /// original pixel outlines unchanged, including after repeated edits.
    pub fn cut_paths(&self) -> Result<Vec<Contour>, String> {
        let Kind::Trace(t) = &self.kind else { return Ok(self.world()) };
        if !self.padded() {
            return Ok(self.world());
        }
        let ((x0, y0), (x1, y1)) = self.bounds;
        let sx = self.w / (x1 - x0);
        let sy = self.h / (y1 - y0);
        let local = self.base.iter().map(|c| {
            c.iter().map(|&(x, y)| ((x - x0) * sx, (y - y0) * sy)).collect()
        }).collect();
        let mut paths = t.padding.paths(local, t.mode)
            .ok_or_else(|| format!("Could not pad {}. Reduce Cut padding or set it to 0 mm.", self.name()))?;
        for p in paths.iter_mut().flatten() {
            let x = if self.flip_x { self.w - p.0 } else { p.0 };
            let y = if self.flip_y { self.h - p.1 } else { p.1 };
            *p = self.turn((self.x + x, self.y + y));
        }
        Ok(paths)
    }

    /// A drawn kind fitted to a box.
    pub fn drawn(id: u64, kind: Kind, x: f64, y: f64, w: f64, h: f64) -> Shape {
        let mut s = Shape::new(id, kind.clone(), kind.outline()).expect("drawn kinds have outlines");
        (s.x, s.y, s.w, s.h) = (x, y, w, h);
        s
    }

    pub fn name(&self) -> String {
        self.kind.name()
    }

    /// A new outline for the same shape (edited text): keeps the box's
    /// top-left and its scale, so a resized text stays resized.
    pub fn rebase(&mut self, base: Vec<Contour>) -> bool {
        let Some(b) = bounds(&base) else { return false };
        let (ow, oh) = (self.bounds.1.0 - self.bounds.0.0, self.bounds.1.1 - self.bounds.0.1);
        let sx = if ow > 1e-9 { self.w / ow } else { 1.0 };
        let sy = if oh > 1e-9 { self.h / oh } else { 1.0 };
        self.base = base;
        self.bounds = b;
        self.w = (b.1.0 - b.0.0) * sx;
        self.h = (b.1.1 - b.0.1) * sy;
        true
    }

    /// An outline already shaped in page units replaces its transform.
    pub(crate) fn place_outline(&mut self, base: Vec<Contour>) {
        let Some((lo, hi)) = bounds(&base) else { return };
        self.bounds = (lo, hi);
        self.base = base;
        (self.x, self.y) = lo;
        self.w = hi.0 - lo.0;
        self.h = hi.1 - lo.1;
        self.rot = 0.0;
        self.flip_x = false;
        self.flip_y = false;
    }

    pub fn center(&self) -> Pt {
        (self.x + self.w / 2.0, self.y + self.h / 2.0)
    }

    /// Box-local point (unrotated, on the mat) → mat point.
    pub fn turn(&self, p: Pt) -> Pt {
        rotate(p, self.center(), self.rot)
    }

    /// The outline on the mat.
    pub fn world(&self) -> Vec<Contour> {
        let (b0, b1) = self.bounds;
        let (bw, bh) = (b1.0 - b0.0, b1.1 - b0.1);
        self.base
            .iter()
            .map(|c| {
                c.iter()
                    .map(|&(px, py)| {
                        let mut u = if bw > 0.0 { (px - b0.0) / bw } else { 0.5 };
                        let mut v = if bh > 0.0 { (py - b0.1) / bh } else { 0.5 };
                        if self.flip_x {
                            u = 1.0 - u;
                        }
                        if self.flip_y {
                            v = 1.0 - v;
                        }
                        self.turn((self.x + u * self.w, self.y + v * self.h))
                    })
                    .collect()
            })
            .collect()
    }

    /// The four box corners on the mat (top-left, top-right, bottom-right, bottom-left).
    pub fn corners(&self) -> [Pt; 4] {
        let (x0, y0, x1, y1) = (self.x, self.y, self.x + self.w, self.y + self.h);
        [(x0, y0), (x1, y0), (x1, y1), (x0, y1)].map(|p| self.turn(p))
    }

    /// Axis-aligned bounds of the outline on the mat.
    pub fn world_bounds(&self) -> (Pt, Pt) {
        bounds(&self.world()).unwrap_or(((self.x, self.y), (self.x, self.y)))
    }

    /// Whether `p` lies near an edge or inside the same even-odd region that is printed.
    pub fn hit(&self, p: Pt, tol: f64) -> bool {
        let world = self.world();
        let on_edge = |c: &Contour| c.windows(2).any(|s| seg_dist(p, s[0], s[1]) <= tol);
        world.iter().any(on_edge)
            || world.iter().filter(|c| c.len() > 2 && c.first() == c.last() && inside(p, c)).count() % 2 == 1
            || (self.padded() && self.cut_paths().is_ok_and(|cs| cs.iter().any(on_edge)))
    }
}

pub fn rotate(p: Pt, c: Pt, deg: f64) -> Pt {
    if deg == 0.0 {
        return p;
    }
    let (s, co) = deg.to_radians().sin_cos();
    let (dx, dy) = (p.0 - c.0, p.1 - c.1);
    (c.0 + dx * co - dy * s, c.1 + dx * s + dy * co)
}

fn seg_dist(p: Pt, a: Pt, b: Pt) -> f64 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let l2 = dx * dx + dy * dy;
    let t = if l2 > 0.0 { (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / l2).clamp(0.0, 1.0) } else { 0.0 };
    let (qx, qy) = (a.0 + t * dx, a.1 + t * dy);
    ((p.0 - qx).powi(2) + (p.1 - qy).powi(2)).sqrt()
}

pub(crate) fn inside(p: Pt, c: &[Pt]) -> bool {
    let mut odd = false;
    for s in c.windows(2) {
        let (a, b) = (s[0], s[1]);
        if (a.1 > p.1) != (b.1 > p.1) && p.0 < a.0 + (p.1 - a.1) / (b.1 - a.1) * (b.0 - a.0) {
            odd = !odd;
        }
    }
    odd
}

/// The document: shapes in drawing order (last is on top), selection, undo.
#[derive(Default)]
pub struct Doc {
    pub shapes: Vec<Shape>,
    pub selected: Vec<u64>,
    /// The group currently open for editing. View state only.
    pub(super) scope: Vec<u64>,
    pub(crate) layers: Layers,
    pub(crate) laser: LaserSetup,
    pub(crate) mat_photo: Option<crate::mat_photo::Reference>,
    next_id: u64,
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    /// Bumped on every change, so views can tell when to re-read.
    pub revision: u64,
}

struct Snapshot {
    laser: LaserSetup,
    mat_photo: Option<crate::mat_photo::Reference>,
    shapes: Vec<Shape>,
    selected: Vec<u64>,
    layers: Layers,
}

impl Doc {
    /// Start a new editing history after loading a project. Group and shape
    /// identifiers share one counter, including groups above the last shape.
    pub fn from_shapes(shapes: Vec<Shape>) -> Self {
        let next_id = shapes.iter().flat_map(|s| std::iter::once(&s.id).chain(&s.group)).copied().max().unwrap_or(0);
        Self { shapes, next_id, ..Self::default() }
    }

    pub fn next_id(&mut self) -> u64 {
        self.next_id += 1;
        self.next_id
    }

    /// Saves the current state as an undo step. Call before an edit.
    pub fn checkpoint(&mut self) {
        self.undo.push(Snapshot {
            laser: self.laser.clone(),
            mat_photo: self.mat_photo.clone(),
            shapes: self.shapes.clone(),
            selected: self.selected.clone(),
            layers: self.live_layers(),
        });
        if self.undo.len() > 200 {
            self.undo.remove(0);
        }
        self.redo.clear();
        self.revision += 1;
    }

    /// How many undo steps there are, to fold later ones into one.
    pub fn undo_depth(&self) -> usize {
        self.undo.len()
    }

    /// Drops undo steps made after depth `n`, so they undo together with step `n`.
    pub fn merge_undo_to(&mut self, n: usize) {
        self.undo.truncate(n);
    }

    pub fn touched(&mut self) {
        self.revision += 1;
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub fn undo(&mut self) {
        if let Some(s) = self.undo.pop() {
            let previous = self.restore(s);
            self.redo.push(previous);
        }
    }

    pub fn redo(&mut self) {
        if let Some(s) = self.redo.pop() {
            let previous = self.restore(s);
            self.undo.push(previous);
        }
    }

    fn restore(&mut self, snapshot: Snapshot) -> Snapshot {
        let previous = Snapshot {
            laser: std::mem::replace(&mut self.laser, snapshot.laser),
            mat_photo: std::mem::replace(&mut self.mat_photo, snapshot.mat_photo),
            shapes: std::mem::replace(&mut self.shapes, snapshot.shapes),
            selected: std::mem::replace(&mut self.selected, snapshot.selected),
            layers: std::mem::replace(&mut self.layers, snapshot.layers),
        };
        self.reconcile_scope();
        let order = self.selected.clone();
        self.complete_groups();
        if order.len() == self.selected.len() && order.iter().all(|id| self.selected.contains(id)) {
            self.selected = order;
        }
        self.touched();
        previous
    }

    pub fn add(&mut self, s: Shape) {
        self.checkpoint();
        self.selected = vec![s.id];
        self.insert_in_scope(self.append_index(), s);
    }

    pub(super) fn in_scope(&self, shape: &Shape) -> bool {
        shape.group.starts_with(&self.scope)
    }

    pub(super) fn insert_in_scope(&mut self, at: usize, mut shape: Shape) {
        shape.group.splice(..0, self.scope.iter().copied());
        self.shapes.insert(at, shape);
    }

    pub(super) fn append_index(&self) -> usize {
        self.shapes.iter().rposition(|shape| self.in_scope(shape)).map_or(self.shapes.len(), |last| last + 1)
    }

    pub fn is_selected(&self, id: u64) -> bool {
        self.selected.contains(&id)
    }

    pub fn selection(&self) -> impl Iterator<Item = &Shape> {
        self.shapes.iter().filter(|s| self.selected.contains(&s.id))
    }

    pub fn selection_mut(&mut self) -> impl Iterator<Item = &mut Shape> {
        let sel = self.selected.clone();
        self.shapes.iter_mut().filter(move |s| sel.contains(&s.id))
    }

    /// Bounds of the selected shapes on the mat.
    pub fn selection_bounds(&self) -> Option<(Pt, Pt)> {
        self.selection_bounds_where(|_| true)
    }

    pub(crate) fn selection_bounds_where(&self, include: impl Fn(&Shape) -> bool) -> Option<(Pt, Pt)> {
        let points: Contour = self.selection().filter(|shape| include(shape)).flat_map(|shape| {
            let (lo, hi) = shape.world_bounds();
            [lo, hi]
        }).collect();
        bounds(&[points])
    }

    pub fn delete_selected(&mut self) {
        if self.selected.is_empty() {
            return;
        }
        self.checkpoint();
        let sel = std::mem::take(&mut self.selected);
        self.laser.detach(&sel);
        self.shapes.retain(|s| !sel.contains(&s.id));
        self.reconcile_scope();
    }

    /// A copy of the shapes and selection with no history, to preview an
    /// operation on without touching the document.
    pub fn scratch(&self) -> Doc {
        Doc {
            shapes: self.shapes.clone(), selected: self.selected.clone(), scope: self.scope.clone(),
            layers: self.layers.clone(), mat_photo: self.mat_photo.clone(), laser: self.laser.clone(),
            next_id: self.next_id, ..Doc::default()
        }
    }

    /// Installs a reviewed scratch edit as a single step. The caller has
    /// already checked that the document and selection still match.
    pub(crate) fn accept_preview(&mut self, draft: Doc) {
        self.checkpoint();
        self.shapes = draft.shapes;
        self.layers = draft.layers;
        self.laser = draft.laser;
        self.selected = draft.selected;
        self.next_id = self.next_id.max(draft.next_id);
        self.reconcile_scope();
    }

    /// Clipboard and duplicate sources belong to the units relative to the
    /// current group. The enclosing group is supplied at insertion time.
    pub(super) fn copy_selection(&self) -> Vec<Shape> {
        self.selection().cloned().map(|mut shape| {
            if shape.group.starts_with(&self.scope) {
                shape.group.drain(..self.scope.len());
            }
            shape
        }).collect()
    }

    /// Copies with new ids and new groups, so copies never join the originals' groups.
    pub fn fresh_copies(&mut self, shapes: &[Shape]) -> Vec<Shape> {
        let layers = self.layers_for(shapes);
        self.fresh_copies_from(shapes, &layers, None)
    }

    pub(crate) fn fresh_copies_from(
        &mut self, shapes: &[Shape], layers: &Layers, clipboard: Option<&LaserSetup>,
    ) -> Vec<Shape> {
        let mut regroup = std::collections::HashMap::new();
        let mut ids = std::collections::HashMap::new();
        let mut copies: Vec<_> = shapes
            .iter()
            .cloned()
            .map(|mut s| {
                let layer = layers.get(&s.id);
                let id = self.next_id();
                ids.insert(s.id, id);
                s.id = id;
                if let Some(layer) = layer {
                    self.layers.insert(s.id, layer.clone());
                }
                for g in &mut s.group {
                    *g = *regroup.entry(*g).or_insert_with(|| {
                        let id = self.next_id();
                        if let Some(layer) = layers.get(g) {
                            self.layers.insert(id, layer.clone());
                        }
                        id
                    });
                }
                s
            })
            .collect();
        if let Some(source) = clipboard {
            self.laser.paste(source, &ids);
        }
        for copy in &mut copies {
            if let Kind::Text(spec) = &mut copy.kind
                && let Some(fit) = &mut spec.path
            {
                fit.guide = fit.guide.and_then(|id| ids.get(&id).copied());
            }
        }
        copies
    }

    /// Adds `copies` on top and selects them (no undo step: the caller makes one).
    pub fn push_selected(&mut self, mut copies: Vec<Shape>) {
        self.selected = copies.iter().map(|s| s.id).collect();
        for shape in &mut copies {
            shape.group.splice(..0, self.scope.iter().copied());
        }
        let at = self.append_index();
        self.shapes.splice(at..at, copies);
        self.revision += 1;
    }

    pub fn duplicate_selected(&mut self) {
        if self.selected.is_empty() || !self.laser.can_duplicate(&self.selected, 1) {
            return;
        }
        self.checkpoint();
        let sel = self.copy_selection();
        let mut copies = self.fresh_copies(&sel);
        for s in &mut copies {
            s.x += 5.0;
            s.y += 5.0;
        }
        self.laser.duplicate(&sel, &copies);
        self.push_selected(copies);
    }

    /// Mirrors the selection across its own centre line.
    pub fn mirror_selected(&mut self, horizontal: bool) {
        let Some((lo, hi)) = self.selection_bounds() else { return };
        self.checkpoint();
        let mid = ((lo.0 + hi.0) / 2.0, (lo.1 + hi.1) / 2.0);
        for s in self.selection_mut() {
            let c = s.center();
            if horizontal {
                s.flip_x = !s.flip_x;
                s.x = 2.0 * mid.0 - c.0 - s.w / 2.0;
            } else {
                s.flip_y = !s.flip_y;
                s.y = 2.0 * mid.1 - c.1 - s.h / 2.0;
            }
            s.rot = -s.rot;
        }
    }

    /// Moves the selection by `d` mm.
    pub fn nudge(&mut self, d: Pt) {
        for s in self.selection_mut() {
            s.x += d.0;
            s.y += d.1;
        }
        self.revision += 1;
    }

    pub fn select_all(&mut self) {
        self.selected = self.shapes.iter().filter(|s| self.in_scope(s)).map(|s| s.id).collect();
        if self.layers.values().any(|layer| layer.locked) {
            self.complete_groups();
        }
        self.revision += 1;
    }

    /// Brings the selection to the front (`true`) or sends it to the back.
    pub fn restack(&mut self, front: bool) {
        if self.selected.is_empty() {
            return;
        }
        self.checkpoint();
        let sel = self.selected.clone();
        let (mut picked, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut self.shapes).into_iter().partition(|s| sel.contains(&s.id));
        self.shapes = if front {
            let mut v = rest;
            v.append(&mut picked);
            v
        } else {
            picked.extend(rest);
            picked
        };
    }

    /// The outlines the blade follows, top to bottom of the drawing order.
    pub fn cut_contours(&self) -> Vec<Contour> {
        CutFilter::All.paths(self)
    }
}

/// A temporary choice for a single material. Never part of saved artwork.
/// Waiting for a swatch must yield no paths. A missing fill or line is itself
/// a valid swatch, distinct from this waiting state.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CutFilter {
    #[default]
    All,
    Choose(Channel),
    One(Channel, Option<Rgb>),
}

impl CutFilter {
    pub(super) fn includes(self, shape: &Shape) -> bool {
        shape.is_cut() && match self {
            Self::All => true,
            Self::Choose(_) => false,
            Self::One(channel, colour) => shape.color(channel) == colour,
        }
    }

    pub fn shapes(self, doc: &Doc) -> impl Iterator<Item = &Shape> {
        doc.shapes.iter().filter(move |shape| self.includes(shape))
    }

    pub fn paths(self, doc: &Doc) -> Vec<Contour> {
        // Never preview or send a partial job when any offset failed.
        self.try_paths(doc).unwrap_or_default()
    }

    pub fn try_paths(self, doc: &Doc) -> Result<Vec<Contour>, String> {
        let mut paths = vec![];
        for shape in self.shapes(doc) {
            paths.extend(shape.cut_paths()?);
        }
        Ok(paths)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_select_and_never_change_output() {
        let mut d = Doc::default();
        for x in [0.0, 20.0, 40.0] {
            let id = d.next_id();
            d.shapes.push(Shape::drawn(id, Kind::Rect, x, 0.0, 10.0, 10.0));
        }
        let red = [200, 30, 30];
        d.selected = vec![d.shapes[0].id, d.shapes[2].id];
        d.set_selection_color(Channel::Fill, Some(red));
        assert_eq!(d.colors(Channel::Fill), vec![red]);
        assert_eq!(d.cut_contours().len(), 3, "colour never changes output");
        d.selected.clear();
        assert_eq!(d.select_by_color(Channel::Fill, Some(red), false), 2);
        assert_eq!(d.selected.len(), 2);
        assert_eq!(d.select_by_color(Channel::Line, Some(red), false), 0);
        assert_eq!(d.selected.len(), 2, "no match leaves the selection");
        d.undo();
        assert!(d.shapes.iter().all(|s| s.fill.is_none()));
    }

    #[test]
        fn only_cut_shapes_reach_the_blade() {
        let mut d = Doc::default();
        for (x, o) in [(0.0, Output::Cut), (20.0, Output::Sketch), (40.0, Output::Skip)] {
            let id = d.next_id();
            let mut s = Shape::drawn(id, Kind::Rect, x, 0.0, 10.0, 10.0);
            s.output = o;
            d.shapes.push(s);
        }
        let cs = d.cut_contours();
        assert_eq!(cs.len(), 1);
        assert!(cs[0].iter().all(|p| p.0 <= 10.0));
        assert_eq!(Output::merge([Output::Skip, Output::Sketch]), Output::Sketch);
        assert_eq!(Output::merge([Output::Sketch, Output::Cut]), Output::Cut);
        assert_eq!(Output::merge([Output::Skip]), Output::Skip);
    }

    #[test]
    fn mirror_keeps_selection_in_place() {
        let mut d = Doc::default();
        let id = d.next_id();
        d.add(Shape::drawn(id, Kind::Line, 10.0, 10.0, 20.0, 10.0));
        let before = d.selection_bounds().unwrap();
        d.mirror_selected(true);
        let after = d.selection_bounds().unwrap();
        assert!((before.0.0 - after.0.0).abs() < 1e-9 && (before.1.1 - after.1.1).abs() < 1e-9);
        // the line now runs the other way: its first point is at the right
        assert!(d.shapes[0].world()[0][0].0 > d.shapes[0].world()[0][1].0);
    }

    #[test]
    fn rotated_hit_follows_the_outline() {
        let mut s = Shape::drawn(1, Kind::Rect, 0.0, 0.0, 40.0, 4.0);
        assert!(s.hit((38.0, 2.0), 0.5));
        s.rot = 90.0;
        assert!(!s.hit((38.0, 2.0), 0.5), "turned upright, its far end moved away");
        assert!(s.hit((20.0, 20.0), 0.5));
    }

    #[test]
    fn undo_redo_round_trip() {
        let mut d = Doc::default();
        let id = d.next_id();
        d.add(Shape::drawn(id, Kind::Rect, 0.0, 0.0, 10.0, 10.0));
        d.delete_selected();
        assert!(d.shapes.is_empty());
        d.undo();
        assert_eq!(d.shapes.len(), 1);
        d.redo();
        assert!(d.shapes.is_empty());
    }
}

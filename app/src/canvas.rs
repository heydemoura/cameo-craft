//! The design page and the cutting mat each have their own Craft Canvas. Its view, rulers, grid and gestures share one
//! transform from document millimetres to screen points.

mod freehand;
pub(crate) mod points;

use crate::doc::{Contour, Doc, Kind, Pt, Shape, rotate};
use std::sync::Arc;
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
use craft::ui::primitives::{DataWidth, HandleShape, PaintShape, StrokeWidth};
use craft::ui::runtime::env::{Env, UnitKind, with_env};
use craft::ui::runtime::{cursor, keys, measure, pointer};
use craft::ui::style::{DataColor, StateSet, rgba_color};

const MM_PER_INCH: f64 = 25.4;
/// Logical screen points per mm at the studio's 100% zoom.
pub const POINTS_PER_MM: f64 = 96.0 / MM_PER_INCH;
const MIN_ZOOM: f64 = 0.02;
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
    #[command(label = "Edit points", icon = "spline", kind = "tool", group = "tools", default = "N")]
    Points,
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
    #[command(label = "Freehand", icon = "pencil", kind = "tool", group = "tools", default = "B")]
    Freehand,
}

impl Tool {
    pub const ALL: [Tool; 10] = [
        Tool::Select, Tool::Pan, Tool::Rect, Tool::Ellipse, Tool::Line, Tool::Polygon, Tool::Star, Tool::Text, Tool::Freehand, Tool::Points,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Tool::Select => "Select",
            Tool::Points => "Edit points",
            Tool::Pan => "Pan",
            Tool::Rect => "Rectangle",
            Tool::Ellipse => "Ellipse",
            Tool::Line => "Line",
            Tool::Polygon => "Polygon",
            Tool::Star => "Star",
            Tool::Text => "Text",
            Tool::Freehand => "Freehand",
        }
    }

    fn kind(self, sides: u32) -> Option<Kind> {
        Some(match self {
            Tool::Rect => Kind::Rect,
            Tool::Ellipse => Kind::Ellipse,
            Tool::Line => Kind::Line,
            Tool::Polygon => Kind::Polygon(sides),
            Tool::Star => Kind::Star(sides),
            Tool::Select | Tool::Points | Tool::Pan | Tool::Text | Tool::Freehand => return None,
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
    Freehand(freehand::Stroke),
    Point(Pt),
}

#[derive(Clone, Copy)]
enum GuideHandle { Start, Baseline }

struct GuideDrag {
    id: u64,
    handle: GuideHandle,
    origin: Pt,
    normal: Pt,
    initial_offset: f64,
    checkpointed: bool,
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
    pub smoothing: f64,
    pub close_path: bool,
    pub points: points::Editor,
    /// The last drag's marquee/new-shape box, drawn while dragging.
    rubber: Option<(Pt, Pt)>,
    /// A text just placed, for the properties panel to focus.
    pub new_text: Option<u64>,
    pub guide_pick: Option<u64>,
    pub photo_hit: Option<Pt>,
    guide_drag: Option<GuideDrag>,
    /// A problem to show in the status bar (e.g. no fonts).
    pub error: Option<String>,
    /// Outlines previewed by a panel (Replicate), drawn faintly; never cut.
    pub ghosts: Vec<Contour>,
    pub edit_overlay: Option<Arc<crate::edit_preview::Overlay>>,
    /// Uploaded pictures, by their raster's address.
    textures: std::collections::HashMap<usize, TextureHandle>,
    bleed_textures: std::collections::HashMap<u64, (Arc<crate::bleed::Ink>, TextureHandle)>,
}

impl Default for View {
    fn default() -> Self {
        Self {
            camera: CanvasView::new(Rect::NOTHING, Point::ZERO, POINTS_PER_MM),
            fitted: true,
            drag: Drag::None,
            pointer: None,
            show_grid: false,
            snap: 0.0,
            sides: 5,
            smoothing: 65.,
            close_path: false,
            points: points::Editor::default(),
            rubber: None,
            new_text: None,
            guide_pick: None,
            photo_hit: None,
            guide_drag: None,
            ghosts: vec![],
            edit_overlay: None,
            textures: Default::default(),
            bleed_textures: Default::default(),
            error: None,
        }
    }
}

pub struct Mat<'a> {
    pub laser: Option<crate::laser::Overlay<'a>>,
    /// Artwork keeps the same physical coordinates in both modes.
    pub page: Pt,
    pub cut_area: Option<Pt>,
    pub inches: bool,
    pub show_artwork: bool,
    pub cut_filter: crate::doc::CutFilter,
    pub mirror_cut: bool,
    pub blade_overlap: f64,
    pub batch: Option<(&'a [Contour], Option<usize>)>,
    pub photo: Option<crate::mat_photo_ui::ViewPhoto<'a>>,
    pub highlight: Option<crate::cut_plan::Row>,
    pub guides: Option<crate::regmarks::Guides>,
    pub edit_preview: bool,
}

impl View {
    pub fn for_cutting() -> Self {
        Self { show_grid: true, ..Self::default() }
    }

    pub fn cancel_gesture(&mut self) {
        self.drag = Drag::None;
        self.rubber = None;
        self.guide_drag = None;
        self.ghosts.clear();
        self.points = points::Editor::default();
        self.pointer = None;
    }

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

    /// Focus an issue's object in the design pane using its document bounds.
    pub fn focus_object(&mut self, ((x, y), (r, b)): (Pt, Pt)) {
        self.cancel_gesture();
        self.camera.center = Point::new((x + r) / 2.0, (y + b) / 2.0);
        let width = f64::from(self.camera.rect.width()).max(160.0);
        let height = f64::from(self.camera.rect.height()).max(120.0);
        let zoom = (width / (r - x).max(16.0)).min(height / (b - y).max(16.0)) * 0.7;
        self.camera.zoom = zoom.clamp(MIN_ZOOM, MAX_ZOOM);
        self.fitted = false;
    }

    fn snap_pt(&self, p: Pt) -> Pt {
        snap_to(self.snap, p)
    }

    /// Shows the view; returns true when the document changed.
    pub fn show(&mut self, ui: &mut Ui, rect: Rect, doc: &mut Doc, mat: &Mat, tool: &mut Tool) -> bool {
        let scheme = mat_zoom(ui.pixels_per_point());
        let preview = mat.cut_area.is_some();
        let (w, h) = mat.cut_area.unwrap_or(mat.page);
        let target = ViewTarget::new(Size::new(w, h)).fit_ceiling(scheme.max_device());
        let (scale, unit, ruler_label) = if mat.inches {
            (1.0 / MM_PER_INCH, UnitKind::Inches, "Page rulers (in)")
        } else {
            (1.0, UnitKind::Millimetres, if preview { "Mat rulers (mm)" } else { "Page rulers (mm)" })
        };
        let axis = RulerText::new(RulerUnits::new(scale, Ticks::decimal(false)).with_labels(TickLabels::Signed), unit);
        let rulers = Rulers::new(ruler_label, Bind::given(Point::ZERO)).interactive(false);
        let mut navigation = NavigationOptions::default();
        navigation.wheel = WheelScheme::Zoom;
        navigation.zoom_at_pointer_off_document = true;
        navigation.overscroll = true;
        let env = Env::of(ui);
        let tokens = &env.tokens;
        let colors = &tokens.color;
        // Paper and ink here are document colours, independent of the shell theme.
        let paper = DataColor::new(rgba_color(Srgba::WHITE.to_rgba()));
        let grid = rgba_color(colors.overlay.grid).linear_multiply(if preview { 0.48 } else { 0.22 });
        let mut frames = Vec::with_capacity(2);
        if preview {
            frames.push(PageFrame::new(target.bounds()).active(true).fill(DataColor::new(rgba_color(colors.surface.lane))));
        }
        let sheet = craft::behavior::kurbo::Rect::new(0.0, 0.0, mat.page.0.min(w), mat.page.1.min(h));
        frames.push(PageFrame::new(sheet).fill(paper));
        let label = if preview { "Cutting mat" } else { "Design page" };
        let shown = with_env(
            ui,
            |scope| {
                scope.values.set(scheme);
            },
            |ui| {
                Canvas::new(label)
                    .document(target)
                    .pasteboard(PasteboardColor::Custom(DataColor::new(rgba_color(colors.surface.control))))
                    .view(Bind::bound(&mut self.camera))
                    .fitted(self.fitted)
                    .navigation(navigation)
                    .keys_to_body(true)
                    .with_rulers(Some(rulers))
                    .rulers(axis, axis)
                    .show_at(ui, rect, |ui, body| {
                        let _ = Pasteboard::new(label, &frames).show_at(ui, body.rect);
                        if self.show_grid {
                            let inch_grid = (preview && mat.laser.is_none()) || mat.inches;
                            let step = if inch_grid { MM_PER_INCH } else { 10.0 };
                            let _ = CanvasGrid::new(if preview { "Mat grid" } else { "Page grid" })
                                .spacing((step, step).into())
                                .subdivisions(if inch_grid { 4 } else { 5 })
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
        if *tool != Tool::Freehand && matches!(self.drag, Drag::Freehand(_)) {
            self.drag = Drag::None;
        }

        // pictures: upload each raster once, drop the ones no longer used
        let mut used = std::collections::HashSet::new();
        let mut used_bleed = std::collections::HashSet::new();
        for shape in &doc.shapes {
            if let Kind::Picture(p) = &shape.kind {
                let key = std::sync::Arc::as_ptr(&p.picture.0) as usize;
                used.insert(key);
                self.textures.entry(key).or_insert_with(|| {
                    let r = &p.picture.0;
                    let image = ColorImage::from_rgba_unmultiplied([r.width as usize, r.height as usize], &r.rgba);
                    ui.ctx().load_texture(format!("picture-{key}"), image, TextureOptions::LINEAR)
                });
                if mat.laser.is_none() && mat.show_artwork && (preview || doc.in_scope(shape) && !doc.hidden(shape))
                    && let Some(ink) = p.bleed.ink(&p.picture, (shape.w, shape.h))
                {
                    used_bleed.insert(shape.id);
                    if self.bleed_textures.get(&shape.id).is_none_or(|(current, _)| !Arc::ptr_eq(current, &ink)) {
                        let pixels = ink.rgba.iter().map(|px| Color32::from_rgba_unmultiplied(232, 157, 37, px[3].min(180))).collect();
                        let overlay = ColorImage::new([ink.width, ink.height], pixels);
                        let tex = ui.ctx().load_texture(format!("print-bleed-{}", shape.id), overlay, TextureOptions::NEAREST);
                        self.bleed_textures.insert(shape.id, (ink, tex));
                    }
                }
            }
        }
        let mut photo_raw = None;
        let mut photo_quad = None;
        if let Some(photo) = &mat.photo {
            let raster = &photo.reference.picture.0;
            let key = Arc::as_ptr(raster) as usize;
            used.insert(key);
            let texture = self.textures.entry(key).or_insert_with(|| {
                let pixels = ColorImage::from_rgba_unmultiplied([raster.width as usize, raster.height as usize], &raster.rgba);
                ui.ctx().load_texture(format!("mat-photo-{key}"), pixels, TextureOptions::LINEAR)
            });
            let (w, h) = photo.reference.size();
            let corners = [(0., 0.), (w, 0.), (w, h), (0., h)];
            if let Some(points) = photo.raw_points {
                let (origin, zoom) = photo.reference.preview_box(mat.page);
                let map = |(x, y): Pt| (origin.0 + x * zoom, origin.1 + y * zoom);
                photo_raw = Some((origin, zoom, (w, h)));
                photo_quad = Some((texture.id(), corners.map(map).map(to_s), points.iter().copied().map(map).map(to_s).collect::<Vec<_>>()));
            } else if let Some(fit) = photo.reference.fit() {
                photo_quad = Some((texture.id(), corners.map(|p| fit.map(p)).map(to_s), vec![]));
            }
        }
        self.textures.retain(|k, _| used.contains(k));
        self.bleed_textures.retain(|id, _| used_bleed.contains(id));
        let single = if doc.selected.len() == 1 { doc.selection().next().filter(|shape| !doc.hidden(shape)).cloned() } else { None };
        let editing = !preview && *tool == Tool::Points;
        let draft = match self.drag {
            Drag::Point(p) if editing => self.points.moved(doc, p),
            _ => None,
        };
        let mut handle_pts = Vec::new();
        let mut rot_handle = None;
        let handles = tokens.size.handle;
        let selected_fit = match single.as_ref() {
            Some(Shape { id, kind: Kind::Text(spec), .. }) if !preview && *tool == Tool::Select
                && self.guide_pick.is_none() && !mat.edit_preview => spec.path.as_ref().map(|fit| (*id, fit)),
            _ => None,
        };
        let track = selected_fit.and_then(|(_, fit)| fit.track());
        let path_handles = match (selected_fit, &track) {
            (Some((_, fit)), Some(track)) => {
                let (start, _) = track.at(fit.start_mm);
                let (base, tangent) = track.at((fit.start_mm + 12.0).min(track.length));
                let normal = (-tangent.1, tangent.0);
                let gap = view.doc_len(handles.md * 1.6);
                let distance = if fit.below { fit.offset_mm + gap } else { -fit.offset_mm - gap };
                let offset = (base.0 + normal.0 * distance, base.1 + normal.1 * distance);
                Some((to_s(start), to_s(base), to_s(offset), normal))
            }
            _ => None,
        };
        space.paint_overlay(ui, |draw, style| {
            if let Some((texture, corners, marks)) = &photo_quad {
                let uv = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
                draw.texture_quad(*corners, *texture, uv);
                if photo_raw.is_some() {
                    let ink = style.color(colors.data.red);
                    for &at in marks {
                        let ring = PaintShape::Circle(at, handles.md * 0.75);
                        draw.stroke(&ring, StrokeWidth::Heavy, paper);
                        draw.stroke(&ring, StrokeWidth::Thick, ink);
                    }
                    return;
                }
            }
            for shape in doc.shapes.iter().filter(|shape| mat.show_artwork && (preview || doc.in_scope(shape) && !doc.hidden(shape))) {
                if let Kind::Picture(p) = &shape.kind
                    && let Some(tex) = self.textures.get(&(std::sync::Arc::as_ptr(&p.picture.0) as usize))
                {
                    let [tl, tr, bl] = crate::bleed::image_corners(shape).map(to_s);
                    let uv = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
                    draw.texture_quad([tl, tr, tr + (bl - tl), bl], tex.id(), uv);
                    if let Some((ink, texture)) = self.bleed_textures.get(&shape.id) {
                        let [tl, tr, bl] = ink.frame(shape).map(to_s);
                        draw.texture_quad([tl, tr, tr + (bl - tl), bl], texture.id(), uv);
                    }
                    continue;
                }
                let world = match &draft {
                    Some(paths) if doc.is_selected(shape.id) => paths.clone(),
                    _ => shape.world(),
                };
                if let Some([r, g, b]) = shape.fill {
                    let fill = DataColor::new(Color32::from_rgb(r, g, b));
                    let mut rings = world.iter().filter(|c| closed(c));
                    if let Some(first) = rings.next() {
                        if rings.next().is_none() {
                            draw.data_fill(&PaintShape::Polygon(first.iter().copied().map(to_s).collect()), fill);
                        } else {
                            draw.data_fill_tiled(&fill_tiles(&world, to_s), fill);
                        }
                    }
                }
                // A colourless outline is still editable but sends no ink to the printer.
                for contour in world {
                    let pts = || contour.iter().copied().map(to_s).collect();
                    if let Some([r, g, b]) = shape.line {
                        let width = DataWidth::points((view.zoom as f32 * 25.4 / 96.0).max(draw.width(StrokeWidth::Thin)));
                        draw.stroke_path(pts(), width, DataColor::new(Color32::from_rgb(r, g, b)));
                    } else if !preview && !shape.padded() && (shape.fill.is_none() || !closed(&contour)) {
                        draw.stroke_path(pts(), StrokeWidth::Hairline, style.color(colors.overlay.grid));
                    }
                }
            }

            if let Some(laser) = &mat.laser {
                let wash = DataColor::new(Color32::from_white_alpha(180));
                let bed = Rect::from_min_max(to_s((0., 0.)), to_s(mat.page));
                draw.data_fill(&PaintShape::Rect(bed, CornerRadius::ZERO), wash);
                for shape in doc.selection() {
                    for path in shape.world() {
                        let pts: Vec<_> = path.into_iter().map(to_s).collect();
                        draw.dashed(&pts, draw.dashes(), StrokeWidth::Heavy, DataColor::new(Color32::from_rgb(15, 132, 132)));
                    }
                }
                let stride = laser.moves.len().div_ceil(35_000).max(1);
                for (i, m) in laser.moves.iter().enumerate() {
                    if m.from == m.to || (stride > 1 && i % stride != 0 && !m.rapid) { continue; }
                    let pts = [to_s(m.from), to_s(m.to)];
                    if !Rect::from_two_pos(pts[0], pts[1]).expand(3.).intersects(draw.clip_rect()) { continue; }
                    if m.power == 0 {
                        if laser.travel {
                            draw.dashed(&pts, draw.dashes(), StrokeWidth::Thin, DataColor::new(Color32::from_rgb(95, 109, 122)));
                        }
                    } else {
                        let ink = if laser.cuts.contains(&m.op) { Color32::from_rgb(187, 39, 53) }
                            else { Color32::from_rgb(26, 74, 146) };
                        draw.stroke_path(pts.to_vec(), StrokeWidth::Thick, DataColor::new(ink));
                    }
                }
                return;
            }
            if preview {
                // Use the very same transformed contours as Send. The light keyline
                // separates the path from artwork, even when its own stroke is red.
                if mat.show_artwork {
                    let wash = DataColor::new(rgba_color(Srgba::WHITE.to_rgba()).linear_multiply(0.52));
                    let bounds = Rect::from_min_max(to_s((0.0, 0.0)), to_s((sheet.x1, sheet.y1)));
                    draw.data_fill(&PaintShape::Rect(bounds, CornerRadius::ZERO), wash);
                }
                use crate::cut_plan::Row;
                let active = matches!(mat.highlight, Some(Row::Pass(_)));
                let reference = mat.highlight.filter(|row| !matches!(row, Row::Pass(_)));
                let regular;
                let (paths, index) = match mat.batch {
                    Some(batch) => batch,
                    None => {
                        regular = crate::cut_plan::paths(doc, mat.cut_filter, mat.mirror_cut).unwrap_or_default();
                        (&regular[..], None)
                    }
                };
                for (i, path) in paths.iter().enumerate() {
                    let pts: Vec<_> = cameo5a::job::with_overlap(path, mat.blade_overlap).into_iter().map(to_s).collect();
                    let width = if active || index == Some(i) { StrokeWidth::Heavy }
                        else if reference.is_some() || index.is_some() { StrokeWidth::Thin } else { StrokeWidth::Thick };
                    draw.stroke_path(pts.clone(), StrokeWidth::Heavy, paper);
                    draw.stroke_path(pts, width, style.color(colors.data.red));
                }
                if let Some(row) = reference {
                    let ink = DataColor::new(Color32::from_rgb(30, 64, 131));
                    for contour in crate::cut_plan::reference_paths(row, doc, mat.cut_filter) {
                        let pts: Vec<_> = contour.into_iter().map(to_s).collect();
                        draw.dashed(&pts, draw.dashes(), StrokeWidth::Heavy, paper);
                        draw.dashed(&pts, draw.dashes(), StrokeWidth::Thick, ink);
                    }
                }
            }
            // Show the selected cut line in Design so edits to its mode and
            // padding can be compared with the artwork on the same canvas.
            for shape in doc.shapes.iter().filter(|s| {
                !preview && doc.in_scope(s) && !doc.hidden(s) && (s.padded() || (s.is_cut() && doc.is_selected(s.id) && matches!(s.kind, Kind::Trace(_))))
            }) {
                match shape.cut_paths() {
                    Ok(paths) => for path in paths {
                        draw.stroke_path(path.into_iter().map(to_s).collect(), StrokeWidth::Thin, style.color(colors.data.red));
                    },
                    Err(_) => for path in shape.world() {
                        draw.stroke_path(path.into_iter().map(to_s).collect(), StrokeWidth::Hairline, style.color(colors.overlay.grid));
                    },
                }
            }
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
            }
            // The printed corners stay visible with artwork hidden. In Cut
            // Preview, reserve red for actual cut paths, never the page border.
            if let Some(guides) = mat.guides {
                // Align thin marks with device pixels at fit zoom.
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
                    if preview {
                        let border = DataColor::new(rgba_color(Srgba::BLACK.to_rgba()).linear_multiply(0.48));
                        draw.stroke_path(ends.to_vec(), StrokeWidth::Hairline, border);
                    } else {
                        draw.stroke_path(ends.to_vec(), StrokeWidth::Hairline, style.color(colors.data.red));
                    }
                }
                let stroke = DataWidth::points(width.max(pixel));
                let ink = DataColor::new(rgba_color(Srgba::BLACK.to_rgba()));
                for corner in corners {
                    draw.stroke_path(corner.to_vec(), stroke, ink);
                }
            }
            if preview {
                return;
            }
            let accent = style.color(colors.overlay.line);
            for contour in &self.ghosts {
                draw.stroke_path(contour.iter().copied().map(to_s).collect(), StrokeWidth::Thin, accent);
            }
            if let Some(overlay) = &self.edit_overlay {
                for contour in &overlay.paths {
                    draw.stroke_path(contour.iter().copied().map(to_s).collect(), StrokeWidth::Thick, accent);
                }
                let warning = style.color(colors.data.red);
                for contour in &overlay.crossing {
                    let points: Vec<_> = contour.iter().copied().map(to_s).collect();
                    draw.dashed(&points, draw.dashes(), StrokeWidth::Thick, warning);
                }
            }
            if let (Some((_, fit)), Some((start, base, offset, _))) = (selected_fit, path_handles) {
                let points: Vec<_> = fit.points.iter().copied().map(to_s).collect();
                draw.dashed(&points, draw.dashes(), StrokeWidth::Thick, accent);
                draw.stroke_path(vec![base, offset], StrokeWidth::Thin, accent);
                let handle = style.handle();
                draw.handle(&handle, HandleShape::Circle, start, &StateSet::default());
                draw.handle(&handle, HandleShape::Square, offset, &StateSet::default());
                return;
            }
            if self.guide_pick.is_some() { return; }
            if *tool == Tool::Freehand {
                if let Drag::Freehand(stroke) = &self.drag
                    && let Some(path) = stroke.outline(self.smoothing, self.close_path || shown.press.mods.shift)
                {
                    draw.stroke_path(path.into_iter().map(to_s).collect(), StrokeWidth::Thick, accent);
                }
                // Selection handles would obscure the previous stroke while drawing.
                return;
            }
            if editing {
                if let Some(s) = single.as_ref().filter(|s| points::editable(s, &doc.scope)) {
                    let handle = style.handle();
                    let world = draft.unwrap_or_else(|| s.world());
                    for c in &world {
                        draw.stroke_path(c.iter().copied().map(to_s).collect(), StrokeWidth::Thin, accent);
                        for &p in &c[..points::count(c)] {
                            if view.rect.contains(to_s(p)) {
                                draw.handle(&handle, HandleShape::Square, to_s(p), &StateSet::default());
                            }
                        }
                    }
                    if let Some((ci, i)) = self.points.selected(doc) {
                        let node = PaintShape::Circle(to_s(world[ci][i]), handles.md * 0.8);
                        draw.fill(&node, accent);
                        draw.stroke(&node, StrokeWidth::Thick, paper);
                    }
                }
                return;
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
            } else if let Some((lo, hi)) = doc.selection_bounds_where(|shape| !doc.hidden(shape)) {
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
        if preview {
            if hover.is_some() {
                cursor::request(ui.ctx(), CursorIcon::Grab.into(), CursorPriority::Tool);
            }
            match press.phase {
                PressPhase::Release { click: true, pos, .. } if mat.laser.is_some() => {
                    let hit = doc.shapes.iter().rev().find(|s| s.hit(to_m(pos), view.doc_len(4.))).map(|s| s.id);
                    if !press.mods.shift { doc.selected.clear(); }
                    if let Some(id) = hit {
                        if doc.selected.contains(&id) { doc.selected.retain(|v| *v != id); }
                        else { doc.selected.push(id); }
                    }
                    ui.ctx().request_repaint();
                }
                PressPhase::DragStart { start, pos, .. } if start.button == PointerButton::Primary => {
                    pan(&mut self.camera, pos - start.origin);
                    self.fitted = false;
                    self.drag = Drag::Pan { last: pos };
                }
                PressPhase::Drag { pos, .. } => {
                    if let Drag::Pan { last } = &mut self.drag {
                        pan(&mut self.camera, pos - *last);
                        *last = pos;
                    }
                }
                PressPhase::Release { .. } | PressPhase::Cancel { .. } => self.drag = Drag::None,
                _ => {}
            }
            if press.double_pressed() || matches!(space.keys().page, Some((NavMove::Start, _))) {
                self.refit();
                ui.ctx().request_repaint();
            }
            if matches!(self.drag, Drag::Pan { .. }) {
                ui.ctx().request_repaint();
            }
            return false;
        }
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
        if let Some((origin, zoom, size)) = photo_raw {
            if hover.is_some() {
                cursor::request(ui.ctx(), CursorIcon::Crosshair.into(), CursorPriority::Tool);
            }
            if let Some(p) = click {
                let (x, y) = to_m(p);
                let (px, py) = ((x - origin.0) / zoom, (y - origin.1) / zoom);
                if (0.0..=size.0).contains(&px) && (0.0..=size.1).contains(&py) {
                    self.photo_hit = Some((px, py));
                }
            }
            return false;
        }
        if let Some(id) = self.guide_pick {
            if hover.is_some() {
                cursor::request(ui.ctx(), CursorIcon::Crosshair.into(), CursorPriority::Tool);
            }
            if doc.selected.as_slice() != [id] {
                self.guide_pick = None;
            } else if let Some(p) = click {
                if let Some(mut fit) = crate::text_path::pick(doc, to_m(p), tol) {
                    if let Some(Kind::Text(spec)) = doc.selection().next().map(|s| &s.kind)
                        && let Some(old) = &spec.path
                    {
                        fit.below = old.below;
                        fit.reversed = old.reversed;
                        fit.offset_mm = old.offset_mm;
                        fit.start_mm = fit.track().map_or(0.0, |track| old.start_mm.min(track.length));
                    }
                    match crate::text_path::fit_text(doc, id, fit) {
                        Ok(()) => {
                            self.guide_pick = None;
                            self.error = Some("Text fitted to path.".into());
                            changed = true;
                        }
                        Err(reason) => self.error = Some(reason.to_string()),
                    }
                } else {
                    self.error = Some("Click the edge of a vector shape or line.".into());
                }
                ui.ctx().request_repaint();
            }
            return changed;
        }

        if let (Some((id, fit)), Some((start, _, offset, normal))) = (selected_fit, path_handles) {
            if hover.is_some_and(|p| near(start, p) || near(offset, p)) {
                cursor::request(ui.ctx(), CursorIcon::Grab.into(), CursorPriority::Tool);
            }
            if let Some(p) = click && (near(start, p) || near(offset, p)) {
                if shift && near(start, p) {
                    let mut fit = fit.clone();
                    fit.reversed = !fit.reversed;
                    match crate::text_path::fit_text(doc, id, fit) {
                        Ok(()) => changed = true,
                        Err(reason) => self.error = Some(reason.to_string()),
                    }
                    ui.ctx().request_repaint();
                }
                return changed;
            }
            if let Some(p) = started {
                let handle = if near(start, p) { Some(GuideHandle::Start) }
                    else if near(offset, p) { Some(GuideHandle::Baseline) } else { None };
                if let Some(handle) = handle {
                    self.guide_drag = Some(GuideDrag {
                        id, handle, origin: to_m(p), normal,
                        initial_offset: fit.offset_mm * if fit.below { 1.0 } else { -1.0 },
                        checkpointed: false,
                    });
                }
            }
        }
        if let Some(drag) = &mut self.guide_drag {
            match phase {
                PressPhase::DragStart { pos, .. } | PressPhase::Drag { pos, .. } => {
                    if let (Some((id, _)), Some(track)) = (selected_fit, &track)
                        && id == drag.id
                        && let Some(shape) = single.as_ref()
                        && let Kind::Text(mut spec) = shape.kind.clone()
                        && let Some(fit) = &mut spec.path
                    {
                        let p = to_m(pos);
                        match drag.handle {
                            GuideHandle::Start => fit.start_mm = track.nearest(p).0,
                            GuideHandle::Baseline => {
                                let shift = (p.0 - drag.origin.0) * drag.normal.0 + (p.1 - drag.origin.1) * drag.normal.1;
                                let signed = drag.initial_offset + shift;
                                fit.below = signed > 0.0;
                                fit.offset_mm = signed.abs().min(200.0);
                            }
                        }
                        match crate::text_path::reshape(shape, spec) {
                            Ok(edited) if edited != *shape => {
                                if drag.checkpointed { doc.touched(); } else { doc.checkpoint(); }
                                drag.checkpointed = true;
                                if let Some(target) = doc.shapes.iter_mut().find(|s| s.id == id) { *target = edited; }
                                changed = true;
                            }
                            Ok(_) => {}
                            Err(reason) => self.error = Some(reason.to_string()),
                        }
                    }
                }
                PressPhase::Release { .. } | PressPhase::Cancel { .. } => self.guide_drag = None,
                _ => {}
            }
            ui.ctx().request_repaint();
            return changed;
        }

        if editing {
            if let Some(p) = started.or(click) {
                let radius = view.doc_len(handles.md / 2.0 + tokens.size.hit.slop);
                let revision = doc.revision;
                let hit = self.points.pick(doc, to_m(p), radius, tol, click.is_some());
                if hit && started.is_some() {
                    self.drag = Drag::Point(to_m(p));
                }
                changed = doc.revision != revision;
                ui.ctx().request_repaint();
            }
        } else if let Some(p) = started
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
            if *tool == Tool::Freehand {
                self.drag = Drag::Freehand(freehand::Stroke::start(self.snap_pt(m)));
            } else if let Some(kind) = tool.kind(self.sides) {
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
                Drag::Point(p) => *p = snap_to(snap, m),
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
                Drag::Freehand(stroke) => pointer::with_pass_pointer(ui.ctx(), |pass| {
                    stroke.record(&pass.events, snap_to(snap, m), |at| snap_to(snap, to_m(at)));
                }),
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
                Drag::Point(p) => changed = self.points.move_to(doc, p),
                Drag::Freehand(stroke) => {
                    changed = stroke.finish(doc, self.smoothing, self.close_path || shift);
                }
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
                            if !doc.in_scope(s) || doc.hidden(s) { continue; }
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
            let delta = (f64::from(direction.x) * step, f64::from(direction.y) * step);
            if editing {
                if let Some((_, _, (x, y))) = self.points.details(doc) {
                    changed |= self.points.move_to(doc, (x + delta.0, y + delta.1));
                }
            } else {
                doc.checkpoint();
                doc.nudge(delta);
                changed = true;
            }
        }
        let canvas_cancel = !mat.edit_preview
            && (doc.scope.is_empty() || *tool != Tool::Select || !matches!(self.drag, Drag::None));
        if canvas_cancel && keys::with_canvas_window_intents(ui.ctx(), false, |window| window.take(Intent::Cancel)) {
            if matches!(self.drag, Drag::Freehand(_) | Drag::Point(_)) {
                self.drag = Drag::None;
            }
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

fn closed(c: &Contour) -> bool {
    c.len() > 2 && c.first() == c.last()
}

/// Sweep left to right, painting only the odd spans between active edges.
/// The holes of a letter or compound path leave underlying artwork untouched.
/// Vertical edges sit on strip boundaries and contribute no area.
fn fill_tiles(world: &[Contour], screen: impl Fn(Pt) -> Pos2) -> Vec<Vec<Pos2>> {
    type Edge = (Pt, Pt);
    fn y(((x0, y0), (x1, y1)): Edge, x: f64) -> f64 {
        y0 + (y1 - y0) * ((x - x0) / (x1 - x0))
    }
    let mut edges = Vec::new();
    let mut xs = Vec::new();
    for c in world.iter().filter(|c| closed(c)) {
        for pair in c.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            if a.0 != b.0 {
                edges.push(if a.0 < b.0 { (a, b) } else { (b, a) });
                xs.extend([a.0, b.0]);
            }
        }
    }
    edges.sort_unstable_by(|(a, _), (b, _)| a.0.total_cmp(&b.0));
    xs.sort_unstable_by(f64::total_cmp);
    xs.dedup();
    let mut pending = edges.into_iter().peekable();
    let mut active: Vec<Edge> = Vec::new();
    let mut tiles = Vec::new();
    for strip in xs.windows(2) {
        let (mut x, end) = (strip[0], strip[1]);
        active.retain(|(_, b)| b.0 > x);
        while let Some(edge) = pending.next_if(|(a, _)| a.0 <= x) {
            active.push(edge);
        }
        // Split again wherever edges exchange order inside a strip.
        while x < end {
            active.sort_unstable_by(|&a, &b| y(a, x).total_cmp(&y(b, x)).then_with(|| y(a, end).total_cmp(&y(b, end))));
            let mut right = end;
            for pair in active.windows(2) {
                let gap = y(pair[1], x) - y(pair[0], x);
                let overlap = y(pair[0], end) - y(pair[1], end);
                if gap > 0.0 && overlap > 0.0 {
                    let crossing = x + (end - x) * gap / (gap + overlap);
                    if crossing > x + 1e-10 {
                        right = right.min(crossing);
                    }
                }
            }
            let mid = (x + right) / 2.0;
            active.sort_unstable_by(|&a, &b| y(a, mid).total_cmp(&y(b, mid)));
            for pair in active.chunks_exact(2) {
                let (a, b) = (pair[0], pair[1]);
                tiles.push(vec![screen((x, y(a, x))), screen((right, y(a, right))), screen((right, y(b, right))), screen((x, y(b, x)))]);
            }
            x = right;
        }
    }
    tiles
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
    fn compound_fill_leaves_the_counter_open_to_artwork_below() {
        let ring = |lo, hi| vec![(lo, lo), (hi, lo), (hi, hi), (lo, hi), (lo, lo)];
        let rings = [ring(0., 10.), ring(2., 8.), ring(4., 6.), vec![(0., 0.), (5., 5.), (10., 0.)]];
        let tiles = fill_tiles(&rings, |(x, y)| Pos2::new(x as f32, y as f32));
        let filled = |x, y| tiles.iter().any(|t| Rect::from_points(t).contains(Pos2::new(x, y)));
        assert!(filled(1., 5.));
        assert!(!filled(3., 5.));
        assert!(filled(5., 5.));
        let area = |tiles: &[Vec<Pos2>]| -> f32 {
            tiles.iter().map(|t| {
                let twice = t.iter().zip(t.iter().cycle().skip(1)).map(|(a, b)| a.x * b.y - a.y * b.x).sum::<f32>();
                twice.abs() / 2.
            }).sum()
        };
        assert_eq!(area(&tiles), 100. - 36. + 4.);

        // A sloping edge intersects the outer box halfway across a strip.
        let triangle = vec![(0., -5.), (10., 5.), (0., 5.), (0., -5.)];
        let overlap = fill_tiles(&[ring(0., 10.), triangle], |(x, y)| Pos2::new(x as f32, y as f32));
        assert_eq!(area(&overlap), 100. + 50. - 2. * 37.5);
    }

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

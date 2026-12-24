//! Trace Canvas: one cut line around everything on the page, and the Trace
//! tab, where every trace on the canvas keeps its settings within reach.

use craft::behavior::EditEvent;
use craft::egui::Ui;
use craft::theme::Variant;
use craft::trace::Raster;
use craft::ui::buttons::Button;
use craft::ui::choice::{Segmented, Switch};
use craft::ui::contract::{Bind, Entry, LabelScheme, Props as _, Show as _, ShowContainer as _, Sizing};
use craft::ui::display::{Elide, Shade, Text};
use craft::ui::form::{Field, FieldGroup, SliderField, SliderFieldLayout};
use craft::ui::pickers::Select;
use craft::ui::style::TypeRole;

use crate::chrome::Action;
use crate::doc::{Doc, INK, Kind, Output, Pt, Shape};
use crate::picture::PictureSpec;
use crate::regmarks::RegMarks;
use crate::trace::{self, CANVAS, TraceMode, TraceSpec};
use crate::{Panel, Studio, Tool, TraceSource, inspector, picture, print_sheet};

/// The longest side the page is drawn at, px. A whole sheet needs more than
/// a single picture, and a retrace still keeps up with a slider.
const SIDE: f64 = 1500.0;
/// Small artwork is not drawn finer than this, px per mm.
const MAX_SCALE: f64 = 20.0;

/// The page as pixels, with where they sit on it.
struct Snapshot {
    colour: Raster,
    /// How far each pixel stands out from its own background, 0–255.
    contrast: Vec<u8>,
    origin: Pt,
    /// Pixels per millimetre.
    scale: f64,
}

/// Everything shown on the canvas except the cut lines traced from it.
fn artwork(doc: &Doc) -> impl Iterator<Item = &Shape> {
    doc.shapes.iter().filter(|s| !matches!(s.kind, Kind::Trace(_)) && !doc.hidden(s))
}

pub(super) fn has_artwork(doc: &Doc) -> bool {
    artwork(doc).next().is_some()
}

/// The picture a trace was made from, when they still share their own group.
pub(super) fn linked_picture(doc: &Doc, trace: &Shape) -> Option<u64> {
    let Kind::Trace(spec) = &trace.kind else { return None };
    if trace.group.is_empty() {
        return None;
    }
    let mut matches = doc.shapes.iter()
        .filter(|s| s.group == trace.group && matches!(&s.kind, Kind::Picture(p) if p.name == spec.name));
    let id = matches.next()?.id;
    matches.next().is_none().then_some(id)
}

fn linked_trace(doc: &Doc, picture: &Shape) -> Option<u64> {
    let Kind::Picture(p) = &picture.kind else { return None };
    if picture.group.is_empty() {
        return None;
    }
    doc.shapes.iter().find(|s| s.group == picture.group && matches!(&s.kind, Kind::Trace(t) if t.name == p.name)).map(|s| s.id)
}

/// Draws the artwork the way it prints. A second pass replaces each picture
/// with its distance from its own background, so the white box around a
/// photo is not mistaken for artwork and white art is not lost on the paper.
fn snapshot(doc: &Doc) -> Result<Snapshot, String> {
    let mut shapes: Vec<Shape> = artwork(doc).cloned().collect();
    let mut points = shapes.iter().flat_map(Shape::corners).peekable();
    let &first = points.peek().ok_or("There is nothing on the canvas to trace.")?;
    let (lo, hi) = points.fold((first, first), |(lo, hi), (x, y)| ((lo.0.min(x), lo.1.min(y)), (hi.0.max(x), hi.1.max(y))));
    let longest = (hi.0 - lo.0).max(hi.1 - lo.1);
    // Keep background on every side, so an outline can close around the art.
    let margin = longest * 0.01 + 1.0;
    let origin = (lo.0 - margin, lo.1 - margin);
    let page = (hi.0 - lo.0 + 2.0 * margin, hi.1 - lo.1 + 2.0 * margin);
    let scale = (SIDE / page.0.max(page.1)).min(MAX_SCALE);
    let size = [(page.0 * scale).ceil() as u32, (page.1 * scale).ceil() as u32];
    for s in &mut shapes {
        (s.x, s.y) = (s.x - origin.0, s.y - origin.1);
        match &mut s.kind {
            // Bleed only extends the ink. The cut follows the picture itself.
            Kind::Picture(p) => p.bleed = Default::default(),
            // Without a colour it prints nothing, but it is there on the canvas.
            _ if s.fill.is_none() && s.line.is_none() => s.line = Some(INK),
            _ => {}
        }
    }
    let marks = RegMarks { enabled: false, ..RegMarks::default() };
    let draw = |shapes: Vec<Shape>, background| {
        let pdf = print_sheet::sheet_pdf(&Doc::from_shapes(shapes), &marks, page.0, page.1, false);
        picture::draw_sheet(pdf, scale, size, background).map_err(|e| format!("Could not draw the canvas. {e:#}"))
    };
    let masks = shapes.iter().map(|s| {
        let mut s = s.clone();
        if let Kind::Picture(p) = &mut s.kind {
            *p = PictureSpec::new(p.name.clone(), trace::contrast_mask(&p.picture.0));
        }
        s
    }).collect();
    let contrast = draw(masks, [0; 4])?.chunks_exact(4).map(|p| p[3]).collect();
    let colour = Raster::new(size[0], size[1], draw(shapes, [255; 4])?).map_err(|e| e.to_string())?;
    Ok(Snapshot { colour, contrast, origin, scale })
}

/// The cut line around the whole canvas, on the page where the art is.
fn trace(doc: &Doc, id: u64, settings: impl FnOnce(&mut TraceSpec)) -> Result<Shape, String> {
    let shot = snapshot(doc)?;
    let mut spec = TraceSpec::canvas(shot.colour, shot.contrast);
    settings(&mut spec);
    let contours = trace::outline(&spec).map_err(|e| format!("Could not trace the canvas. {e:#}"))?;
    let mut s = Shape::new(id, Kind::Trace(spec), contours).ok_or("Could not trace the canvas.")?;
    (s.x, s.y) = (shot.origin.0 + s.x / shot.scale, shot.origin.1 + s.y / shot.scale);
    (s.w, s.h) = (s.w / shot.scale, s.h / shot.scale);
    s.output = Output::Cut;
    (s.fill, s.line) = (None, None);
    Ok(s)
}

impl Studio {
    fn editable_traces(&self) -> impl Iterator<Item = &Shape> {
        self.doc.shapes.iter()
            .filter(|s| matches!(s.kind, Kind::Trace(_)) && self.doc.in_scope(s) && !self.doc.hidden(s) && !self.doc.locked(s))
    }

    fn canvas_trace(&self) -> Option<u64> {
        self.editable_traces().find(|s| matches!(&s.kind, Kind::Trace(t) if t.name == CANVAS)).map(|s| s.id)
    }

    /// A page with one picture gives the picture its own linked cut line.
    fn only_picture(&self) -> Option<&Shape> {
        let mut all = artwork(&self.doc);
        let s = all.next()?;
        (all.next().is_none() && matches!(s.kind, Kind::Picture(_)) && self.doc.in_scope(s) && !self.doc.locked(s)).then_some(s)
    }

    /// Ask what to follow the first time. Later, bring the same cut line up
    /// to date with the canvas and keep the settings it was given.
    pub(super) fn trace_canvas(&mut self) {
        if !has_artwork(&self.doc) {
            self.note = "Add an image, text or a shape to the canvas first.".into();
        } else if let Some(id) = self.canvas_trace() {
            self.retrace_canvas(id);
        } else if let Some(id) = self.only_picture().and_then(|p| linked_trace(&self.doc, p)) {
            self.show_trace(id);
            self.note = "This picture already has a cut line. Adjust it in Trace.".into();
        } else {
            self.trace_request = Some(TraceSource::Canvas);
        }
    }

    pub(super) fn add_canvas_trace(&mut self, mode: TraceMode) {
        if let Some(id) = self.only_picture().map(|p| p.id) {
            return self.trace_picture(id, mode);
        }
        let id = self.doc.next_id();
        match trace(&self.doc, id, |t| t.mode = mode) {
            Ok(shape) => {
                self.doc.add(shape);
                self.finish_canvas_trace(id, "Added");
            }
            Err(why) => self.note = why,
        }
    }

    fn retrace_canvas(&mut self, id: u64) {
        let Some(at) = self.doc.shapes.iter().position(|s| s.id == id) else { return };
        let Kind::Trace(old) = &self.doc.shapes[at].kind else { return };
        let old = old.clone();
        match trace(&self.doc, id, |t| t.copy_settings(&old)) {
            Ok(mut shape) => {
                let before = &self.doc.shapes[at];
                (shape.output, shape.fill, shape.line) = (before.output, before.fill, before.line);
                shape.group = before.group.clone();
                self.doc.checkpoint();
                self.doc.shapes[at] = shape;
                self.finish_canvas_trace(id, "Updated");
            }
            Err(why) => self.note = why,
        }
    }

    fn finish_canvas_trace(&mut self, id: u64, verb: &str) {
        self.show_trace(id);
        let n = self.doc.shapes.iter().find(|s| s.id == id).and_then(|s| s.cut_paths().ok()).map_or(0, |p| p.len());
        self.note = format!("{verb} {n} cut {}.", if n == 1 { "path" } else { "paths" });
        // Drawn shapes and text cut too, until their output says otherwise.
        if artwork(&self.doc).any(Shape::is_cut) {
            self.note.push_str(" Shapes and text on the canvas still cut as well. Set their Output to Skip to only print them.");
        }
    }

    /// Selects a trace and opens its settings.
    pub(super) fn show_trace(&mut self, id: u64) {
        self.choose_tool(Tool::Select);
        self.doc.select_unit(id, false);
        self.trace_pick = Some(id);
        if !self.preview {
            self.reveal = Some(Panel::Trace);
        }
    }

    /// The trace the tab edits: one in the selection, or else the last one
    /// worked on. Nothing has to be selected.
    pub(super) fn trace_target(&self) -> Option<u64> {
        let all: Vec<u64> = self.editable_traces().map(|s| s.id).collect();
        let selected: Vec<u64> = all.iter().copied().filter(|id| self.doc.is_selected(*id)).collect();
        let from = if selected.is_empty() { &all } else { &selected };
        self.trace_pick.filter(|id| from.contains(id)).or_else(|| from.last().copied())
    }
}

/// The Trace tab.
pub(super) fn panel(ui: &mut Ui, s: &mut Studio) {
    Button::command(Action::Trace).variant(Variant::PRIMARY).show(ui);
    let Some(target) = s.trace_target() else {
        let hint = if has_artwork(&s.doc) {
            "Adds a cut line around everything on the canvas. Set its offset, detail and smoothness here."
        } else {
            "Add an image, text or a shape to the canvas, then trace it to cut around it."
        };
        Text::new(hint).shade(Shade::Muted).show(ui);
        return;
    };
    let entries: Vec<_> = s.editable_traces().map(|t| Entry::new(t.id, s.doc.object_name(t))).collect();
    if entries.len() > 1 {
        let mut pick = target;
        Field::new("Cut line").show(ui, |ui, _| {
            Select::new("Cut line", Bind::bound(&mut pick), &entries).sizing(Sizing::FillWidth).show(ui);
        });
        if pick != target {
            s.show_trace(pick);
            ui.ctx().request_repaint();
            return;
        }
    } else if let Some(shape) = s.doc.shapes.iter().find(|x| x.id == target) {
        Text::new(s.doc.object_name(shape)).role(TypeRole::Title).elide(Elide::Middle).show(ui);
    }
    ui.push_id(target, |ui| editor(ui, s, target));
}

/// Every setting of one trace. Dragging a slider is one undo step.
pub(super) fn editor(ui: &mut Ui, s: &mut Studio, id: u64) {
    let Some(shape) = s.doc.shapes.iter().find(|shape| shape.id == id) else { return };
    let Kind::Trace(spec) = &shape.kind else { return };
    let (spec, cut, picture) = (spec.clone(), shape.is_cut(), linked_picture(&s.doc, shape));
    let mut t = spec.clone();
    let modes = [Entry::new(TraceMode::Lines, "Image lines"), Entry::new(TraceMode::Silhouettes, "Silhouettes")];
    Segmented::new("Trace mode", Bind::bound(&mut t.mode), &modes).show(ui);
    if cut {
        inspector::offset_field(ui, s, id, spec.padding.mm);
    } else {
        Text::new("This trace is not cut. Set its Output to Cut in Properties to offset it.").shade(Shade::Muted).show(ui);
    }
    if let Some(picture) = picture {
        inspector::bleed_field(ui, s, picture);
    }
    let (label, target) = match t.mode {
        TraceMode::Lines => ("Threshold", &mut t.threshold),
        TraceMode::Silhouettes => ("Minimum contrast", &mut t.min_contrast),
    };
    let mut threshold = *target as f64;
    let mut noise = t.noise as f64;
    let mut gesture = None;
    FieldGroup::new("Trace settings").labels(LabelScheme::Inspector).show(ui, |ui, _| {
        for (name, value, range, step) in [
            (label, &mut threshold, 1.0..=254.0, 1.0),
            ("Ignore specks (px)", &mut noise, 0.0..=500.0, 5.0),
            ("Smoothness", &mut t.smooth, 0.0..=100.0, 5.0),
        ] {
            Field::new(name).show(ui, |ui, _| {
                let out = SliderField::new(name, Bind::bound(value), range.clone())
                    .layout(SliderFieldLayout::Inline)
                    .field_sizing(Sizing::Content)
                    .step(step)
                    .show(ui);
                gesture = gesture.or(out.edit.events.iter().find_map(EditEvent::id));
            });
        }
    });
    *target = threshold.round() as u8;
    t.noise = noise.round() as u32;
    if t.mode == TraceMode::Lines {
        Switch::new(Bind::bound(&mut t.invert)).label("Cut around the light parts").show(ui);
    }
    if t == spec {
        return;
    }
    let contours = match trace::outline(&t) {
        Ok(cs) => cs,
        Err(e) => {
            s.note = format!("{e:#}");
            return;
        }
    };
    let new_step = gesture.is_none() || gesture != s.trace_gesture;
    s.trace_gesture = gesture;
    s.edit_step(new_step, |doc| {
        doc.checkpoint();
        if let Some(shape) = doc.shapes.iter_mut().find(|shape| shape.id == id) {
            // The offset field writes to the document on its own.
            if let Kind::Trace(current) = &shape.kind {
                t.padding = current.padding.clone();
            }
            shape.retrace(t, contours);
        }
    });
    if let Some(shape) = s.doc.shapes.iter().find(|shape| shape.id == id) {
        s.note = match shape.cut_paths() {
            Ok(paths) => format!("{} cut {}", paths.len(), if paths.len() == 1 { "path" } else { "paths" }),
            Err(why) => why,
        };
    }
    ui.ctx().request_repaint();
}

#[cfg(test)]
mod tests;

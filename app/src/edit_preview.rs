//! Temporary results for the Modify panel. The document is only changed by Apply.

use std::collections::HashSet;
use std::sync::Arc;

use crate::doc::{Contour, Doc, Kind, Output};
use crate::{Studio, Tool, ops};
use craft::egui::{Context, Ui};
use craft::theme::Variant;
use craft::ui::buttons::Button;
use craft::ui::contract::{Bind, Entry, LabelScheme, Props as _, Show as _, ShowContainer as _, Sizing};
use craft::ui::display::{Shade, Text};
use craft::ui::form::{Field, FieldGroup};
use craft::ui::layout_components::Row;
use craft::ui::pickers::Select;
use craft::ui::runtime::keys::{Intent, with_window_intents};

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Edit {
    Stipple,
    Combine(ops::Combine),
    Crop,
    SubtractAll,
    Divide,
    Exclude,
    Compound,
    Detach,
}

impl Edit {
    fn label(self) -> &'static str {
        match self {
            Self::Stipple => "Stipple",
            Self::Combine(ops::Combine::Weld) => "Weld",
            Self::Combine(ops::Combine::Intersect) => "Intersect",
            Self::Combine(ops::Combine::Subtract) => "Subtract",
            Self::Crop => "Crop",
            Self::SubtractAll => "Subtract all",
            Self::Divide => "Divide",
            Self::Exclude => "Exclude",
            Self::Compound => "Compound path",
            Self::Detach => "Detach lines",
        }
    }
}

#[derive(Default)]
pub(crate) struct Overlay {
    pub paths: Vec<Contour>,
    pub crossing: Vec<Contour>,
}

#[derive(Clone, Copy, PartialEq)]
struct Settings {
    spacing: f64,
    radius: f64,
    output: Option<Output>,
}

struct ResultingEdit {
    scratch: Doc,
    overlay: Arc<Overlay>,
    added: usize,
    crossings: usize,
    may_overlap: bool,
    outputs: Vec<Output>,
    outlines_text: bool,
    removes_picture: bool,
}

pub(super) struct Preview {
    action: Edit,
    revision: u64,
    selection: Vec<u64>,
    scope: Vec<u64>,
    choose_output: bool,
    output: Option<Output>,
    prepared: Option<(Settings, Result<ResultingEdit, String>)>,
}

impl Preview {
    fn new(doc: &Doc, action: Edit) -> Self {
        let kinds: HashSet<_> = doc.selection().map(|shape| shape.output).collect();
        Self {
            action, revision: doc.revision, selection: doc.selected.clone(), scope: doc.scope.clone(),
            choose_output: kinds.len() > 1 && !matches!(action, Edit::Stipple | Edit::Detach),
            output: None,
            prepared: None,
        }
    }

    fn current(&self, doc: &Doc) -> bool {
        self.revision == doc.revision && self.selection == doc.selected && self.scope == doc.scope
    }

    fn can_apply(&self, doc: &Doc, spacing: Option<f64>, radius: Option<f64>) -> bool {
        self.current(doc) && (!self.choose_output || self.output.is_some())
            && self.prepared.as_ref().is_some_and(|(cached, result)| *cached == self.settings(spacing, radius) && result.is_ok())
    }

    fn settings(&self, spacing: Option<f64>, radius: Option<f64>) -> Settings {
        Settings { spacing: spacing.unwrap_or(3.0), radius: radius.unwrap_or(0.5), output: self.output }
    }

    fn build(&self, doc: &Doc, settings: Settings) -> Result<ResultingEdit, String> {
        let mut scratch = doc.scratch();
        let mut report = ops::StippleReport::default();
        match self.action {
            Edit::Stipple => report = ops::stipple(&mut scratch, settings.spacing, settings.radius)?,
            Edit::Combine(op) => ops::combine(&mut scratch, op)?,
            Edit::Crop => ops::crop(&mut scratch)?,
            Edit::SubtractAll => ops::subtract_all(&mut scratch)?,
            Edit::Divide => ops::divide(&mut scratch)?,
            Edit::Exclude | Edit::Compound => {
                if self.choose_output {
                    // Compound needs a common output even for its geometry preview.
                    let provisional = settings.output.unwrap_or(Output::Skip);
                    for shape in scratch.selection_mut() {
                        shape.output = provisional;
                    }
                }
                let op = if self.action == Edit::Exclude { ops::PathAction::Exclude } else { ops::PathAction::Compound };
                ops::make_path(&mut scratch, op)?;
            }
            Edit::Detach => ops::detach_lines(&mut scratch)?,
        }
        let original: HashSet<_> = doc.shapes.iter().map(|shape| shape.id).collect();
        let remaining: HashSet<_> = scratch.shapes.iter().map(|shape| shape.id).collect();
        let outlines_text = doc.selection().any(|shape| !remaining.contains(&shape.id) && matches!(shape.kind, Kind::Text(_)));
        let removes_picture = doc.selection().any(|shape| !remaining.contains(&shape.id) && matches!(shape.kind, Kind::Picture(_)));
        let mut added = 0;
        let mut overlay = Overlay::default();
        let mut result_outputs = HashSet::new();
        for shape in scratch.shapes.iter_mut().filter(|shape| !original.contains(&shape.id)) {
            added += 1;
            if let Some(output) = settings.output {
                shape.output = output;
            }
            result_outputs.insert(shape.output);
            let part = if report.crossing.contains(&shape.id) { &mut overlay.crossing } else { &mut overlay.paths };
            part.extend(shape.world());
        }
        let outputs = [Output::Cut, Output::Sketch, Output::Skip].into_iter()
            .filter(|output| result_outputs.contains(output)).collect();
        scratch.merge_undo_to(0);
        Ok(ResultingEdit {
            scratch, overlay: Arc::new(overlay), added, outputs, outlines_text, removes_picture,
            crossings: report.crossing.len(), may_overlap: report.may_overlap,
        })
    }
}

impl Studio {
    pub(super) fn begin_edit_preview(&mut self, action: Edit) {
        if self.preview || self.cutting { return; }
        self.view.cancel_gesture();
        self.choose_tool(Tool::Select);
        self.rep.armed = false;
        self.edit_preview = Some(Preview::new(&self.doc, action));
        self.edit_seen = true;
    }

    pub(super) fn cancel_edit_preview(&mut self) {
        self.edit_preview = None;
        self.view.edit_overlay = None;
    }

    pub(super) fn cancel_edit_on_escape(&mut self, ctx: &Context) {
        if self.edit_preview.is_some() && !self.prompt_pending() && !self.file_busy() && !self.recovery.showing()
            && with_window_intents(ctx, false, |window| window.take(Intent::Cancel))
        {
            self.cancel_edit_preview();
            ctx.request_repaint();
        }
    }

    fn apply_edit_preview(&mut self) {
        let Some(preview) = self.edit_preview.as_ref() else { return };
        if self.preview || self.cutting || !preview.current(&self.doc) {
            self.cancel_edit_preview();
            self.note = "The selection changed. Open the edit preview again.".into();
            return;
        }
        if !preview.can_apply(&self.doc, self.stipple_spacing, self.stipple_radius) { return; }
        let action = preview.action;
        let Some((_, Ok(result))) = self.edit_preview.as_mut().and_then(|p| p.prepared.take()) else { return };
        self.doc.accept_preview(result.scratch);
        self.note = if action == Edit::Stipple {
            format!("Added {} dots", result.added)
        } else {
            format!("{} applied", action.label())
        };
        self.cancel_edit_preview();
    }
}

pub(super) fn panel(ui: &mut Ui, s: &mut Studio) {
    s.edit_seen = true;
    let Some(preview) = s.edit_preview.as_mut() else { return };
    if !preview.current(&s.doc) {
        s.cancel_edit_preview();
        ui.ctx().request_repaint();
        return;
    }
    Text::new(format!("{} preview", preview.action.label())).role(craft::ui::style::TypeRole::BodyStrong).show(ui);
    if preview.action == Edit::Stipple {
        FieldGroup::new("Dots").labels(LabelScheme::Inspector).show(ui, |ui, _| {
            super::inspector::setting(ui, "Spacing", &mut s.stipple_spacing, "mm", 0.5..=50.0, 0.1);
            super::inspector::setting(ui, "Dot radius", &mut s.stipple_radius, "mm", 0.05..=10.0, 0.05);
        });
    }
    if preview.choose_output {
        let entries = [
            Entry::new(None, "Choose output"),
            Entry::new(Some(Output::Cut), Output::Cut.label()),
            Entry::new(Some(Output::Sketch), Output::Sketch.label()),
            Entry::new(Some(Output::Skip), Output::Skip.label()),
        ];
        FieldGroup::new("Resulting output").labels(LabelScheme::Inspector).show(ui, |ui, _| {
            Field::new("Output").show(ui, |ui, _| {
                Select::new("Output", Bind::bound(&mut preview.output), &entries).sizing(Sizing::FillWidth).show(ui);
            });
        });
        Text::new("The inputs have mixed output assignments. Choose one for the result.").shade(Shade::Muted).show(ui);
    }
    let settings = preview.settings(s.stipple_spacing, s.stipple_radius);
    if preview.prepared.as_ref().is_none_or(|(cached, _)| *cached != settings) {
        preview.prepared = Some((settings, preview.build(&s.doc, settings)));
        ui.ctx().request_repaint();
    }
    match &preview.prepared.as_ref().expect("prepared for these settings").1 {
        Ok(result) => {
            s.view.edit_overlay = Some(result.overlay.clone());
            if preview.action == Edit::Stipple {
                Text::new(format!("{} dot centres", result.added)).show(ui);
                if result.crossings > 0 {
                    let n = result.crossings;
                    let message = if n == 1 { "1 dot crosses an edge.".into() } else { format!("{n} dots cross an edge.") };
                    Text::new(format!("{message} Dashed dots mark crossings.")).show(ui);
                }
                if result.may_overlap {
                    Text::new("Dots can overlap. Use spacing at least twice the radius to keep them apart.").show(ui);
                } else {
                    Text::new("No dot overlap").shade(Shade::Muted).show(ui);
                }
            } else {
                Text::new(format!("{} resulting {}", result.added, if result.added == 1 { "object" } else { "objects" })).show(ui);
            }
            if !preview.choose_output || preview.output.is_some() {
                let outputs = result.outputs.iter().map(|out| out.label()).collect::<Vec<_>>().join(", ");
                Text::new(format!("Output · {outputs}")).show(ui);
            }
            if result.outlines_text {
                Text::new("Applying this edit converts the affected text to outlines.").show(ui);
            }
            if result.removes_picture {
                Text::new("Applying uses the picture frame and removes the bitmap artwork.").show(ui);
            }
        }
        Err(reason) => {
            s.view.edit_overlay = None;
            Text::new(reason.clone()).show(ui);
        }
    }
}

pub(super) fn footer(ui: &mut Ui, s: &mut Studio) {
    let Some(preview) = s.edit_preview.as_ref() else { return };
    let label = if preview.action == Edit::Stipple { "Add dots" } else { "Apply" };
    let enabled = !s.cutting && preview.can_apply(&s.doc, s.stipple_spacing, s.stipple_radius);
    Row::new().wrap(true).show(ui, |ui, _| {
        if Button::new("Cancel").variant(Variant::SECONDARY).show(ui).clicked() {
            s.cancel_edit_preview();
        }
        if Button::new(label).variant(Variant::PRIMARY).enabled(enabled).show(ui).clicked() {
            s.apply_edit_preview();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doc::Shape;
    use crate::print_sheet::sheet_pdf;

    fn rectangle(x: f64, y: f64, size: f64) -> Contour {
        vec![(x, y), (x + size, y), (x + size, y + size), (x, y + size), (x, y)]
    }

    fn prepare(studio: &mut Studio) -> &ResultingEdit {
        let preview = studio.edit_preview.as_mut().unwrap();
        let settings = preview.settings(studio.stipple_spacing, studio.stipple_radius);
        preview.prepared = Some((settings, preview.build(&studio.doc, settings)));
        preview.prepared.as_ref().unwrap().1.as_ref().unwrap()
    }

    #[test]
    fn stipple_ring_preview_reports_crossings_and_undo_restores_output_and_selection() {
        let mut s = Studio::new();
        let mut original = Shape::new(1, Kind::Path("Ring".into()), vec![
            rectangle(30.0, 30.0, 30.0),
            rectangle(40.0, 40.0, 10.0),
        ]).unwrap();
        original.output = Output::Skip;
        s.doc = Doc::from_shapes(vec![original.clone()]);
        s.doc.selected = vec![1];
        let revision = s.doc.revision;
        let depth = s.doc.undo_depth();
        let printed_sheet = sheet_pdf(&s.doc, &s.marks, 100.0, 100.0, true);

        s.begin_edit_preview(Edit::Stipple);
        let result = prepare(&mut s);
        assert_eq!(result.added, 91);
        assert_eq!(result.crossings, 1);
        assert!(!result.may_overlap);
        assert_eq!(result.overlay.crossing.len(), 1);
        assert_eq!(result.overlay.paths.len(), 90);
        assert_eq!(result.outputs, vec![Output::Cut]);
        assert!(result.overlay.paths.iter().chain(&result.overlay.crossing).all(|path| path.first() == path.last()));
        assert_eq!(s.doc.revision, revision);
        assert!(s.doc.cut_contours().is_empty());
        assert_eq!(sheet_pdf(&s.doc, &s.marks, 100.0, 100.0, true), printed_sheet);

        s.cancel_edit_preview();
        assert_eq!(s.doc.shapes, vec![original.clone()]);
        assert_eq!(s.doc.selected, vec![1]);
        assert_eq!(s.doc.undo_depth(), depth);

        s.begin_edit_preview(Edit::Stipple);
        prepare(&mut s);
        s.apply_edit_preview();
        assert_eq!(s.doc.shapes.len(), 92);
        assert_eq!(s.doc.shapes[0], original);
        assert_eq!(s.doc.cut_contours().len(), 91);
        assert_eq!(s.doc.undo_depth(), depth + 1);
        s.doc.undo();
        assert_eq!(s.doc.shapes, vec![original]);
        assert_eq!(s.doc.selected, vec![1]);
        assert!(s.doc.cut_contours().is_empty());
        assert_eq!(sheet_pdf(&s.doc, &s.marks, 100.0, 100.0, true), printed_sheet);
    }

    #[test]
    fn combine_requires_an_output_choice_and_applies_the_prepared_choice_once() {
        let mut s = Studio::new();
        let text = crate::text::TextSpec {
            text: "Label".into(), family: "Sans".into(), style: "Regular".into(),
            size_mm: 10.0, spacing_mm: 0.0, line: 1.2, curve: 0.0, path: None,
        };
        let label = Shape::new(1, Kind::Text(text), vec![rectangle(10.0, 10.0, 20.0)]).unwrap();
        let mut square = Shape::new(2, Kind::Rect, vec![rectangle(20.0, 20.0, 20.0)]).unwrap();
        square.output = Output::Skip;
        let original = vec![label, square];
        s.doc = Doc::from_shapes(original.clone());
        s.doc.selected = vec![1, 2];
        let revision = s.doc.revision;

        s.begin_edit_preview(Edit::Combine(ops::Combine::Weld));
        let result = prepare(&mut s);
        assert_eq!(result.added, 1);
        assert!(result.outlines_text);
        s.apply_edit_preview();
        assert_eq!(s.doc.shapes, original);

        s.edit_preview.as_mut().unwrap().output = Some(Output::Skip);
        s.apply_edit_preview();
        assert_eq!(s.doc.revision, revision);
        assert_eq!(prepare(&mut s).outputs, vec![Output::Skip]);
        s.apply_edit_preview();
        assert_eq!(s.doc.shapes.len(), 1);
        assert!(matches!(s.doc.shapes[0].kind, Kind::Path(_)));
        assert!(s.doc.cut_contours().is_empty());
        s.doc.undo();
        assert_eq!(s.doc.shapes, original);
        assert_eq!(s.doc.selected, vec![1, 2]);
    }
}

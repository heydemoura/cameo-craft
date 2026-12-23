use std::collections::HashSet;

use craft::egui::{Context, Ui};
use craft::ui::buttons::Button;
use craft::ui::contract::{Bind, Entry, Props as _, Show as _, ShowContainer as _};
use craft::ui::display::{Shade, Text};
use craft::ui::form::Field;
use craft::ui::layout_components::Row;
use craft::ui::choice::Segmented;
use craft::ui::runtime::keys::{Intent, with_window_intents};

use crate::doc::{Kind, Shape};
use crate::text::TextSpec;
use crate::{Panel, Studio, Tool, inspector, text, text_path};

#[derive(Default)]
pub(super) struct State {
    revision: Option<u64>,
    announced: HashSet<u64>,
    pub missing: Option<u64>,
}

impl Studio {
    pub(super) fn begin_guide_pick(&mut self, id: u64) {
        self.set_preview(false);
        self.choose_tool(Tool::Select);
        self.cancel_edit_preview();
        self.view.cancel_gesture();
        self.view.guide_pick = Some(id);
        self.note = "Click a path on the canvas to use as the text guide.".into();
    }

    pub(super) fn update_text_guides(&mut self, ctx: &Context) {
        if self.text_paths.revision == Some(self.doc.revision) { return; }
        self.text_paths.revision = Some(self.doc.revision);
        let missing = text_path::refresh(&mut self.doc);
        if self.text_paths.missing.is_none()
            && let Some(id) = missing
            && self.text_paths.announced.insert(id)
        {
            self.text_paths.missing = Some(id);
            ctx.request_repaint();
        }
    }

    pub(super) fn answer_missing_guide(&mut self, id: u64, keep: bool) {
        let Some(shape) = self.doc.shapes.iter().find(|shape| shape.id == id) else { return };
        if keep {
            self.doc.checkpoint();
            if let Some(Shape { kind: Kind::Text(spec), .. }) = self.doc.shapes.iter_mut().find(|shape| shape.id == id)
                && let Some(fit) = &mut spec.path
            {
                fit.guide = None;
            }
            self.note = "Kept the lettering and its saved curve.".into();
        } else {
            self.doc.scope = shape.group.clone();
            self.doc.selected = vec![id];
            self.reveal = Some(Panel::Design);
            self.page = inspector::Page::Transform;
            self.begin_guide_pick(id);
        }
    }

    pub(super) fn cancel_guide_on_escape(&mut self, ctx: &Context) {
        if self.view.guide_pick.is_some() && !self.prompt_pending() && !self.file_busy()
            && with_window_intents(ctx, false, |keys| keys.take(Intent::Cancel))
        {
            self.view.guide_pick = None;
            self.note = "Guide selection cancelled.".into();
            ctx.request_repaint();
        }
    }
}

/// Returns true when the existing lettering should become a plain path.
pub(super) fn controls(ui: &mut Ui, s: &mut Studio, id: u64, spec: &mut TextSpec) -> bool {
    if let Some(warning) = text::font_warning(spec) {
        Text::new(warning).show(ui);
    }
    if s.view.guide_pick == Some(id) {
        Text::new("Click a path on the canvas.").show(ui);
        if Button::new("Cancel guide selection").show(ui).clicked() {
            s.view.guide_pick = None;
            ui.ctx().request_repaint();
        }
        return false;
    }
    let Some(fit) = &mut spec.path else {
        if Button::new(crate::experimental::TYPE.title()).enabled(!spec.text.contains(['\r', '\n'])).show(ui).clicked() {
            s.begin_guide_pick(id);
            ui.ctx().request_repaint();
        }
        return false;
    };
    let name = fit.guide.and_then(|id| s.doc.shapes.iter().find(|shape| shape.id == id && text_path::can_guide(shape)))
        .map(|shape| s.doc.object_name(shape));
    let overflow = fit.overflow();
    let mut keep = false;
    let mut convert = false;
    Text::new(match (&name, fit.guide) {
        (Some(name), _) => format!("Guide · {name}"),
        (_, Some(_)) => "Guide missing · Using the saved curve".into(),
        _ => "Using the saved curve".into(),
    }).shade(Shade::Muted).show(ui);
    let entries = [Entry::new(false, "Above"), Entry::new(true, "Below")];
    Field::new("Side").show(ui, |ui, _| {
        Segmented::new("Side of path", Bind::bound(&mut fit.below), &entries).show(ui);
    });
    let mut start = Some(fit.start_mm);
    let length = fit.track().map_or(1.0, |track| track.length);
    inspector::setting(ui, "Start along path", &mut start, "mm", 0.0..=length, 0.5);
    fit.start_mm = start.unwrap_or(fit.start_mm);
    let mut offset = Some(fit.offset_mm);
    inspector::setting(ui, "Baseline offset", &mut offset, "mm", 0.0..=200.0, 0.5);
    fit.offset_mm = offset.unwrap_or(fit.offset_mm);
    if overflow > 0.05 {
        Text::new(format!("Text extends {overflow:.1} mm past the guide.")).show(ui);
    }
    Row::new().wrap(true).show(ui, |ui, _| {
        if Button::new("Reverse path").tooltip("You can also Shift-click the round start handle").show(ui).clicked() {
            fit.reversed = !fit.reversed;
        }
        if Button::new("Choose guide").show(ui).clicked() {
            s.begin_guide_pick(id);
            ui.ctx().request_repaint();
        }
        if name.is_none() && fit.guide.is_some() && Button::new("Keep saved curve").show(ui).clicked() {
            keep = true;
        }
        if Button::new("Convert to outlines").tooltip("Keep the current lettering as vector paths").show(ui).clicked() {
            convert = true;
        }
    });
    if keep {
        s.answer_missing_guide(id, true);
        ui.ctx().request_repaint();
    }
    convert
}

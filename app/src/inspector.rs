//! The right dock's editing surfaces: the Objects tree with its stacking
//! footer, and the Design tab's pages (Transform, Align, Modify, Style).
//! Commands here are the same ones the Object menu, shortcuts and the
//! command field run (`chrome::Action`).

use std::collections::HashMap;

use craft::behavior::EditEvent;
use craft::egui::Ui;
use craft::theme::Variant;
use craft::ui::buttons::{Button, IconButton};
use craft::ui::choice::Segmented;
use craft::ui::contract::{Bind, Entry, LabelScheme, Props as _, Show as _, ShowContainer as _, Sizing};
use craft::ui::display::{Elide, Shade, Text};
use craft::ui::form::{Field, FieldGroup, SliderField};
use craft::ui::layout_components::Row;
use craft::ui::list::ListRow;
use craft::ui::pickers::Select;
use craft::ui::sections::Section;
use craft::ui::choice::Switch;
use craft::ui::style::TypeRole;
use craft::ui::text::{NumberField, StepArrows};

use super::chrome::Action;
use super::{Studio, icon};
use crate::arrange::Align;
use crate::doc::{Kind, Shape};
use crate::ops;

/// The Design tab's pages.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(super) enum Page {
    #[default]
    Transform,
    Align,
    Modify,
    Style,
}

/// A number field's edit this pass: the new value, and whether it starts a
/// new undo step (a typed commit, one click, or the start of a held arrow).
struct Edited {
    value: f64,
    new_step: bool,
}

/// A labelled number field. `None` when it didn't change this pass.
fn number(ui: &mut Ui, label: &str, value: f64, unit: &'static str, step: f64, enabled: bool) -> Option<Edited> {
    let mut v = Some(value);
    let mut new_step = false;
    Field::new(label.to_string()).show(ui, |ui, _| {
        let out = NumberField::new(label.to_string(), Bind::bound(&mut v))
            .unit(unit)
            .step(step)
            .max_decimals(2)
            .step_keeps_decimals()
            .step_arrows(StepArrows::Trailing)
            .enabled(enabled)
            .show(ui);
        new_step = out.edit.events.iter().any(|e| matches!(e, EditEvent::Begin { .. } | EditEvent::Set { .. }));
    });
    match v {
        Some(n) if n != value && n.is_finite() => Some(Edited { value: n, new_step }),
        _ => None,
    }
}

impl Studio {
    /// Runs `f` (which makes its own undo step) so that a field gesture's
    /// later passes fold into the step its first pass made.
    fn edit_step(&mut self, new_step: bool, f: impl FnOnce(&mut crate::doc::Doc)) {
        let depth = self.doc.undo_depth();
        f(&mut self.doc);
        if !new_step && depth > 0 {
            self.doc.merge_undo_to(depth);
        }
    }
}

// ---------------------------------------------------------------- Objects

/// One row of the Objects tree: a whole unit (a shape, or an outer group).
struct Unit {
    /// The outer group's id, or `None` for a loose shape.
    group: Option<u64>,
    /// Member shape ids, frontmost first.
    members: Vec<u64>,
}

/// The document's units, frontmost first.
fn units_front_first(s: &Studio) -> Vec<Unit> {
    let mut out: Vec<Unit> = vec![];
    let mut at: HashMap<u64, usize> = HashMap::new();
    for sh in s.doc.shapes.iter().rev() {
        match sh.group.first() {
            Some(&g) => match at.get(&g) {
                Some(&i) => out[i].members.push(sh.id),
                None => {
                    at.insert(g, out.len());
                    out.push(Unit { group: Some(g), members: vec![sh.id] });
                }
            },
            None => out.push(Unit { group: None, members: vec![sh.id] }),
        }
    }
    out
}

fn glyph(kind: &Kind) -> &'static str {
    match kind {
        Kind::Rect => "rectangle",
        Kind::Ellipse => "circle",
        Kind::Line => "slash",
        Kind::Polygon(_) => "pentagon",
        Kind::Star(_) => "star",
        Kind::Text(_) => "text",
        Kind::Trace(_) => "image",
        Kind::Imported(_) | Kind::Path(_) => "layers",
    }
}

/// The written output of some shapes: "Cut · 1", "Skip" or "Mixed".
fn output_label<'a>(shapes: impl Iterator<Item = &'a Shape>) -> &'static str {
    let (mut cut, mut skip) = (false, false);
    for s in shapes {
        if s.cut { cut = true } else { skip = true }
    }
    match (cut, skip) {
        (true, true) => "Mixed",
        (false, true) => "Skip",
        _ => "Cut · 1",
    }
}

pub(super) fn objects_panel(ui: &mut Ui, s: &mut Studio) {
    if s.doc.shapes.is_empty() {
        Text::new("No shapes yet. Draw one with the tools, or open an SVG.").shade(Shade::Muted).show(ui);
        return;
    }
    let units = units_front_first(s);
    let mut picked: Option<u64> = None;
    let mut toggle: Option<u64> = None;
    for u in &units {
        let first = s.doc.shapes.iter().find(|x| x.id == u.members[0]).cloned();
        let Some(first) = first else { continue };
        let selected = u.members.iter().all(|m| s.doc.is_selected(*m));
        match u.group {
            None => {
                let row = ListRow::new(first.name())
                    .id_salt(("object", first.id))
                    .sizing(Sizing::FillWidth)
                    .selected(selected)
                    .icon(icon(glyph(&first.kind)).into())
                    .trailing(output_label(std::iter::once(&first)))
                    .show(ui);
                if row.response.clicked() {
                    picked = Some(first.id);
                }
            }
            Some(g) => {
                let open = s.expanded.contains(&g);
                let members: Vec<Shape> = u.members.iter().filter_map(|m| s.doc.shapes.iter().find(|x| x.id == *m).cloned()).collect();
                Row::new().show(ui, |ui, _| {
                    let (glyph, label) = if open { ("chevron_down", "Collapse group") } else { ("chevron_right", "Expand group") };
                    if IconButton::new(icon(glyph)).label(label).variant(Variant::GHOST).show(ui).clicked() {
                        toggle = Some(g);
                    }
                    let row = ListRow::new(format!("Group · {}", members.len()))
                        .id_salt(("group", g))
                        .sizing(Sizing::FillWidth)
                        .selected(selected)
                        .icon(icon("layers").into())
                        .trailing(output_label(members.iter()))
                        .show(ui);
                    if row.response.clicked() {
                        picked = Some(first.id);
                    }
                });
                if open {
                    for m in &members {
                        Row::new().show(ui, |ui, _| {
                            ui.add_space(28.0);
                            let row = ListRow::new(m.name())
                                .id_salt(("member", m.id))
                                .sizing(Sizing::FillWidth)
                                .selected(selected)
                                .icon(icon(glyph(&m.kind)).into())
                                .trailing(output_label(std::iter::once(m)))
                                .show(ui);
                            // a member selects its outer group
                            if row.response.clicked() {
                                picked = Some(m.id);
                            }
                        });
                    }
                }
            }
        }
    }
    if let Some(g) = toggle
        && !s.expanded.remove(&g)
    {
        s.expanded.insert(g);
    }
    if let Some(id) = picked {
        let shift = ui.input(|i| i.modifiers.shift);
        s.doc.select_unit(id, shift);
    }
}

/// The Objects footer: stacking order, then Group and Ungroup.
pub(super) fn objects_footer(ui: &mut Ui, s: &mut Studio) {
    let any = !s.doc.selected.is_empty();
    let grouped = s.doc.selection().any(|x| !x.group.is_empty());
    let units = s.doc.units().len();
    for (action, glyph) in [
        (Action::Back, "align_edge_bottom"),
        (Action::Backward, "arrow_down"),
        (Action::Forward, "arrow_up"),
        (Action::Front, "align_edge_top"),
    ] {
        IconButton::command(icon(glyph), action).enabled(any).show(ui);
    }
    Button::command(Action::Group).enabled(units >= 2).show(ui);
    Button::command(Action::Ungroup).enabled(grouped).show(ui);
}

// ---------------------------------------------------------------- Design

pub(super) fn design_panel(ui: &mut Ui, s: &mut Studio) {
    let pages = [
        Entry::new(Page::Transform, "Transform"),
        Entry::new(Page::Align, "Align"),
        Entry::new(Page::Modify, "Modify"),
        Entry::new(Page::Style, "Style"),
    ];
    Segmented::new("Design page", Bind::bound(&mut s.page), &pages).show(ui);
    match s.page {
        Page::Transform => transform_page(ui, s),
        Page::Align => align_page(ui, s),
        Page::Modify => modify_page(ui, s),
        Page::Style => style_page(ui, s),
    }
}

fn nothing_selected(ui: &mut Ui, what: &str) {
    Text::new(format!("Select a shape or a group to {what}.")).shade(Shade::Muted).show(ui);
}

fn transform_page(ui: &mut Ui, s: &mut Studio) {
    let Some((lo, hi)) = s.doc.selection_bounds() else {
        nothing_selected(ui, "place, size or turn it");
        return;
    };
    let units = s.doc.units();
    let single: Option<Shape> = (s.doc.selected.len() == 1).then(|| s.doc.selection().next().cloned()).flatten();
    let title = match (&single, units.len()) {
        (Some(sh), _) => sh.name(),
        (None, 1) => format!("Group · {} shapes", s.doc.selected.len()),
        (None, n) => format!("{n} objects"),
    };
    Text::new(title).role(TypeRole::Title).elide(Elide::Middle).show(ui);

    let (w, h) = (hi.0 - lo.0, hi.1 - lo.1);
    FieldGroup::new("Position and size").labels(LabelScheme::Inspector).show(ui, |ui, _| {
        if let Some(e) = number(ui, "X", lo.0, "mm", 0.1, true) {
            s.edit_step(e.new_step, |d| d.set_selection_box(Some(e.value), None, None, None));
        }
        if let Some(e) = number(ui, "Y", lo.1, "mm", 0.1, true) {
            s.edit_step(e.new_step, |d| d.set_selection_box(None, Some(e.value), None, None));
        }
        let lock = s.lock_ratio;
        if let Some(e) = number(ui, "Width", w, "mm", 0.1, w > 1e-9) {
            let nw = e.value.max(0.01);
            let nh = if lock && w > 1e-9 { Some(h * nw / w) } else { None };
            s.edit_step(e.new_step, |d| d.set_selection_box(None, None, Some(nw), nh));
        }
        if let Some(e) = number(ui, "Height", h, "mm", 0.1, h > 1e-9) {
            let nh = e.value.max(0.01);
            let nw = if lock && h > 1e-9 { Some(w * nh / h) } else { None };
            s.edit_step(e.new_step, |d| d.set_selection_box(None, None, nw, Some(nh)));
        }
    });
    Switch::new(Bind::bound(&mut s.lock_ratio)).label("Keep width and height in proportion").show(ui);

    // an absolute angle belongs to one shape; a group or several turn by steps
    let loose = units.iter().all(|u| u.len() == 1);
    let angle = single.as_ref().map_or(0.0, |sh| sh.rot);
    FieldGroup::new("Rotation").labels(LabelScheme::Inspector).show(ui, |ui, _| {
        if let Some(e) = number(ui, "Angle", angle, "°", 1.0, loose) {
            s.edit_step(e.new_step, |d| d.set_rotation(e.value));
        }
    });
    Text::new("Rotate by").shade(Shade::Muted).show(ui);
    Row::new().wrap(true).show(ui, |ui, _| {
        for deg in [-45.0, 45.0, -90.0, 90.0, 180.0] {
            if Button::new(format!("{deg:+}°")).show(ui).clicked() {
                s.doc.rotate_selected(deg);
            }
        }
    });
    Text::new("Rotate to").shade(Shade::Muted).show(ui);
    Row::new().wrap(true).show(ui, |ui, _| {
        for deg in [0.0, 90.0, 180.0, 270.0] {
            if Button::new(format!("{deg}°")).enabled(loose).show(ui).clicked() {
                s.doc.set_rotation(deg);
            }
        }
    });
    Row::new().wrap(true).show(ui, |ui, _| {
        IconButton::command(icon("flip_horizontal"), Action::FlipX).show(ui);
        IconButton::command(icon("flip_vertical"), Action::FlipY).show(ui);
    });

    output_select(ui, s);

    if let Some(sh) = single {
        let mut edited = sh.clone();
        if let Kind::Text(spec) = &sh.kind {
            FieldGroup::new("Typography").labels(LabelScheme::Inspector).show(ui, |ui, _| {
                super::text_fields(ui, s, spec, &mut edited);
            });
        }
        if let Kind::Trace(spec) = &sh.kind {
            super::trace_fields(ui, s, spec, &mut edited);
        }
        if edited != sh {
            s.doc.checkpoint();
            if let Some(t) = s.doc.shapes.iter_mut().find(|t| t.id == sh.id) {
                *t = edited;
            }
        }
    }
}

/// What the machine does with the selection. Sketch (tool 2) arrives with the pen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Output {
    Cut,
    Skip,
    Mixed,
}

fn output_select(ui: &mut Ui, s: &mut Studio) {
    let (mut cut, mut skip) = (false, false);
    for x in s.doc.selection() {
        if x.cut { cut = true } else { skip = true }
    }
    let now = match (cut, skip) {
        (true, true) => Output::Mixed,
        (false, true) => Output::Skip,
        _ => Output::Cut,
    };
    let mut pick = now;
    let mut entries = vec![Entry::new(Output::Cut, "Cut · Tool 1"), Entry::new(Output::Skip, "Skip")];
    if now == Output::Mixed {
        entries.push(Entry::new(Output::Mixed, "Mixed"));
    }
    Field::new("Output").show(ui, |ui, _| {
        Select::new("Output", Bind::bound(&mut pick), &entries).sizing(Sizing::FillWidth).show(ui);
    });
    if pick != now && pick != Output::Mixed {
        s.doc.checkpoint();
        for x in s.doc.selection_mut() {
            x.cut = pick == Output::Cut;
        }
    }
}

fn align_page(ui: &mut Ui, s: &mut Studio) {
    let units = s.doc.units().len();
    if units == 0 {
        nothing_selected(ui, "align it");
        return;
    }
    let refs = [Entry::new(false, "Selection"), Entry::new(true, "Page")];
    Segmented::new("Align to", Bind::bound(&mut s.align_to_page), &refs).show(ui);
    let (w, h) = s.mat_area();
    let page = ((0.0, 0.0), (w, h));
    let to = s.align_to_page.then_some(page);
    let can = to.is_some() || units >= 2;
    if !can {
        Text::new("Aligning to the selection needs two or more objects; choose Page to align one.").shade(Shade::Muted).show(ui);
    }
    Row::new().wrap(true).show(ui, |ui, _| {
        for (a, glyph, label) in [
            (Align::Left, "align_edge_left", "Align left"),
            (Align::CenterH, "align_edge_hcenter", "Align centre (X)"),
            (Align::Right, "align_edge_right", "Align right"),
            (Align::Top, "align_edge_top", "Align top"),
            (Align::Middle, "align_edge_vcenter", "Align centre (Y)"),
            (Align::Bottom, "align_edge_bottom", "Align bottom"),
        ] {
            if IconButton::new(icon(glyph)).label(label).tooltip(label).enabled(can).show(ui).clicked() {
                s.doc.align(a, to);
            }
        }
    });
    if Button::new("Centre both axes").enabled(can).show(ui).clicked() {
        let depth = s.doc.undo_depth();
        s.doc.align(Align::CenterH, to);
        s.doc.align(Align::Middle, to);
        s.doc.merge_undo_to(depth + 1);
    }
    Section::fixed("Spacing").show(ui, |ui, _| {
        Row::new().wrap(true).show(ui, |ui, _| {
            if IconButton::new(icon("distribute_horizontal")).label("Space evenly across").tooltip("Space evenly across").enabled(units >= 3).show(ui).clicked() {
                s.doc.distribute(true);
            }
            if IconButton::new(icon("distribute_vertical")).label("Space evenly down").tooltip("Space evenly down").enabled(units >= 3).show(ui).clicked() {
                s.doc.distribute(false);
            }
        });
        if units < 3 {
            Text::new("Equal gaps need three or more objects.").shade(Shade::Muted).show(ui);
        }
    });
    if Button::new("Centre on page").show(ui).clicked() {
        s.doc.center_in(page);
    }
}

fn modify_page(ui: &mut Ui, s: &mut Studio) {
    let shapes: Vec<Shape> = s.doc.selection().cloned().collect();
    if shapes.is_empty() {
        nothing_selected(ui, "change its outline");
        return;
    }
    let closed = |x: &Shape| x.world().iter().any(|c| c.len() > 3 && c.first() == c.last());
    let two_plus = shapes.len() >= 2;
    let exactly_two_closed = shapes.len() == 2 && shapes.iter().all(closed);
    let multi_contour = shapes.iter().any(|x| x.base.len() > 1);
    let run = |s: &mut Studio, label: &str, r: Result<(), String>| {
        s.note = match r {
            Ok(()) => format!("{label} done"),
            Err(e) => e,
        };
    };
    Section::fixed("Combine").show(ui, |ui, _| {
        Row::new().wrap(true).show(ui, |ui, _| {
            for (label, op) in [("Weld", ops::Combine::Weld), ("Intersect", ops::Combine::Intersect), ("Subtract", ops::Combine::Subtract)] {
                if Button::new(label).enabled(two_plus).show(ui).clicked() {
                    let r = ops::combine(&mut s.doc, op);
                    run(s, label, r);
                }
            }
        });
        Row::new().wrap(true).show(ui, |ui, _| {
            if Button::new("Crop").enabled(exactly_two_closed).tooltip("Keep the part of the lower shape inside the upper one").show(ui).clicked() {
                let r = ops::crop(&mut s.doc);
                run(s, "Crop", r);
            }
            if Button::new("Subtract all").enabled(two_plus).tooltip("Cut every upper shape out of the bottom one").show(ui).clicked() {
                let r = ops::subtract_all(&mut s.doc);
                run(s, "Subtract all", r);
            }
            if Button::new("Divide").enabled(two_plus).tooltip("Split overlapping shapes into separate pieces").show(ui).clicked() {
                let r = ops::divide(&mut s.doc);
                run(s, "Divide", r);
            }
            if Button::new("Detach lines").enabled(multi_contour).tooltip("Make each outline of a shape its own shape").show(ui).clicked() {
                let r = ops::detach_lines(&mut s.doc);
                run(s, "Detach lines", r);
            }
        });
        Text::new("Subtract and Crop work on the bottom shape of the selection.").shade(Shade::Muted).show(ui);
    });
    Section::fixed("Offset").show(ui, |ui, _| {
        SliderField::new("Distance (mm)", Bind::bound(&mut s.offset_mm), -10.0..=10.0).step(0.5).show(ui);
        Switch::new(Bind::bound(&mut s.offset_round)).label("Round corners").show(ui);
        if Button::new("Add offset outline").enabled(s.offset_mm != 0.0).show(ui).clicked() {
            let r = ops::offset(&mut s.doc, s.offset_mm, s.offset_round);
            run(s, "Offset", r);
        }
    });
}

fn style_page(ui: &mut Ui, _s: &mut Studio) {
    Text::new("Fill and line colours, document swatches and Select by colour come next. Colour never changes what is cut.")
        .shade(Shade::Muted)
        .show(ui);
}

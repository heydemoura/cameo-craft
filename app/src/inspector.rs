//! The right dock's editing surfaces: the Objects tree with its stacking
//! footer, and the Design tab's pages (Transform, Align, Modify, Style).
//! Commands here are the same ones the Object menu, shortcuts and the
//! command field run (`chrome::Action`).

use std::borrow::Cow;
use std::collections::HashMap;

use craft::behavior::{DisplayOrder, ItemSource, Selection};

use craft::behavior::EditEvent;
use craft::egui::Ui;
use craft::theme::Variant;
use craft::ui::buttons::{Button, IconButton};
use craft::ui::choice::Segmented;
use craft::ui::contract::{Bind, CollectionEvent, Entry, SelectMode, ShowCollection as _, LabelScheme, Props as _, Show as _, ShowContainer as _, Sizing};
use craft::ui::display::{Elide, Shade, Text};
use craft::ui::form::{Field, FieldDecimals, FieldGroup, SliderField, SliderFieldLayout};
use craft::ui::layout_components::Row;
use craft::ui::list::{List, ListRow};
use craft::ui::menu::Menu;
use craft::ui::pickers::Select;
use craft::ui::sections::Section;
use craft::ui::choice::Switch;
use craft::ui::style::TypeRole;
use craft::ui::text::{NumberField, StepArrows};

use super::chrome::Action;
use super::{Studio, icon};
use crate::arrange::Align;
use crate::doc::{Channel, Doc, Kind, Output, Pt, Rgb, Shape};
use craft::behavior::Mixed;
use craft::theme::{Rgba, Srgba};
use craft::ui::choice::Swatch;
use crate::color;
use crate::regmarks::RegMarks;
use crate::replicate::Side;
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

/// The same physical clearance control in Properties and Cut Preview.
/// Padding is downstream of tracing, so changing it never reprocesses pixels.
pub(super) fn padding_field(ui: &mut Ui, s: &mut Studio, id: u64, mm: f64) {
    let locked = s.doc.shapes.iter().find(|shape| shape.id == id).is_some_and(|shape| s.doc.locked(shape));
    let mut value = mm;
    let mut gesture = None;
    FieldGroup::new("Trace clearance").labels(LabelScheme::Inspector).show(ui, |ui, _| {
        Field::new("Cut padding").show(ui, |ui, _| {
            let out = SliderField::new("Cut padding", Bind::bound(&mut value), 0.0..=10.0)
                .layout(SliderFieldLayout::Inline)
                .field_sizing(Sizing::Content)
                .unit("mm")
                .step(0.1)
                .typed_decimals(2)
                .field_decimals(FieldDecimals::AtMost(2))
                .enabled(!s.cutting && !locked)
                .show(ui);
            gesture = out.edit.events.iter().find_map(EditEvent::id);
        });
    });
    if !locked && value != mm && value.is_finite() {
        // Begin can precede the first changed value. Only coalesce updates
        // of the same gesture, never the preceding Trace command.
        let new_step = gesture.is_none() || gesture != s.padding_gesture;
        s.padding_gesture = gesture;
        s.edit_step(new_step, |doc| {
            doc.checkpoint();
            if let Some(Shape { kind: Kind::Trace(t), .. }) = doc.shapes.iter_mut().find(|sh| sh.id == id) {
                t.padding.mm = value;
            }
        });
        s.confirm = None;
        if let Some(sh) = s.doc.shapes.iter().find(|sh| sh.id == id) {
            s.note = match sh.cut_paths() {
                Ok(cs) => format!("{} cut {} · {value} mm padding", cs.len(), if cs.len() == 1 { "path" } else { "paths" }),
                Err(why) => why,
            };
        }
    }
}

pub(super) fn bleed_field(ui: &mut Ui, s: &mut Studio, id: u64) {
    let Some(shape) = s.doc.shapes.iter().find(|shape| shape.id == id) else { return };
    let Kind::Picture(p) = &shape.kind else { return };
    let before = p.bleed.mm;
    let enabled = !s.cutting && !s.doc.locked(shape);
    let mut mm = before;
    let mut gesture = None;
    FieldGroup::new("Print edge colour").labels(LabelScheme::Inspector).show(ui, |ui, _| {
        Field::new("Print bleed").show(ui, |ui, _| {
            let out = SliderField::new("Print bleed", Bind::bound(&mut mm), 0.0..=crate::bleed::MAX_MM)
                .layout(SliderFieldLayout::Inline).field_sizing(Sizing::Content)
                .unit("mm").step(0.25).typed_decimals(2).field_decimals(FieldDecimals::AtMost(2))
                .enabled(enabled).show(ui);
            gesture = out.edit.events.iter().find_map(EditEvent::id);
        });
    });
    if enabled && mm != before && (0.0..=crate::bleed::MAX_MM).contains(&mm) {
        let new_step = gesture.is_none() || gesture != s.bleed_gesture;
        s.bleed_gesture = gesture;
        s.edit_step(new_step, |doc| {
            doc.checkpoint();
            if let Some(Shape { kind: Kind::Picture(p), .. }) = doc.shapes.iter_mut().find(|shape| shape.id == id) {
                p.bleed = crate::bleed::Bleed::with_mm(mm);
            }
        });
    }
    Text::new("Amber shows added print ink. The red blade path keeps its position.").shade(Shade::Muted).show(ui);
}

// ---------------------------------------------------------------- Objects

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
        Kind::Picture(_) => "image",
    }
}

/// The output of some shapes as the tree writes it: one label, or "Mixed".
fn output_label<'a>(shapes: impl Iterator<Item = &'a Shape>) -> &'static str {
    let mut seen: Option<Output> = None;
    let mut has_picture = false;
    for s in shapes {
        if matches!(s.kind, Kind::Picture(_)) {
            has_picture = true;
            continue;
        }
        match seen {
            None => seen = Some(s.output),
            Some(o) if o != s.output => return "Mixed",
            _ => {}
        }
    }
    seen.map_or(if has_picture { "Print only" } else { "" }, Output::label)
}

fn row_status(output: &str, locked: bool, hidden: bool) -> String {
    [locked.then_some("Locked"), hidden.then_some("Hidden on canvas"), Some(output)]
        .into_iter().flatten().filter(|text| !text.is_empty()).collect::<Vec<_>>().join(" · ")
}

/// The rows of the Objects tree: units front first, members under open groups.
struct Rows {
    /// (key, depth, is_group); a group's key is its group id, a shape's its id
    rows: Vec<(u64, usize, bool)>,
    names: Vec<String>,
    open: Vec<bool>,
}

impl DisplayOrder<u64> for Rows {
    fn len(&self) -> usize {
        self.rows.len()
    }
    fn key(&self, at: usize) -> u64 {
        self.rows[at].0
    }
    fn index_of(&self, key: &u64) -> Option<usize> {
        self.rows.iter().position(|r| r.0 == *key)
    }
    fn depth(&self, at: usize) -> usize {
        self.rows[at].1
    }
    fn has_children(&self, at: usize) -> bool {
        self.rows[at].2
    }
    fn open(&self, at: usize) -> bool {
        self.open[at]
    }
    fn text(&self, at: usize) -> Option<Cow<'_, str>> {
        Some(Cow::Borrowed(&self.names[at]))
    }
}

impl ItemSource<u64> for Rows {}

pub(super) fn objects_panel(ui: &mut Ui, s: &mut Studio) {
    if s.doc.shapes.is_empty() {
        Text::new("Draw a shape or drop an image, PDF or SVG onto the page.").shade(Shade::Muted).show(ui);
        return;
    }
    let objects_id = ui.make_persistent_id("objects-tree");
    // In isolation, a focused tree uses Escape to go up instead of deselecting rows.
    if craft::ui::runtime::focus::focused_rec(ui.ctx()).is_some_and(|rec| rec.stop.root == objects_id) {
        s.leave_group_on_escape(ui.ctx());
    }
    let mut children: HashMap<Option<u64>, Vec<u64>> = HashMap::new();
    let mut seen = std::collections::HashSet::new();
    let mut groups: HashMap<u64, Vec<&Shape>> = HashMap::new();
    let mut leaves = HashMap::new();
    for shape in s.doc.shapes.iter().rev().filter(|shape| s.doc.in_scope(shape)) {
        let mut parent = None;
        for &group in &shape.group[s.doc.scope.len()..] {
            groups.entry(group).or_default().push(shape);
            if seen.insert(group) {
                children.entry(parent).or_default().push(group);
            }
            parent = Some(group);
        }
        children.entry(parent).or_default().push(shape.id);
        leaves.insert(shape.id, shape);
    }
    let mut rows = Rows { rows: vec![], names: vec![], open: vec![] };
    let mut look: HashMap<u64, (&'static str, String, String)> = HashMap::new();
    let mut members_of: HashMap<u64, Vec<u64>> = HashMap::new();
    let mut picked = vec![];
    let mut todo: Vec<(u64, usize)> = children.remove(&None).unwrap_or_default().into_iter().rev().map(|id| (id, 0)).collect();
    while let Some((id, depth)) = todo.pop() {
        if let Some(members) = groups.get(&id) {
            let open = s.expanded.contains(&id);
            let name = s.doc.layer_name(id).map_or_else(|| format!("Group · {}", members.len()), str::to_owned);
            rows.rows.push((id, depth, true));
            rows.names.push(name.clone());
            rows.open.push(open);
            let status = row_status(output_label(members.iter().copied()),
                members.iter().any(|shape| s.doc.locked(shape)), members.iter().all(|shape| s.doc.hidden(shape)));
            look.insert(id, ("layers", name, status));
            members_of.insert(id, members.iter().map(|shape| shape.id).collect());
            if depth == 0 && members.iter().all(|shape| s.doc.is_selected(shape.id)) {
                picked.push(id);
            }
            if open && let Some(child_ids) = children.get(&Some(id)) {
                todo.extend(child_ids.iter().rev().map(|&child| (child, depth + 1)));
            }
        } else if let Some(shape) = leaves.get(&id) {
            let name = s.doc.object_name(shape);
            rows.rows.push((id, depth, false));
            rows.names.push(name.clone());
            rows.open.push(false);
            let status = row_status(output_label(std::iter::once(*shape)), s.doc.locked(shape), s.doc.hidden(shape));
            look.insert(id, (glyph(&shape.kind), name, status));
            if depth == 0 && s.doc.is_selected(id) {
                picked.push(id);
            }
        }
    }
    let before = picked.clone();
    let mut sel = Selection::new(picked, before.first().copied(), before.first().copied());
    let out = List::<u64>::new("Objects")
        .id(objects_id)
        .tree(true)
        .rename(true)
        .row_menu()
        .natural_height(true)
        .select(SelectMode::Multi)
        .selection(Bind::bound(&mut sel))
        .show_items(ui, &rows, &mut |key, _| {
            let (g, name, output) = look.get(key).cloned().unwrap_or_default();
            let at = rows.index_of(key).unwrap_or(0);
            let row = ListRow::new(name).depth(rows.rows[at].1).icon(icon(g).into()).trailing(output);
            if rows.rows[at].2 { row.group(rows.open[at]) } else { row }
        });
    for event in &out.events {
        if let CollectionEvent::Open(change) = event {
            if change.open {
                s.expanded.insert(change.key);
            } else {
                s.expanded.remove(&change.key);
            }
        }
    }
    if sel.items != before {
        // A row selects its direct child unit in the current editing scope.
        let mut ids: Vec<u64> = vec![];
        for k in &sel.items {
            match members_of.get(k) {
                Some(m) => ids.extend(m),
                None => ids.push(*k),
            }
        }
        s.doc.selected = ids;
        s.doc.complete_groups();
        s.doc.touched();
    }
    for event in &out.events {
        if let CollectionEvent::Rename(EditEvent::Commit { after, .. }) = event {
            let mut details = s.doc.layers.get(&after.key).cloned().unwrap_or_default();
            let name: String = after.name.trim().chars().filter(|c| !c.is_control()).take(crate::layers::MAX_NAME).collect();
            details.name = (!name.is_empty()).then_some(name);
            s.doc.set_layer(after.key, details);
        }
    }
    if let Some(id) = out.menu.as_ref().map(|request| request.key) {
        let mut details = s.doc.layers.get(&id).cloned().unwrap_or_default();
        let mut entries = vec![
            Entry::new("rename", "Rename"),
            Entry::new("lock", if details.locked { "Unlock editing" } else { "Lock editing" }),
            Entry::new("hide", if details.hidden { "Show on canvas" } else { "Hide on canvas only" }),
        ];
        if !details.locked && rows.index_of(&id).is_some_and(|at| rows.rows[at].1 == 0 && rows.rows[at].2) {
            entries.push(Entry::new("edit", "Edit group"));
        }
        match Menu::context("Object options", &out.response).pick(ui, &entries).picked {
            Some("rename") => craft::ui::contract::request_rename(ui.ctx(), out.response.id, &id),
            Some("lock") => {
                details.locked = !details.locked;
                s.doc.set_layer(id, details);
                s.view.cancel_gesture();
            }
            Some("hide") => {
                details.hidden = !details.hidden;
                s.doc.set_layer(id, details);
                s.view.cancel_gesture();
            }
            Some("edit") if s.doc.open_group(id) => s.began_group_edit(),
            _ => {}
        }
    }
}

/// The Objects footer: stacking order, then Group and Ungroup.
pub(super) fn objects_footer(ui: &mut Ui, s: &mut Studio) {
    let any = !s.doc.selected.is_empty();
    let grouped = s.doc.selection().any(|x| x.group.len() > s.doc.scope.len());
    let units = s.doc.units().len();
    craft::ui::layout_components::Stack::new().show(ui, |ui, _| {
        Row::new().wrap(true).show(ui, |ui, _| {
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
        });
        if !s.doc.scope.is_empty() || s.doc.selected_group().is_some() {
            Row::new().wrap(true).show(ui, |ui, _| {
                if !s.doc.scope.is_empty() {
                    Button::command(Action::LeaveGroup).show(ui);
                }
                if s.doc.selected_group().is_some() {
                    Button::command(Action::EditGroup).show(ui);
                }
                if !s.doc.scope.is_empty() {
                    let name = s.doc.scope.last().and_then(|&id| s.doc.layer_name(id));
                    let scope = name.map_or_else(|| "Editing group".into(), |name| format!("Editing {name}"));
                    Text::new(scope).elide(Elide::End).shade(Shade::Muted).show(ui);
                }
            });
        }
    });
}

// ---------------------------------------------------------------- Design

fn point_panel(ui: &mut Ui, s: &mut Studio) {
    Section::fixed("Edit points").show(ui, |ui, _| {
        let single = s.doc.selection().next().filter(|_| s.doc.selected.len() == 1);
        if let Some(shape) = single.filter(|shape| crate::canvas::points::editable(shape, &s.doc.scope)) {
            Text::new(shape.name()).role(TypeRole::Title).elide(Elide::Middle).show(ui);
            if let Some((index, count, (x, y))) = s.view.points.details(&s.doc) {
                Text::new(format!("Point {index} of {count}")).role(TypeRole::BodyStrong).show(ui);
                FieldGroup::new("Point position").labels(LabelScheme::Inspector).show(ui, |ui, _| {
                    let mut p = (x, y);
                    for (axis, value) in [("X", x), ("Y", y)] {
                        if let Some(e) = number(ui, axis, value, "mm", 0.1, true) {
                            if axis == "X" { p.0 = e.value } else { p.1 = e.value }
                            let depth = s.doc.undo_depth();
                            if s.view.points.move_to(&mut s.doc, p) && !e.new_step && depth > 0 {
                                s.doc.merge_undo_to(depth);
                            }
                        }
                    }
                });
                Text::new("Use the arrow keys to nudge a point by 1 mm. Hold Shift for 10 mm.").shade(Shade::Muted).show(ui);
            } else {
                Text::new("Click a point to edit its position or remove it. Zoom in to separate nearby points.").shade(Shade::Muted).show(ui);
            }
        } else {
            Text::new("Choose one vector shape. Open its group first if needed. Text, pictures and live traces keep their own editing tools.").shade(Shade::Muted).show(ui);
        }
        Row::new().wrap(true).show(ui, |ui, _| {
            if Button::new("Delete point").enabled(s.view.points.can_delete(&s.doc)).show(ui).clicked() {
                s.view.points.delete(&mut s.doc);
            }
            if Button::new("Done").show(ui).clicked() {
                s.choose_tool(crate::Tool::Select);
            }
        });
    });
}

pub(super) fn design_panel(ui: &mut Ui, s: &mut Studio) {
    if s.tool == crate::Tool::Points {
        return point_panel(ui, s);
    }
    if s.tool == crate::Tool::Freehand {
        Section::fixed("Freehand").show(ui, |ui, _| {
            SliderField::new("Smoothing (%)", Bind::bound(&mut s.view.smoothing), 0.0..=100.0).step(1.0).show(ui);
            Switch::new(Bind::bound(&mut s.view.close_path)).label("Close each path").show(ui);
            Text::new("Settings apply to your next stroke. Use 0% to keep sharp corners.").shade(Shade::Muted).show(ui);
        });
    }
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
        (Some(sh), _) => s.doc.object_name(sh),
        (None, 1) => format!("Group · {} shapes", s.doc.selected.len()),
        (None, n) => format!("{n} objects"),
    };
    Text::new(title).role(TypeRole::Title).elide(Elide::Middle).show(ui);

    // Linked artwork gets its own cut controls without selecting a child.
    let linked = {
        let mut selection = s.doc.selection();
        match (selection.next(), selection.next(), selection.next()) {
            (Some(a), Some(b), None) if a.group.len() == s.doc.scope.len() + 1 && a.group == b.group => {
                match (&a.kind, &b.kind) {
                    (Kind::Picture(p), Kind::Trace(t)) if p.name == t.name => Some((a.id, b.clone())),
                    _ => None,
                }
            }
            _ => None,
        }
    };
    if let Some((picture, trace)) = linked
        && let Kind::Trace(spec) = &trace.kind
    {
        let mut detached = false;
        Section::new("Edit cut line").initially_open(true).show(ui, |ui, _| {
            let mut edited = trace.clone();
            super::trace_fields(ui, s, spec, &mut edited, Some(picture));
            if edited != trace {
                s.doc.checkpoint();
                if let Some(shape) = s.doc.shapes.iter_mut().find(|shape| shape.id == trace.id) {
                    *shape = edited;
                }
            }
            if Button::new("Detach cut line").show(ui).clicked() && s.doc.ungroup_selected() {
                s.doc.select_unit(trace.id, false);
                s.note = "The artwork and cut line can now be edited separately.".into();
                detached = true;
            }
        });
        if detached {
            return;
        }
    }

    // The trace choice should be reachable without scrolling past all transforms.
    let mut edited = single.clone();
    if let (Some(Shape { kind: Kind::Trace(spec), .. }), Some(shape)) = (&single, &mut edited) {
        super::trace_fields(ui, s, spec, shape, None);
    }
    if let Some(Shape { kind: Kind::Picture(_), id, .. }) = &single {
        bleed_field(ui, s, *id);
    }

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

    if let (Some(sh), Some(mut edited)) = (single, edited) {
        let mut new_step = true;
        if let Kind::Text(spec) = &sh.kind {
            FieldGroup::new("Typography").labels(LabelScheme::Inspector).show(ui, |ui, _| {
                new_step = super::text_fields(ui, s, spec, &mut edited);
            });
        }
        if edited != sh {
            if new_step {
                s.doc.checkpoint();
            } else {
                s.doc.touched();
            }
            if let Some(t) = s.doc.shapes.iter_mut().find(|t| t.id == sh.id) {
                *t = edited;
            }
        }
    }
}

/// What the machine does with the selection; a mixed selection shows "Mixed"
/// until one is picked.
fn output_select(ui: &mut Ui, s: &mut Studio) {
    let outs: Vec<Output> = s.doc.selection().filter(|x| !matches!(x.kind, Kind::Picture(_))).map(|x| x.output).collect();
    if outs.is_empty() {
        Text::new("Pictures print only. Select one picture and use Trace for cutting.").shade(Shade::Muted).show(ui);
        return;
    }
    let first = outs.first().copied();
    let now = if outs.iter().all(|o| Some(*o) == first) { first } else { None };
    let mut pick = now;
    let mut entries = vec![
        Entry::new(Some(Output::Cut), "Cut · Tool 1"),
        Entry::new(Some(Output::Sketch), "Sketch · Tool 2"),
        Entry::new(Some(Output::Skip), "Skip"),
    ];
    if now.is_none() {
        entries.push(Entry::new(None, "Mixed"));
    }
    Field::new("Output").show(ui, |ui, _| {
        Select::new("Output", Bind::bound(&mut pick), &entries).sizing(Sizing::FillWidth).show(ui);
    });
    if let Some(o) = pick
        && pick != now
    {
        s.doc.checkpoint();
        for x in s.doc.selection_mut().filter(|x| !matches!(x.kind, Kind::Picture(_))) {
            x.output = o;
        }
        s.doc.touched();
    }
    if now == Some(Output::Sketch) {
        Text::new("Sketching with a pen in holder 2 is coming; until then these shapes block sending.").shade(Shade::Muted).show(ui);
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
    let (w, h) = s.paper.area();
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
    Section::fixed("Nesting").show(ui, |ui, _| {
        FieldGroup::new("Clearance").labels(LabelScheme::Inspector).show(ui, |ui, _| {
            setting(ui, "Gap", &mut s.nesting.gap, "mm", 0.1..=100., 0.5);
            setting(ui, "Margin", &mut s.nesting.margin, "mm", 1.0..=100., 0.5);
        });
        Switch::new(Bind::bound(&mut s.nesting.turn)).label("Allow 90° turns").show(ui);
        let hint = if units < 2 {
            "Select at least two objects to nest."
        } else {
            "Groups move together. Other objects stay in place."
        };
        Text::new(hint).shade(Shade::Muted).show(ui);
        if Button::new("Nest on page").variant(Variant::PRIMARY).enabled(units >= 2).show(ui).clicked() {
            s.note = match s.doc.nest((w, h), s.mat_area(), s.marks, s.nesting) {
                Ok(0) => "Selection already nested".into(),
                Ok(n) => format!("Nested {n} objects on the page"),
                Err(reason) => reason,
            };
        }
    });
}

fn modify_page(ui: &mut Ui, s: &mut Studio) {
    let shapes: Vec<Shape> = s.doc.selection().cloned().collect();
    if shapes.is_empty() {
        nothing_selected(ui, "change its outline");
        return;
    }
    let closed = |x: &Shape| x.world().iter().any(|c| c.len() > 3 && c.first() == c.last());
    let two_plus = shapes.len() >= 2;
    let vectors = two_plus && shapes.iter().all(ops::closed_vector);
    // Crop: the backmost is the base, the frontmost the mask; others between stay
    let crop_ok = shapes.len() >= 2 && closed(&shapes[0]) && closed(&shapes[shapes.len() - 1]);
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
            if Button::new("Crop").enabled(crop_ok).tooltip("Keep the part of the lower shape inside the upper one").show(ui).clicked() {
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
            if Button::new("Exclude").enabled(vectors && shapes.len() == 2)
                .tooltip("Remove the overlap of two closed vectors. Text becomes outlines.").show(ui).clicked() {
                let r = ops::make_path(&mut s.doc, ops::PathAction::Exclude);
                run(s, "Exclude", r);
            }
        });
        Row::new().wrap(true).show(ui, |ui, _| {
            if Button::new("Make compound path").enabled(vectors)
                .tooltip("Keep all outlines and turn nested shapes into holes. Text becomes outlines.").show(ui).clicked() {
                let r = ops::make_path(&mut s.doc, ops::PathAction::Compound);
                run(s, "Compound path", r);
            }
            if Button::new("Detach lines").enabled(multi_contour).tooltip("Make each outline of a shape its own shape").show(ui).clicked() {
                let r = ops::detach_lines(&mut s.doc);
                run(s, "Detach lines", r);
            }
        });
        Text::new("Subtract and Crop work on the bottom shape of the selection.").shade(Shade::Muted).show(ui);
    });
    Section::fixed("Stipple").show(ui, |ui, _| {
        FieldGroup::new("Dots").labels(LabelScheme::Inspector).show(ui, |ui, _| {
            setting(ui, "Spacing", &mut s.stipple_spacing, "mm", 0.5..=50.0, 0.1);
            setting(ui, "Dot radius", &mut s.stipple_radius, "mm", 0.05..=10.0, 0.05);
        });
        let one_closed = shapes.len() == 1 && shapes.iter().all(closed);
        if one_closed && shapes[0].output == Output::Skip {
            Text::new("Original stays Skip · New dots use Cut · 1").shade(Shade::Muted).show(ui);
        }
        if Button::new("Fill with dots").enabled(one_closed).tooltip("Fill the shape with a grid of small circles").show(ui).clicked() {
            let (sp, rad) = (s.stipple_spacing.unwrap_or(3.0), s.stipple_radius.unwrap_or(0.5));
            let r = ops::stipple(&mut s.doc, sp, rad);
            run(s, "Stipple", r);
        }
    });
    Section::fixed("Rhinestones").show(ui, |ui, _| {
        FieldGroup::new("Holes").labels(LabelScheme::Inspector).show(ui, |ui, _| {
            setting(ui, "Diameter", &mut s.stone_diameter, "mm", crate::rhinestones::DIAMETER, 0.1);
            setting(ui, "Gap", &mut s.stone_gap, "mm", crate::rhinestones::GAP, 0.1);
        });
        let one_shape = shapes.len() == 1 && !matches!(shapes[0].kind, Kind::Picture(_));
        let hint = if one_shape {
            "Cut holes along the outline. The original stays on the page, set to Skip."
        } else {
            "Select one shape or trace a picture first."
        };
        Text::new(hint).shade(Shade::Muted).show(ui);
        if Button::new("Create template")
            .enabled(one_shape && !s.cutting)
            .tooltip("Space up to 2,000 holes along the edges. Gap is the minimum space between holes.")
            .show(ui).clicked()
        {
            s.note = match s.add_rhinestones() {
                Ok(n) => format!("Created {n} rhinestone holes · Original set to Skip"),
                Err(reason) => reason,
            };
        }
    });
    Section::fixed("Offset").show(ui, |ui, _| {
        SliderField::new("Distance (mm)", Bind::bound(&mut s.offset_mm), -10.0..=10.0).step(0.5).show(ui);
        Switch::new(Bind::bound(&mut s.offset_round)).label("Round corners").show(ui);
        if Button::new("Add offset outline").enabled(s.offset_mm != 0.0).show(ui).clicked() {
            let r = ops::offset(&mut s.doc, s.offset_mm, s.offset_round);
            run(s, "Offset", r);
        }
    });
    Section::fixed("Weeding").show(ui, |ui, _| {
        use crate::weed::Lines;
        FieldGroup::new("Weeding box").labels(LabelScheme::Inspector).show(ui, |ui, _| {
            setting(ui, "Margin", &mut s.weed_margin, "mm", crate::weed::MARGIN, 0.5);
        });
        let lines = [
            Entry::new(Lines::None, "Box only"),
            Entry::new(Lines::Rows, "Rows"),
            Entry::new(Lines::Columns, "Columns"),
            Entry::new(Lines::Both, "Both"),
        ];
        Segmented::new("Weeding lines", Bind::bound(&mut s.weed_lines), &lines).show(ui);
        if Button::new("Add weeding box")
            .enabled(!s.cutting && shapes.iter().any(Shape::is_cut))
            .tooltip("Cut around the selection and divide the vinyl in clear gaps of at least 1 mm")
            .show(ui).clicked()
        {
            s.note = match s.add_weeding_box() {
                Ok(0) if s.weed_lines != Lines::None => "Added box only. No clear gaps of at least 1 mm.".into(),
                Ok(0) => "Added weeding box".into(),
                Ok(1) => "Added weeding box with 1 divider".into(),
                Ok(n) => format!("Added weeding box with {n} dividers"),
                Err(e) => e,
            };
        }
    });
}

/// Colours offered before the document has its own.
const PALETTE: [(Rgb, &str); 8] = [
    (crate::doc::INK, "Black"),
    ([0xFF, 0xFF, 0xFF], "White"),
    ([0xD9, 0x3B, 0x3B], "Red"),
    ([0xF2, 0x99, 0x2E], "Orange"),
    ([0xF2, 0xD0, 0x2E], "Yellow"),
    ([0x3B, 0xA5, 0x5C], "Green"),
    ([0x2F, 0x6B, 0xDF], "Blue"),
    ([0x8E, 0x4F, 0xC9], "Purple"),
];

fn srgba(c: Rgb) -> Srgba {
    color::to_srgba(c)
}

fn hex(c: Rgb) -> String {
    format!("#{:02X}{:02X}{:02X}", c[0], c[1], c[2])
}

fn style_page(ui: &mut Ui, s: &mut Studio) {
    let channels = [Entry::new(Channel::Fill, "Fill"), Entry::new(Channel::Line, "Line")];
    Segmented::new("Colour of", Bind::bound(&mut s.channel), &channels).show(ui);
    let ch = s.channel;
    let doc_colors = s.doc.colors(ch);
    // Select by colour: works with or without a selection
    Section::fixed("Select by colour").show(ui, |ui, _| {
        let mut pick = None;
        let mut totals = HashMap::new();
        let selected: std::collections::HashSet<_> = s.doc.selected.iter().copied().collect();
        for shape in s.doc.shapes.iter().filter(|shape| s.doc.in_scope(shape)) {
            let (count, all_selected) = totals.entry(shape.color(ch)).or_insert((0usize, true));
            *count += 1;
            *all_selected &= selected.contains(&shape.id);
        }
        Row::new().wrap(true).show(ui, |ui, _| {
            for color in std::iter::once(None).chain(doc_colors.iter().copied().map(Some)) {
                let Some(&(n, all_selected)) = totals.get(&color) else { continue };
                let label = match color {
                    Some(c) => format!("Select {} {} ({n})", ch_word(ch), hex(c)),
                    None => format!("Select shapes with no {} ({n})", ch_word(ch)),
                };
                let swatch = Swatch::optional(label, color.map(srgba)).selected(all_selected).show(ui);
                if let Some(click) = swatch.activation {
                    pick = Some((color, click.mods.shift));
                }
            }
        });
        if totals.keys().all(Option::is_none) {
            Text::new(format!("No shape has a {} colour yet.", ch_word(ch))).shade(Shade::Muted).show(ui);
        } else {
            Text::new("Click a colour to select its shapes. Shift adds to the selection.").shade(Shade::Muted).show(ui);
        }
        if let Some((v, add)) = pick {
            s.doc.select_by_color(ch, v, add);
            let count = s.doc.selected.len();
            s.note = if count == 1 { "Selected 1 shape".into() } else { format!("Selected {count} shapes") };
        }
    });
    Text::new("Apply colour").role(TypeRole::BodyStrong).show(ui);
    let any = !s.doc.selected.is_empty();
    if any {
        let vals: Vec<Option<Rgb>> = s.doc.selection().map(|x| x.color(ch)).collect();
        let now = if vals.iter().all(|v| *v == vals[0]) { Mixed::Same(vals[0]) } else { Mixed::Mixed };
        let what = match now {
            Mixed::Same(Some(c)) => hex(c),
            Mixed::Same(None) => "None".into(),
            Mixed::Mixed => "Mixed".into(),
        };
        let label = if ch == Channel::Fill { "Fill colour" } else { "Line colour" };
        let well = Row::new().show(ui, |ui, _| {
            let well = color::color_well(ui, label, now, [s.hex_last.0[0], s.hex_last.0[1], s.hex_last.0[2]], true);
            Text::new(what.clone()).role(TypeRole::Mono).show(ui);
            well
        });
        let well = well.inner.unwrap_or_default();
        if let Some(edit) = well.edit {
            let c = edit.color;
            s.hex_last = Rgba([c[0], c[1], c[2], 255]);
            s.edit_step(edit.new_step, |d| d.set_selection_color(ch, Some(c)));
        }
        // a colour made in the picker joins the custom swatches once the picker closes
        if s.color_open && !well.open {
            let c = [s.hex_last.0[0], s.hex_last.0[1], s.hex_last.0[2]];
            if !s.custom_colors.contains(&c) && !PALETTE.iter().any(|p| p.0 == c) {
                s.custom_colors.push(c);
            }
        }
        s.color_open = well.open;
    } else {
        Text::new("Select shapes to colour them. Colour only changes how a shape looks, never what the machine does.")
            .shade(Shade::Muted)
            .show(ui);
    }
    // swatches: none, the document's colours, then the palette and custom colours
    let mut offered: Vec<(Rgb, String)> = doc_colors.iter().map(|c| (*c, format!("In use {}", hex(*c)))).collect();
    for (c, name) in PALETTE {
        if !offered.iter().any(|o| o.0 == c) {
            offered.push((c, name.to_string()));
        }
    }
    for c in &s.custom_colors {
        if !offered.iter().any(|o| o.0 == *c) {
            offered.push((*c, format!("Custom {}", hex(*c))));
        }
    }
    let mut set: Option<Option<Rgb>> = None;
    Section::fixed("Swatches").show(ui, |ui, _| {
        Row::new().wrap(true).show(ui, |ui, _| {
            if Swatch::optional("None", None::<Srgba>).enabled(any).show(ui).clicked {
                set = Some(None);
            }
            for (c, name) in &offered {
                if Swatch::new(name.clone(), srgba(*c)).enabled(any).show(ui).clicked {
                    set = Some(Some(*c));
                }
            }
        });
    });
    if let Some(v) = set {
        s.doc.set_selection_color(ch, v);
        if let Some(c) = v {
            s.hex_last = Rgba([c[0], c[1], c[2], 255]);
        }
    }
}

fn ch_word(c: Channel) -> &'static str {
    match c {
        Channel::Fill => "fill",
        Channel::Line => "line",
    }
}

// ---------------------------------------------------------------- Replicate

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum RepMode {
    Duplicate,
    Mirror,
    Rotate,
    Grid,
}

/// The Replicate tab's settings. Nothing changes the document until Apply.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Replicate {
    mode: RepMode,
    side: Side,
    count: Option<f64>,
    gap: Option<f64>,
    /// copies around, besides the original
    around: usize,
    pivot_below: bool,
    rows: Option<f64>,
    cols: Option<f64>,
    gap_x: Option<f64>,
    gap_y: Option<f64>,
    same_gaps: bool,
    fill: bool,
    /// a preview is showing
    pub(super) armed: bool,
}

impl Default for Replicate {
    fn default() -> Self {
        Replicate {
            mode: RepMode::Duplicate,
            side: Side::Right,
            count: Some(1.0),
            gap: Some(2.0),
            around: 3,
            pivot_below: true,
            rows: Some(2.0),
            cols: Some(2.0),
            gap_x: Some(2.0),
            gap_y: Some(2.0),
            same_gaps: true,
            fill: false,
            armed: false,
        }
    }
}

fn whole(v: Option<f64>, lo: usize) -> usize {
    v.unwrap_or(lo as f64).round().max(lo as f64) as usize
}

/// Runs the settings on `doc`; the number of shapes added.
fn replicate(doc: &mut Doc, r: &Replicate, page: (Pt, Pt)) -> usize {
    let gap = r.gap.unwrap_or(0.0);
    let gx = r.gap_x.unwrap_or(0.0);
    let gy = if r.same_gaps { gx } else { r.gap_y.unwrap_or(0.0) };
    match r.mode {
        RepMode::Duplicate | RepMode::Mirror => doc.replicate_side(r.side, whole(r.count, 1), gap, r.mode == RepMode::Mirror),
        RepMode::Rotate => {
            let Some((lo, hi)) = doc.selection_bounds() else { return 0 };
            let pivot = if r.pivot_below { ((lo.0 + hi.0) / 2.0, hi.1) } else { ((lo.0 + hi.0) / 2.0, (lo.1 + hi.1) / 2.0) };
            doc.replicate_around(r.around + 1, pivot)
        }
        RepMode::Grid if r.fill => doc.fill_area(page, gx),
        RepMode::Grid => doc.replicate_grid(whole(r.rows, 1), whole(r.cols, 1), (gx, gy)),
    }
}

/// Number field without a label column, for settings (no undo grouping).
fn setting(ui: &mut Ui, label: &str, v: &mut Option<f64>, unit: &'static str, range: std::ops::RangeInclusive<f64>, step: f64) {
    Field::new(label.to_string()).show(ui, |ui, _| {
        NumberField::new(label.to_string(), Bind::bound(v))
            .unit(unit)
            .range(range.clone())
            .step(step)
            .max_decimals(2)
            .step_arrows(StepArrows::Trailing)
            .show(ui);
    });
}

pub(super) fn replicate_panel(ui: &mut Ui, s: &mut Studio) {
    s.rep_seen = true;
    if s.doc.selected.is_empty() {
        s.rep.armed = false;
        nothing_selected(ui, "make copies of it");
        return;
    }
    let before = s.rep.clone();
    let r = &mut s.rep;
    let modes = [
        Entry::new(RepMode::Duplicate, "Duplicate"),
        Entry::new(RepMode::Mirror, "Mirror"),
        Entry::new(RepMode::Rotate, "Rotate"),
        Entry::new(RepMode::Grid, "Grid"),
    ];
    Segmented::new("Replicate how", Bind::bound(&mut r.mode), &modes).show(ui);
    match r.mode {
        RepMode::Duplicate | RepMode::Mirror => {
            let sides = [
                Entry::new(Side::Left, "Left"),
                Entry::new(Side::Right, "Right"),
                Entry::new(Side::Above, "Above"),
                Entry::new(Side::Below, "Below"),
            ];
            Field::new("Side").show(ui, |ui, _| {
                Segmented::new("Side", Bind::bound(&mut r.side), &sides).show(ui);
            });
            FieldGroup::new("Copies").labels(LabelScheme::Inspector).show(ui, |ui, _| {
                setting(ui, "Copies", &mut r.count, "", 1.0..=50.0, 1.0);
                setting(ui, "Gap", &mut r.gap, "mm", -100.0..=100.0, 0.5);
            });
            if r.mode == RepMode::Mirror {
                Text::new("Every other copy is mirrored across the edge it touches.").shade(Shade::Muted).show(ui);
            }
        }
        RepMode::Rotate => {
            Text::new("Copies around").shade(Shade::Muted).show(ui);
            Row::new().wrap(true).show(ui, |ui, _| {
                for n in [1usize, 2, 3, 5] {
                    let label = format!("+{n}");
                    let b = Button::new(label).variant(if r.around == n { Variant::PRIMARY } else { Variant::SECONDARY });
                    if b.show(ui).clicked() {
                        r.around = n;
                    }
                }
            });
            let pivots = [Entry::new(true, "Below the selection"), Entry::new(false, "Its centre")];
            Field::new("Turn around").show(ui, |ui, _| {
                Segmented::new("Turn around", Bind::bound(&mut r.pivot_below), &pivots).show(ui);
            });
        }
        RepMode::Grid => {
            Switch::new(Bind::bound(&mut r.fill)).label("Fill the page").show(ui);
            FieldGroup::new("Grid").labels(LabelScheme::Inspector).show(ui, |ui, _| {
                if !r.fill {
                    setting(ui, "Rows", &mut r.rows, "", 1.0..=50.0, 1.0);
                    setting(ui, "Columns", &mut r.cols, "", 1.0..=50.0, 1.0);
                }
                setting(ui, if r.same_gaps { "Gap" } else { "Gap across" }, &mut r.gap_x, "mm", 0.0..=100.0, 0.5);
                if !r.same_gaps && !r.fill {
                    setting(ui, "Gap down", &mut r.gap_y, "mm", 0.0..=100.0, 0.5);
                }
            });
            if !r.fill {
                Switch::new(Bind::bound(&mut r.same_gaps)).label("Same gap both ways").show(ui);
            }
        }
    }
    let mut changed = s.rep != before;
    if changed {
        s.rep.armed = true;
    }
    let (w, h) = s.paper.area();
    let page = ((0.0, 0.0), (w, h));
    // the preview: the same operation on a scratch copy (counted always,
    // drawn once a setting is touched)
    let mut key_rep = s.rep.clone();
    key_rep.armed = false;
    let key = (s.doc.revision, key_rep);
    if s.rep_key.as_ref() != Some(&key) {
        let mut scratch = s.doc.scratch();
        let len = scratch.shapes.len();
        let added = replicate(&mut scratch, &s.rep, page);
        let moved: Vec<&Shape> = scratch.shapes[..len].iter().filter(|x| s.doc.shapes.iter().any(|o| o.id == x.id && o != *x)).collect();
        s.rep_ghosts = scratch.shapes[len..].iter().chain(moved).flat_map(|x| x.world()).collect();
        s.rep_added = added;
        s.rep_key = Some(key);
        changed = true;
    }
    let n = s.rep_added / s.doc.selected.len().max(1);
    let escape = ui.input(|i| i.key_pressed(craft::egui::Key::Escape));
    Row::new().show(ui, |ui, _| {
        let cancel = Button::new("Cancel").variant(Variant::SECONDARY).enabled(s.rep.armed).show(ui).clicked();
        let label = match n {
            0 => "Add copies".to_string(),
            1 => "Add 1 copy".to_string(),
            n => format!("Add {n} copies"),
        };
        if Button::new(label).variant(Variant::PRIMARY).enabled(n > 0).show(ui).clicked() {
            let made = replicate(&mut s.doc, &s.rep, page);
            s.note = format!("Added {made} shapes");
            s.rep.armed = false;
            s.rep_key = None;
            changed = true;
        }
        if cancel || (escape && s.rep.armed) {
            s.rep.armed = false;
            changed = true;
        }
    });
    if s.rep.armed && n == 0 {
        Text::new("No copies fit or the grid is too large. Try fewer copies or adjust the spacing.").shade(Shade::Muted).show(ui);
    } else if !s.rep.armed {
        Text::new("Change a setting to preview the copies on the page. Nothing is added until you confirm.").shade(Shade::Muted).show(ui);
    }
    s.view.ghosts = if s.rep.armed { s.rep_ghosts.clone() } else { vec![] };
    if changed {
        ui.ctx().request_repaint();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_replicate_preview_leaves_the_document_alone_and_apply_is_one_undo_step() {
        let mut d = Doc::default();
        let id = d.next_id();
        d.shapes.push(Shape::drawn(id, Kind::Rect, 10.0, 10.0, 20.0, 20.0));
        d.selected = vec![id];
        let page = ((0.0, 0.0), (300.0, 300.0));
        for mode in [RepMode::Duplicate, RepMode::Mirror, RepMode::Rotate, RepMode::Grid] {
            let r = Replicate { mode, count: Some(3.0), ..Default::default() };
            let mut scratch = d.scratch();
            assert!(replicate(&mut scratch, &r, page) > 0, "{mode:?} adds copies");
            assert_eq!(d.shapes.len(), 1);
            assert!(!d.can_undo());
        }
        let r = Replicate { mode: RepMode::Grid, fill: true, ..Default::default() };
        let n = replicate(&mut d, &r, page);
        assert!(n > 50);
        d.undo();
        assert_eq!(d.shapes.len(), 1);
        assert_eq!((d.shapes[0].x, d.shapes[0].y), (10.0, 10.0), "fill's move of the original undoes with it");
        assert!(!d.can_undo());
    }
}

// ---------------------------------------------------------------- Page Setup

/// Keep the document in mm when switching display units. Reading a rounded
/// inch value back into the document on every frame would move the marks.
fn mark_field(ui: &mut Ui, label: &'static str, mm: &mut f64, min: f64, max: f64, step: f64, inches: bool) {
    let (scale, unit) = if inches { (25.4, "in") } else { (1.0, "mm") };
    let initial = *mm / scale;
    let mut shown = initial;
    Field::new(label).show(ui, |ui, _| {
        SliderField::new(label, Bind::bound(&mut shown), min / scale..=max / scale)
            .layout(SliderFieldLayout::Inline)
            .field_sizing(Sizing::Content)
            .unit(unit)
            .step(if inches { 0.001 } else { step })
            .typed_decimals(3)
            .field_decimals(if inches { FieldDecimals::Fixed(3) } else { FieldDecimals::AtMost(3) })
            .show(ui);
    });
    if shown.is_finite() && shown != initial {
        *mm = (shown * scale).clamp(min, max);
    }
}

pub(super) fn marks_section(ui: &mut Ui, s: &mut Studio) {
    let sheet = s.paper.area();
    let m = &mut s.marks;
    Switch::new(Bind::bound(&mut m.enabled)).label("Print registration marks").show(ui);
    if m.enabled {
        Row::new().wrap(true).show(ui, |ui, _| {
            let units = [Entry::new(false, "mm"), Entry::new(true, "in")];
            Segmented::new("Mark units", Bind::bound(&mut s.marks_in_inches), &units).show(ui);
            if Button::new("Restore defaults").show(ui).clicked() {
                *m = RegMarks { enabled: true, ..RegMarks::default() };
            }
        });
        let inches = s.marks_in_inches;
        FieldGroup::new("Marks").labels(LabelScheme::Inspector).show(ui, |ui, _| {
            mark_field(ui, "Length", &mut m.length_mm, 3.0, 40.0, 0.5, inches);
            mark_field(ui, "Thickness", &mut m.thickness_mm, 0.1, 3.0, 0.1, inches);
            mark_field(ui, "Inset", &mut m.inset_mm, 2.0, 40.0, 0.125, inches);
        });
        if let Err(reason) = m.validate(sheet.0, sheet.1) {
            Text::new(reason).show(ui);
        } else if let Some(guides) = m.guides(sheet) {
            let ((x, y), (r, b)) = guides.border();
            let size = if inches {
                format!("{:.3} × {:.3} in", (r - x) / 25.4, (b - y) / 25.4)
            } else {
                format!("{:.1} × {:.1} mm", r - x, b - y)
            };
            Text::new(format!("Inside border  {size}")).show(ui);
            Text::new("Keep artwork inside the red border and out of the hatched areas.").shade(Shade::Muted).show(ui);
        }
        Text::new("Print at actual size. The cutter reads all four marks before cutting.").shade(Shade::Muted).show(ui);
    }
}

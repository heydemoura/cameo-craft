//! The ordered paths for one design job and how they appear in Cut Preview.

use super::{Conn, CutFilter, Doc, Job, Kind, Studio};
use crate::doc::{Contour, Output, Shape};
use crate::machines::Setup;
use crate::regmarks::RegMarks;
use craft::egui::Ui;
use craft::ui::buttons::ToggleButton;
use craft::ui::contract::{Bind, Props as _, Show as _, ShowContainer as _};
use craft::ui::display::{Elide, Shade, Text};
use craft::ui::sections::Section;

#[derive(Debug)]
pub(super) struct Plan {
    pub(super) once: Vec<Contour>,
    pub(super) passes: usize,
}

impl Plan {
    pub(super) fn new(doc: &Doc, filter: CutFilter, passes: f64, mirror: bool) -> Result<Self, String> {
        Ok(Self {
            once: paths(doc, filter, mirror)?,
            passes: pass_count(passes),
        })
    }

    pub(super) fn ordered_paths(&self) -> Vec<Contour> {
        (0..self.passes).flat_map(|_| self.once.iter().cloned()).collect()
    }
}

pub(crate) fn pass_count(passes: f64) -> usize {
    (passes.round() as usize).clamp(1, 5)
}

pub(crate) fn mirror_axis(paths: &[Contour]) -> Option<f64> {
    let mut xs = paths.iter().flatten().map(|&(x, _)| x);
    let first = xs.next()?;
    let (left, right) = xs.fold((first, first), |(left, right), x| (left.min(x), right.max(x)));
    Some(left.midpoint(right))
}

pub(crate) fn mirror_paths(paths: &mut [Contour], axis: f64) {
    for (x, _) in paths.iter_mut().flatten() {
        *x = axis + (axis - *x);
    }
}

pub(crate) fn paths(doc: &Doc, filter: CutFilter, mirror: bool) -> Result<Vec<Contour>, String> {
    let mut paths = filter.try_paths(doc)?;
    if mirror && let Some(axis) = mirror_axis(&paths) {
        mirror_paths(&mut paths, axis);
    }
    Ok(paths)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Row {
    Pass(usize),
    Excluded,
    Sketch,
    Skip,
    PrintOnly,
}

fn belongs(row: Row, shape: &Shape, filter: CutFilter) -> bool {
    match row {
        Row::Pass(_) => false,
        Row::Excluded => shape.is_cut() && !filter.includes(shape),
        Row::Sketch => !matches!(shape.kind, Kind::Picture(_)) && shape.output == Output::Sketch,
        Row::Skip => !matches!(shape.kind, Kind::Picture(_)) && shape.output == Output::Skip,
        Row::PrintOnly => matches!(shape.kind, Kind::Picture(_)),
    }
}

pub(crate) fn reference_paths(row: Row, doc: &Doc, filter: CutFilter) -> Vec<Contour> {
    doc.shapes.iter().filter(|shape| belongs(row, shape, filter)).flat_map(Shape::world).collect()
}

#[derive(PartialEq)]
pub(super) struct Confirmation {
    pub(super) job: Job,
    batch_ticket: Option<(u64, usize)>,
    target: Option<(bool, String)>,
    conn: Conn,
    setup: Setup,
    revision: u64,
    filter: CutFilter,
    paper: crate::paper::Paper,
    marks: RegMarks,
}

impl Confirmation {
    pub(super) fn capture(s: &Studio, job: Job) -> Self {
        let target = s.machine().target_key().map(|(usb, id)| (usb, id.to_owned()));
        Self {
            job,
            batch_ticket: s.batch.draft.as_ref().and_then(|batch| batch.ticket(job)),
            target,
            conn: s.machine().conn.clone(),
            setup: s.machine().setup,
            revision: s.doc.revision,
            filter: s.cut_filter,
            paper: s.paper,
            marks: s.marks,
        }
    }

    pub(super) fn matches(&self, s: &Studio) -> bool {
        let target = self.target.as_ref().map(|(usb, id)| (*usb, id.as_str()));
        let batch_ticket = s.batch.draft.as_ref().and_then(|batch| batch.ticket(self.job));
        target == s.machine().target_key()
            && self.batch_ticket == batch_ticket
            && (!matches!(self.job, Job::Mat(_)) || self.batch_ticket.is_some())
            && self.conn == s.machine().conn
            && self.setup == s.machine().setup
            && self.revision == s.doc.revision
            && self.filter == s.cut_filter
            && self.paper == s.paper
            && self.marks == s.marks
    }
}

fn toggle(ui: &mut Ui, highlight: &mut Option<Row>, row: Row, label: String, enabled: bool) {
    let before = *highlight == Some(row);
    let mut selected = before;
    ToggleButton::new(label, Bind::bound(&mut selected)).enabled(enabled).show(ui);
    if selected != before {
        *highlight = selected.then_some(row);
    }
}

fn hidden_output(doc: &Doc, filter: CutFilter, print_cut_lines: bool) -> Vec<(String, &'static str)> {
    doc.shapes.iter().filter(|shape| doc.hidden(shape)).filter_map(|shape| {
        let cut = filter.includes(shape);
        let print = shape.has_artwork() || (shape.is_cut() && print_cut_lines);
        let output = match (cut, print) {
            (true, true) => "Print and cut",
            (true, false) => "Cut",
            (false, true) => "Print",
            (false, false) => return None,
        };
        Some((doc.object_name(shape), output))
    }).collect()
}

pub(super) fn panel(ui: &mut Ui, s: &mut Studio) {
    let plan = s.pass_plan().ok().filter(|plan| !plan.once.is_empty());
    let hidden = hidden_output(&s.doc, s.cut_filter, s.print_cut_lines);
    let other: Vec<_> = [
        (Row::Excluded, "Excluded by colour"),
        (Row::Sketch, "Sketch · Tool 2 · Unsupported"),
        (Row::Skip, "Skip"),
        (Row::PrintOnly, "Print only"),
    ].into_iter().filter_map(|(row, name)| {
        let count = s.doc.shapes.iter().filter(|shape| belongs(row, shape, s.cut_filter)).count();
        (count != 0).then_some((row, name, count))
    }).collect();

    let valid = s.highlighted_pass.is_none_or(|row| match row {
        Row::Pass(i) => plan.as_ref().is_some_and(|plan| i < plan.passes),
        _ => other.iter().any(|&(other, _, _)| other == row),
    });
    if !valid {
        s.highlighted_pass = None;
    }
    if plan.is_none() && other.is_empty() && hidden.is_empty() {
        return;
    }
    Section::fixed(crate::experimental::PASSES.title()).show(ui, |ui, _| {
        if let Some(plan) = &plan {
            let paths = plan.once.len();
            let traversals = paths * plan.passes;
            Text::new(format!("{} · {paths} {} · {traversals} {}",
                s.cut_filter.summary(&s.doc), if paths == 1 { "path" } else { "paths" },
                if traversals == 1 { "traversal" } else { "traversals" },
            )).show(ui);
            if s.machine().setup.mirror && !s.marks.enabled {
                Text::new("Mirrored left to right").show(ui);
            }
            for i in 0..plan.passes {
                let label = format!("Pass {} · Cut · Tool 1 · {paths} {}", i + 1, if paths == 1 { "path" } else { "paths" });
                toggle(ui, &mut s.highlighted_pass, Row::Pass(i), label, !s.cutting);
            }
        } else {
            Text::new("No blade passes planned.").show(ui);
        }
        if !other.is_empty() {
            Text::new("Outside this cut").shade(Shade::Muted).show(ui);
            for &(row, name, count) in &other {
                let label = format!("{name} · {count} {}", if count == 1 { "object" } else { "objects" });
                toggle(ui, &mut s.highlighted_pass, row, label, !s.cutting);
            }
        }
        Text::new("Select a row to highlight it. Dashed outlines stay out of the cut.").shade(Shade::Muted).show(ui);
    });
    if !hidden.is_empty() {
        Section::fixed("Hidden on canvas · still in output").show(ui, |ui, _| {
            for (name, output) in &hidden {
                Text::new(format!("{output} · {name}")).elide(Elide::Middle).show(ui);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doc::{Channel, Shape};

    #[test]
    fn identifies_hidden_output_by_name_and_active_filter() {
        let mut doc = Doc::from_shapes(vec![Shape::drawn(1, Kind::Rect, 20., 20., 10., 10.)]);
        doc.shapes[0].line = None;
        doc.set_layer(1, crate::layers::Layer { name: Some("Trim".into()), hidden: true, locked: true });
        assert_eq!(hidden_output(&doc, CutFilter::All, false), [("Trim".into(), "Cut")]);
        assert!(hidden_output(&doc, CutFilter::Choose(Channel::Fill), false).is_empty());
        assert_eq!(hidden_output(&doc, CutFilter::All, true), [("Trim".into(), "Print and cut")]);
        assert_eq!(Plan::new(&doc, CutFilter::All, 1., false).unwrap().once.len(), 1);
    }

    #[test]
    fn each_reference_row_only_highlights_its_own_objects() {
        let mut doc = Doc::default();
        let selected = Some([100, 10, 10]);
        let filter = CutFilter::One(Channel::Fill, selected);
        for i in 0..4 {
            let id = doc.next_id();
            let mut shape = Shape::drawn(id, Kind::Rect, 20. + 30. * i as f64, 20., 10., 10.);
            shape.fill = if i == 0 { selected } else { None };
            shape.output = match i {
                2 => Output::Sketch,
                3 => Output::Skip,
                _ => Output::Cut,
            };
            doc.add(shape);
        }
        let plan = Plan::new(&doc, filter, 2., false).unwrap();
        assert_eq!(plan.once, doc.shapes[0].world());
        assert_eq!(reference_paths(Row::Excluded, &doc, filter), doc.shapes[1].world());
        assert_eq!(reference_paths(Row::Sketch, &doc, filter), doc.shapes[2].world());
        assert_eq!(reference_paths(Row::Skip, &doc, filter), doc.shapes[3].world());
        assert_eq!(plan.ordered_paths(), [doc.shapes[0].world(), doc.shapes[0].world()].concat());
        assert!(reference_paths(Row::Excluded, &doc, CutFilter::All).is_empty());
    }
}

//! Offline checks for the sheet, shared by Page Setup and Cut Preview.

use super::{CutFilter, Doc, Kind, Studio};
use crate::doc::{Contour, Output, Pt};
use crate::print_sheet::{SheetIssue, sheet_issues};
use crate::regmarks::RegMarks;
use craft::egui::Ui;
use craft::theme::variant::Tone;
use craft::ui::buttons::Button;
use craft::ui::contract::{Props as _, Show as _, ShowContainer as _};
use craft::ui::display::{Elide, Shade, Text};
use craft::ui::notices::Notice;
use craft::ui::sections::Section;

#[derive(Clone, Copy, PartialEq)]
struct SheetKey {
    revision: u64,
    size: Pt,
    marks: RegMarks,
    area: Pt,
    overlap: bool,
    mirror: bool,
    filter: CutFilter,
    print_cut_lines: bool,
}

#[derive(Default)]
pub(super) struct Review {
    cache: Option<(SheetKey, Vec<SheetIssue>, Vec<CutIssue>)>,
    locate: Option<u64>,
}

#[derive(Debug, PartialEq)]
enum CutIssue {
    Sketch(u64),
    Padding(u64, String),
    OutsideMat(u64),
    RegistrationZone(u64),
    OpenPath(u64),
    Duplicate(u64),
}

impl CutIssue {
    fn object(&self) -> u64 {
        match self {
            Self::Sketch(id) | Self::Padding(id, _) | Self::OutsideMat(id)
            | Self::RegistrationZone(id) | Self::OpenPath(id) | Self::Duplicate(id) => *id,
        }
    }

    fn message(&self) -> &str {
        match self {
            Self::Sketch(_) => "Sketch output cannot be sent. Choose Cut or Skip.",
            Self::Padding(_, reason) => reason,
            Self::OutsideMat(_) => "Move the cut path inside the mat's cut area.",
            Self::RegistrationZone(_) => "Keep the cut path inside the registration border and clear of the hatched corners.",
            Self::Duplicate(_) => "A cut path repeats before extra passes. Check whether you want both cuts.",
            Self::OpenPath(_) => "The cut path is open. Leave it open if you want to cut a line.",
        }
    }
}

/// Include the same clearance that the dispatcher applies for blade overlap.
pub(super) fn outside_mat(paths: &[Contour], (w, h): Pt, overlap: bool) -> bool {
    let margin = if overlap { 1.0 } else { 0.0 };
    paths.iter().flatten().any(|&(x, y)| {
        !x.is_finite() || !y.is_finite() || x < margin || y < margin || x > w - margin || y > h - margin
    })
}

/// A path can cross a reserved corner even when its endpoints are clear.
pub(super) fn outside_registration(paths: &[Contour], marks: RegMarks, size: Pt) -> bool {
    marks.guides(size).is_some_and(|guides| paths.iter().any(|path| !guides.allows(path)))
}

fn cut_issues(doc: &Doc, key: SheetKey) -> Vec<CutIssue> {
    let mut issues = vec![];
    for shape in &doc.shapes {
        if shape.output == Output::Sketch && !matches!(shape.kind, Kind::Picture(_)) {
            issues.push(CutIssue::Sketch(shape.id));
        }
    }
    let check_registration = key.marks.enabled && key.marks.validate(key.size.0, key.size.1).is_ok();
    let axis = if key.mirror {
        key.filter.try_paths(doc).ok().and_then(|paths| crate::cut_plan::mirror_axis(&paths))
    } else { None };
    let mut seen = crate::duplicate_paths::Seen::default();
    for shape in key.filter.shapes(doc) {
        let mut paths = match shape.cut_paths() {
            Ok(paths) => paths,
            Err(reason) => {
                issues.push(CutIssue::Padding(shape.id, reason));
                continue;
            }
        };
        if let Some(axis) = axis {
            crate::cut_plan::mirror_paths(&mut paths, axis);
        }
        // Visit every path even after a match so later objects see the entire shape.
        let mut duplicate = false;
        for path in &paths {
            duplicate |= !seen.insert(path);
        }
        if duplicate {
            issues.push(CutIssue::Duplicate(shape.id));
        }
        if outside_mat(&paths, key.area, key.overlap) {
            issues.push(CutIssue::OutsideMat(shape.id));
        }
        if check_registration && outside_registration(&paths, key.marks, key.size) {
            issues.push(CutIssue::RegistrationZone(shape.id));
        }
        if paths.iter().any(|path| path.len() > 1 && path.first() != path.last()) {
            issues.push(CutIssue::OpenPath(shape.id));
        }
    }
    issues
}

fn issue_row(ui: &mut Ui, doc: &Doc, id: u64, message: &str, enabled: bool) -> bool {
    let Some(shape) = doc.shapes.iter().find(|shape| shape.id == id) else { return false };
    Text::new(message.to_owned()).show(ui);
    Text::new(doc.object_name(shape)).shade(Shade::Muted).elide(Elide::Middle).show(ui);
    Button::new("Locate object").enabled(enabled).show(ui).clicked()
}

fn sheet_key(s: &Studio) -> SheetKey {
    SheetKey {
        revision: s.doc.revision,
        size: s.paper.area(),
        marks: s.marks,
        area: s.mat_area(),
        overlap: s.machine().setup.overlap,
        mirror: s.machine().setup.mirror && !s.marks.enabled,
        filter: s.cut_filter,
        print_cut_lines: s.print_cut_lines,
    }
}

/// Reuse the panel's raster checks while painting Send controls. The cutter
/// preflight always checks the actual sheet again at dispatch.
pub(super) fn cached_print_count(s: &Studio) -> Option<usize> {
    let (cached, sheet, _) = s.review.cache.as_ref()?;
    (*cached == sheet_key(s)).then_some(sheet.len())
}

pub(super) fn panel(ui: &mut Ui, s: &mut Studio) {
    let key = sheet_key(s);
    if !s.review.cache.as_ref().is_some_and(|(cached, ..)| *cached == key) {
        s.review.cache = Some((key, sheet_issues(&s.doc, &s.marks, key.size, key.print_cut_lines), cut_issues(&s.doc, key)));
    }
    let Some((_, sheet, cut)) = &s.review.cache else { return };
    if sheet.is_empty() && cut.is_empty() {
        return;
    }

    let mut locate = None;
    let enabled = !s.cutting && !s.prompt_pending();
    Section::fixed(crate::experimental::SHEET.title()).show(ui, |ui, _| {
        if !sheet.is_empty() {
            Notice::new(Tone::Warn, format!("Print sheet · {} {}", sheet.len(), if sheet.len() == 1 { "issue" } else { "issues" })).show(ui);
        }
        for (index, issue) in sheet.iter().enumerate() {
            ui.push_id(("print issue", index), |ui| {
                let (id, message) = match issue {
                    SheetIssue::Marks(reason) => {
                        Text::new(reason.clone()).show(ui);
                        return;
                    }
                    SheetIssue::Padding { id, reason } => (*id, reason.as_str()),
                    SheetIssue::RegistrationZone { id, .. } => (*id, "Move the object inside the registration border and clear of the hatched corners."),
                    SheetIssue::BleedRegistration { id, .. } => (*id, "Reduce Print bleed or move the image clear of the reserved registration areas."),
                };
                if issue_row(ui, &s.doc, id, message, enabled) {
                    locate = Some(id);
                }
            });
        }

        let blockers = cut.iter().filter(|issue| !matches!(issue, CutIssue::OpenPath(_) | CutIssue::Duplicate(_))).count();
        if !cut.is_empty() {
            let advice = cut.len() - blockers;
            let summary = match (blockers, advice) {
                (0, _) => format!("Cut · {advice} to review"),
                (_, 0) => format!("Cut · {blockers} to fix"),
                _ => format!("Cut · {blockers} to fix · {advice} to review"),
            };
            Notice::new(if blockers > 0 { Tone::Warn } else { Tone::Info }, summary).show(ui);
        }
        for (index, issue) in cut.iter().enumerate() {
            ui.push_id(("cut issue", index), |ui| {
                if matches!(issue, CutIssue::Duplicate(_)) {
                    Text::new(crate::experimental::DUPLICATES.title()).show(ui);
                }
                if issue_row(ui, &s.doc, issue.object(), issue.message(), enabled) {
                    locate = Some(issue.object());
                }
            });
        }
    });
    s.review.locate = locate;
}

/// Switch workspaces after the dock has committed the current frame's layout.
pub(super) fn locate_object(s: &mut Studio, ctx: &craft::egui::Context) {
    if let Some(id) = s.review.locate.take()
        && let Some(shape) = s.doc.shapes.iter().find(|shape| shape.id == id)
    {
        let bounds = shape.world_bounds();
        let outside_scope = !s.doc.in_scope(shape);
        s.set_preview(false);
        if outside_scope {
            s.doc.scope.clear();
        }
        s.doc.select_unit(id, false);
        s.choose_tool(super::Tool::Select);
        s.view.focus_object(bounds);
        ctx.request_repaint();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::JobMat;

    #[test]
    fn cached_print_count_expires_after_artwork_or_page_changes() {
        let mut s = Studio::new();
        s.marks.enabled = true;
        let id = s.doc.next_id();
        s.doc.add(crate::doc::Shape::drawn(id, Kind::Rect, 20., 20., 6., 6.));
        let key = sheet_key(&s);
        s.review.cache = Some((key, sheet_issues(&s.doc, &s.marks, key.size, false), vec![]));
        assert_eq!(cached_print_count(&s), Some(1));
        s.print_cut_lines = true;
        assert_eq!(cached_print_count(&s), None);
        s.print_cut_lines = false;
        s.marks.enabled = false;
        assert_eq!(cached_print_count(&s), None);
        s.marks.enabled = true;
        s.doc.nudge((40., 0.));
        assert_eq!(cached_print_count(&s), None);
    }

    #[test]
    fn duplicate_advice_follows_colour_without_changing_job_order_or_repeats() {
        use crate::doc::{Channel, Shape};
        let mut s = Studio::new();
        let mut a = Shape::drawn(1, Kind::Rect, 60., 60., 20., 20.);
        a.fill = Some([120, 0, 0]);
        let mut b = a.clone();
        b.id = 2;
        b.fill = Some([0, 120, 0]);
        b.base[0].reverse();
        s.doc = Doc::from_shapes(vec![a, b]);
        let before = s.doc.shapes.clone();
        let mut key = sheet_key(&s);
        assert_eq!(cut_issues(&s.doc, key), [CutIssue::Duplicate(2)]);
        assert_eq!(s.pass_plan().unwrap().once.len(), 2);
        for shape in &s.doc.shapes {
            key.filter = CutFilter::One(Channel::Fill, shape.fill);
            assert!(cut_issues(&s.doc, key).is_empty());
            let plan = crate::cut_plan::Plan::new(&s.doc, key.filter, 2., false).unwrap();
            assert_eq!(plan.ordered_paths().len(), 2);
        }
        assert_eq!(s.doc.shapes, before);
        s.doc.shapes[1].x += 1.;
        assert!(cut_issues(&s.doc, sheet_key(&s)).is_empty());
    }

    #[test]
    fn overview_counts_each_kind_of_cut_issue_once_per_object() {
        let mut doc = Doc::default();
        let line = doc.next_id();
        doc.add(crate::doc::Shape::drawn(line, Kind::Line, 0., 0., 20., 20.));
        let sketch = doc.next_id();
        let mut pen = crate::doc::Shape::drawn(sketch, Kind::Rect, 50., 50., 20., 20.);
        pen.output = Output::Sketch;
        doc.add(pen);
        let mut key = SheetKey {
            revision: doc.revision,
            size: (210., 297.),
            marks: RegMarks { enabled: true, ..RegMarks::default() },
            area: JobMat::M12x12.area_mm(),
            overlap: true,
            mirror: false,
            filter: CutFilter::All,
            print_cut_lines: false,
        };
        assert_eq!(cut_issues(&doc, key), [
            CutIssue::Sketch(sketch), CutIssue::OutsideMat(line), CutIssue::RegistrationZone(line), CutIssue::OpenPath(line),
        ]);
        key.filter = CutFilter::Choose(crate::doc::Channel::Fill);
        assert_eq!(cut_issues(&doc, key), [CutIssue::Sketch(sketch)]);
        key.filter = CutFilter::All;
        doc.shapes[0].x = 50.;
        doc.shapes[0].y = 50.;
        assert_eq!(cut_issues(&doc, key), [CutIssue::Sketch(sketch), CutIssue::OpenPath(line)]);
    }
}

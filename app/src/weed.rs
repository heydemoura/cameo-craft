//! A cut-only vinyl weeding frame with straight cuts through clear lanes.

use crate::Studio;
use crate::doc::{Kind, Pt, Shape, bounds};
use std::collections::HashSet;

// Apply the same minimum space on both sides of a divider and around the
// frame, including unselected neighbours. Allow for cutter coordinate rounding.
const CLEARANCE: f64 = 0.5;
pub(super) const MARGIN: std::ops::RangeInclusive<f64> = CLEARANCE..=50.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Lines {
    None,
    Rows,
    Columns,
    Both,
}

// Sweep the union of the projected object bounds. Never split one object
// (such as a letter with a hole), even if it has multiple contours.
fn gaps(mut spans: Vec<(f64, f64)>) -> Vec<f64> {
    spans.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
    let mut end = spans[0].1;
    let mut cuts = vec![];
    for &(lo, hi) in &spans[1..] {
        if lo - end >= 2. * CLEARANCE {
            cuts.push((end + lo) / 2.0);
        }
        end = end.max(hi);
    }
    cuts
}

fn extent(s: &Shape) -> Result<(Pt, Pt), String> {
    let ((mut x, mut y), (mut r, mut b)) = s.world_bounds();
    if s.padded() {
        let ((l, t), (u, v)) = bounds(&s.cut_paths()?).ok_or("Missing padded cut outline.")?;
        (x, y, r, b) = (x.min(l), y.min(t), r.max(u), b.max(v));
    }
    Ok(((x, y), (r, b)))
}

impl Studio {
    /// Validate before advancing the ID counter or touching the undo stack.
    pub(super) fn add_weeding_box(&mut self) -> Result<usize, String> {
        let margin = self.weed_margin.filter(|m| MARGIN.contains(m)).ok_or("Use a weeding margin of 0.5–50 mm.")?;
        let selected: HashSet<_> = self.doc.selected.iter().copied().collect();
        let chosen = |s: &&Shape| selected.contains(&s.id);
        if !self.doc.shapes.iter().filter(chosen).any(Shape::is_cut) {
            return Err("Select at least one object set to Cut.".into());
        }
        let mut xs = vec![];
        let mut ys = vec![];
        for s in self.doc.shapes.iter().filter(chosen) {
            let ((x, y), (r, b)) = extent(s)?;
            xs.push((x, r));
            ys.push((y, b));
        }
        let span = |ranges: &[(f64, f64)]| {
            let lo = ranges.iter().map(|r| r.0).fold(f64::INFINITY, f64::min);
            let hi = ranges.iter().map(|r| r.1).fold(f64::NEG_INFINITY, f64::max);
            (lo - margin, hi + margin)
        };
        let (x, r) = span(&xs);
        let (y, b) = span(&ys);
        let sheet = self.paper.area();
        if !(x >= 0. && r <= sheet.0 && y >= 0. && b <= sheet.1) {
            return Err("Weeding box leaves the page. Move the selection or reduce the margin.".into());
        }
        for s in self.doc.shapes.iter().filter(|s| !chosen(s)) {
            let ((left, top), (right, bottom)) = extent(s)?;
            if left < r + CLEARANCE && right > x - CLEARANCE && top < b + CLEARANCE && bottom > y - CLEARANCE {
                return Err(format!("Leave at least 0.5 mm around {} or include it in the box.", s.name()));
            }
        }
        let mut paths = vec![vec![(x, y), (r, y), (r, b), (x, b), (x, y)]];
        if matches!(self.weed_lines, Lines::Rows | Lines::Both) {
            paths.extend(gaps(ys).into_iter().map(|v| vec![(x, v), (r, v)]));
        }
        if matches!(self.weed_lines, Lines::Columns | Lines::Both) {
            paths.extend(gaps(xs).into_iter().map(|u| vec![(u, y), (u, b)]));
        }
        if let Some(problem) = self.path_problem(&paths) {
            return Err(problem);
        }
        self.marks.registration(sheet, self.machine().setup.mat)?;
        if let Some(guides) = self.page_guides()
            && paths.iter().any(|p| !guides.allows(p))
        {
            return Err("Move the weeding box inside the registration border and clear of hatched corners.".into());
        }

        let count = paths.len() - 1;
        let id = self.doc.next_id();
        let mut frame = Shape::new(id, Kind::Path("Weeding box".into()), paths).expect("frame is a closed rectangle");
        frame.line = None;
        // Keep the interior selectable. Closed paths intercept clicks inside.
        self.doc.checkpoint();
        let at = self.doc.shapes.iter().position(|shape| self.doc.in_scope(shape)).unwrap_or(0);
        self.doc.insert_in_scope(at, frame);
        self.doc.selected = vec![id];
        Ok(count)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doc::{Doc, Output};
    use crate::{Job, paper::Paper, print_sheet, project, trace};

    fn sheet() -> Studio {
        let mut s = Studio::new();
        s.doc = Doc::from_shapes(vec![
            Shape::drawn(1, Kind::Rect, 25., 30., 10., 20.),
            Shape::drawn(2, Kind::Star(5), 55., 70., 10., 20.),
        ]);
        s.doc.select_all();
        s
    }

    #[test]
    fn one_cut_only_path_round_trips_and_undo_restores_the_selection() {
        let mut s = sheet();
        s.weed_lines = Lines::Both;
        let before = s.doc.shapes.clone();
        let pdf = |s: &Studio| print_sheet::sheet_pdf(&s.doc, &s.marks, 210., 297., false);
        let ink = pdf(&s);
        assert_eq!(s.add_weeding_box().unwrap(), 2);
        let frame = s.doc.selection().next().unwrap();
        assert!(!frame.has_artwork());
        assert_eq!(s.doc.pick((30., 40.), 0.), Some(1));
        assert_eq!(s.doc.undo_depth(), 1);
        assert_eq!(s.job_contours(Job::Design).len(), 5);
        assert_eq!(pdf(&s), ink);
        let file = tempfile::NamedTempFile::new().unwrap();
        project::write(file.path(), &s.doc, s.paper, s.marks, false).unwrap();
        assert_eq!(project::read(file.path()).unwrap().0.shapes, s.doc.shapes);
        s.doc.undo();
        assert_eq!(s.doc.shapes, before);
        assert_eq!(s.doc.selected, [1, 2]);
        s.doc.redo();
        assert_eq!(s.doc.selected, [3]);
    }

    #[test]
    fn dividers_follow_requested_axes_and_respect_nested_and_tiny_gaps() {
        assert_eq!(gaps(vec![(20., 30.), (0., 10.), (4., 6.), (10.9, 14.)]), [17.]);
        assert_eq!(gaps(vec![(0., 1.), (2., 4.)]), [1.5]);
        for lines in [Lines::None, Lines::Rows, Lines::Columns, Lines::Both] {
            let mut s = sheet();
            s.weed_margin = Some(3.);
            s.weed_lines = lines;
            s.add_weeding_box().unwrap();
            let frame = s.doc.selection().next().unwrap().world();
            assert_eq!(frame[0], [(22., 27.), (68., 27.), (68., 93.), (22., 93.), (22., 27.)]);
            assert_eq!(frame.contains(&vec![(22., 60.), (68., 60.)]), matches!(lines, Lines::Rows | Lines::Both));
            assert_eq!(frame.contains(&vec![(45., 27.), (45., 93.)]), matches!(lines, Lines::Columns | Lines::Both));
        }
    }

    #[test]
    fn rotation_and_padding_keep_clearance_even_on_other_objects() {
        let mut s = sheet();
        let raster = craft::trace::Raster::from_fn(20, 20, |_, _| [0, 0, 0, 255]);
        let mut spec = trace::TraceSpec::new("trace".into(), &raster, trace::TraceMode::Lines);
        spec.padding.mm = 2.;
        s.doc.shapes[0].kind = Kind::Trace(spec);
        s.doc.shapes[0].rot = 90.;
        s.doc.selected = vec![1];
        s.add_weeding_box().unwrap();
        let ((x, y), (r, b)) = s.doc.selection_bounds().unwrap();
        assert!((x - 13.).abs() < 0.01 && (r - 47.).abs() < 0.01);
        assert!((y - 28.).abs() < 0.01 && (b - 52.).abs() < 0.01);
        s.doc.undo();
        s.doc.selected = vec![2];
        s.doc.shapes[1].x = 46.;
        s.doc.shapes[1].y = 30.;
        assert!(s.add_weeding_box().unwrap_err().contains("around"));
        assert!(s.doc.can_redo());
    }

    #[test]
    fn invalid_placements_do_not_change_the_project() {
        let mut s = sheet();
        s.marks.enabled = true;
        assert!(s.add_weeding_box().unwrap_err().contains("hatched"));
        s.marks.inset_mm = 100.;
        assert!(s.add_weeding_box().is_err());
        s.marks.enabled = false;
        s.doc.shapes[0].x = 4.;
        assert!(s.add_weeding_box().unwrap_err().contains("page"));
        s.doc.shapes[0].x = 5.;
        assert!(s.add_weeding_box().unwrap_err().contains("cut area"));
        s.paper = Paper::restore("Custom", (350., 400.), false).unwrap();
        s.doc.shapes[0].x = 300.;
        assert!(s.add_weeding_box().unwrap_err().contains("cut area"));
        s.doc.shapes[0].x = 25.;
        for margin in [None, Some(f64::NAN), Some(0.), Some(-1.)] {
            s.weed_margin = margin;
            assert!(s.add_weeding_box().is_err());
        }
        s.weed_margin = Some(5.);
        s.doc.shapes[0].output = Output::Skip;
        s.doc.selected = vec![1];
        assert!(s.add_weeding_box().is_err());
        s.doc.selected = vec![2];
        s.doc.shapes[0].x = 55.;
        s.doc.shapes[0].y = 60.;
        assert!(s.add_weeding_box().unwrap_err().contains("around"));
        // A hairline gap can round to the same blade coordinates.
        s.doc.shapes[0].x = 39.99;
        assert!(s.add_weeding_box().unwrap_err().contains("around"));
        assert!(!s.doc.can_undo());
        assert_eq!(s.doc.next_id(), 3);
    }
}

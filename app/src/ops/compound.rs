//! Compound paths retain the exact contours. Exclude cuts new outlines where
//! two regions meet. Both use the same even-odd fill as the canvas and PDF.
use super::{from_path, to_path};
use crate::doc::{Contour, Doc, Kind, Shape};
use craft::geom::FillRule;
use craft::pathops::{self, BoolOp};
use std::collections::HashMap;

#[derive(Clone, Copy, PartialEq)]
pub enum PathAction {
    Compound,
    Exclude,
}

pub fn closed_vector(s: &Shape) -> bool {
    !matches!(s.kind, Kind::Picture(_) | Kind::Trace(_))
        && !s.base.is_empty()
        && s.w > 0.0
        && s.h > 0.0
        && s.base.iter().all(|c| c.len() >= 4 && c.first() == c.last())
}

/// Keep duplicate rings off the blade, including a reversed copy or a copy
/// starting at a different corner.
fn same_ring(a: &Contour, b: &Contour) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let n = a.len() - 1;
    (0..n).any(|i| b[i] == a[0] && ((1..n).all(|k| a[k] == b[(i + k) % n]) || (1..n).all(|k| a[k] == b[(i + n - k) % n])))
}

/// Bucket by length and extent before comparing exact outlines. A sheet
/// with thousands of repeated motifs rarely has two in the same place.
fn duplicates(rings: &[Contour]) -> bool {
    let mut buckets = HashMap::new();
    for ring in rings {
        let ((x, y), (r, b)) = crate::doc::bounds(std::slice::from_ref(ring)).unwrap();
        let key = (ring.len(), [x, y, r, b].map(|v| (v + 0.0).to_bits()));
        let candidates = buckets.entry(key).or_insert_with(Vec::<&Contour>::new);
        if candidates.iter().any(|other| same_ring(ring, other)) {
            return true;
        }
        candidates.push(ring);
    }
    false
}

pub fn make_path(doc: &mut Doc, action: PathAction) -> Result<(), String> {
    let shapes: Vec<_> = doc.selection().collect();
    if shapes.len() < 2 || (action == PathAction::Exclude && shapes.len() != 2) {
        return Err(match action {
            PathAction::Compound => "Select at least two closed vector shapes.",
            PathAction::Exclude => "Select exactly two closed vector shapes.",
        }
        .into());
    }
    if !shapes.iter().all(|s| closed_vector(s)) {
        return Err("Use closed vectors without pictures, traces or open lines.".into());
    }
    let top = shapes.last().unwrap();
    if shapes.iter().any(|s| s.output != top.output) {
        return Err("Choose one output for all shapes before joining them.".into());
    }
    let (name, paths) = match action {
        PathAction::Compound => {
            let rings: Vec<_> = shapes.iter().flat_map(|s| s.world()).collect();
            if duplicates(&rings) {
                return Err("Remove the duplicate outline before making a compound path.".into());
            }
            ("Compound path", rings)
        }
        PathAction::Exclude => {
            let region = pathops::try_boolean_checked(
                &to_path(&shapes[0].world()),
                FillRule::EvenOdd,
                &to_path(&top.world()),
                FillRule::EvenOdd,
                BoolOp::Xor,
                pathops::DEFAULT_PRECISION,
            )
            .map_err(|_| "Couldn't resolve these outlines. Try simpler shapes.")?;
            ("Exclude", from_path(&region))
        }
    };
    let mut result = Shape::new(0, Kind::Path(name.into()), paths)
        .filter(closed_vector)
        .ok_or("No closed area remains after removing the overlap.")?;
    result.fill = top.fill;
    result.line = top.line;
    result.output = top.output;
    let top_id = top.id;
    doc.checkpoint();
    result.id = doc.next_id();
    let id = result.id;
    // Replace the topmost input, leaving unrelated artwork in place.
    let at = doc.shapes.iter().position(|s| s.id == top_id).unwrap();
    doc.insert_in_scope(at, result);
    doc.laser.detach(&doc.selected);
    doc.shapes.retain(|s| !doc.selected.contains(&s.id));
    doc.selected = vec![id];
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{doc::Output, paper::Paper, print_sheet, project, regmarks::RegMarks};

    fn pair(x: f64, y: f64, width: f64) -> Doc {
        let mut d = Doc::from_shapes(vec![
            Shape::drawn(1, Kind::Rect, 0., 0., 20., 20.),
            Shape::drawn(2, Kind::Rect, x, y, width, width),
        ]);
        d.selected = vec![2, 1];
        d
    }
    fn area(s: &Shape) -> f64 {
        pathops::area(&to_path(&s.world()), FillRule::EvenOdd)
    }
    #[test]
    fn compound_preserves_transform_stack_and_style_and_undo() {
        let mut d = pair(6., 6., 8.);
        let s = &mut d.shapes[1];
        s.flip_x = true;
        s.rot = 30.;
        s.fill = Some([8, 82, 123]);
        s.line = None;
        for s in &mut d.shapes {
            s.output = Output::Skip;
        }
        let other = Shape::drawn(d.next_id(), Kind::Ellipse, 50., 0., 10., 10.);
        d.shapes.insert(1, other.clone());
        let original = d.shapes.clone();
        make_path(&mut d, PathAction::Compound).unwrap();
        assert_eq!(d.shapes[0], other);
        let s = &d.shapes[1];
        assert_eq!(d.selected, vec![s.id]);
        assert_eq!((s.fill, s.line, s.output), (Some([8, 82, 123]), None, Output::Skip));
        assert_eq!(s.base[1], original[2].world()[0]);
        assert!((area(s) - 336.).abs() < 0.001);
        assert_eq!(d.undo_depth(), 1);
        d.undo();
        assert_eq!(d.shapes, original);
        assert_eq!(d.selected, vec![2, 1]);
        d.redo();
        super::super::detach_lines(&mut d).unwrap();
        assert_eq!(d.shapes.len(), 3);
        assert!(
            d.selection()
                .all(|s| s.fill == Some([8, 82, 123]) && s.line.is_none() && s.output == Output::Skip)
        );
    }

    #[test]
    fn nested_outlines_survive_save_print_and_weld() {
        let mut d = pair(5., 5., 10.);
        d.shapes[1].fill = Some([1, 2, 3]);
        make_path(&mut d, PathAction::Compound).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("ring.cameo");
        project::write(&file, &d, Paper::default(), RegMarks::default(), false).unwrap();
        let (mut loaded, _, marks, _) = project::read(&file).unwrap();
        assert_eq!(d.shapes, loaded.shapes);
        let pdf = print_sheet::sheet_pdf(&loaded, &marks, 210., 297., false);
        assert!(String::from_utf8_lossy(&pdf).contains("f*\n"));
        let id = loaded.next_id();
        loaded.shapes.push(Shape::drawn(id, Kind::Rect, 19., 0., 2., 2.));
        loaded.selected = vec![loaded.shapes[0].id, id];
        super::super::combine(&mut loaded, super::super::Combine::Weld).unwrap();
        assert_eq!(area(&loaded.shapes[0]), 302.);
    }

    #[test]
    fn a_hole_stays_open_for_hit_testing_and_offset() {
        let mut d = pair(5., 5., 10.);
        let back = d.next_id();
        d.shapes.insert(0, Shape::drawn(back, Kind::Rect, 0., 0., 20., 20.));
        make_path(&mut d, PathAction::Compound).unwrap();
        assert_eq!(d.pick((10., 10.), 0.1), Some(back));
        assert_eq!(d.pick((5., 10.), 0.1), Some(d.selected[0]));
        assert_eq!(d.pick((3., 3.), 0.1), Some(d.selected[0]));
        super::super::offset(&mut d, 1., false).unwrap();
        let offset = d.selection().next().unwrap();
        assert_eq!(offset.base.len(), 2);
        assert!(!offset.hit((10., 10.), 0.1));
        assert!((area(offset) - (22. * 22. - 8. * 8.)).abs() < 0.01);
    }

    #[test]
    fn exclude_removes_shared_edges_and_respects_existing_holes() {
        let mut d = pair(10., 0., 20.);
        make_path(&mut d, PathAction::Exclude).unwrap();
        assert_eq!(d.shapes.len(), 1);
        assert_eq!(d.shapes[0].base.len(), 2);
        assert_eq!(area(&d.shapes[0]), 400.);
        assert!(
            d.shapes[0]
                .base
                .iter()
                .all(|ring| ring.iter().all(|&(x, _)| x <= 10.) || ring.iter().all(|&(x, _)| x >= 20.))
        );
        let mut d = pair(5., 5., 10.);
        make_path(&mut d, PathAction::Compound).unwrap();
        let id = d.next_id();
        d.shapes.push(Shape::drawn(id, Kind::Rect, 6., 6., 5., 5.));
        d.selected.push(id);
        make_path(&mut d, PathAction::Exclude).unwrap();
        assert_eq!(area(&d.shapes[0]), 325.);
    }

    #[test]
    fn invalid_or_empty_operations_leave_the_document_alone() {
        for action in [PathAction::Compound, PathAction::Exclude] {
            let mut d = pair(0., 0., 20.);
            d.shapes[1].base[0].reverse();
            assert!(make_path(&mut d, action).is_err());
            d.shapes[1].x = 2.;
            d.shapes[1].output = Output::Sketch;
            assert!(make_path(&mut d, action).is_err());
            d.shapes[1].output = Output::Cut;
            d.shapes[1].base.push(vec![(1., 1.), (2., 2.)]);
            assert!(make_path(&mut d, action).is_err());
            assert_eq!(d.undo_depth(), 0);
            assert_eq!(d.revision, 0);
            assert_eq!(d.selected, vec![2, 1]);
            assert_eq!(d.shapes.len(), 2);
            assert_eq!(d.next_id(), 3);
        }
    }
}

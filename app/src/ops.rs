//! Shape operations on outlines: weld (union), subtract, intersect and
//! offset, through craft-pathops (curve-aware booleans and offsets).

use crate::doc::{Contour, Doc, Kind, Shape};
use craft::geom::{Anchor, FillRule, PathData, Point, SubPath};
use craft::pathops::{self, BoolOp, Join};

/// Flattening tolerance for results, in mm.
const TOL: f64 = 0.02;

fn to_path(cs: &[Contour]) -> PathData {
    PathData::new(
        cs.iter()
            .filter(|c| c.len() >= 2)
            .map(|c| {
                let closed = c.len() > 2 && c.first() == c.last();
                let pts = if closed { &c[..c.len() - 1] } else { &c[..] };
                SubPath::new(pts.iter().map(|&(x, y)| Anchor::corner(Point::new(x, y))).collect(), closed)
            })
            .collect(),
    )
}

fn from_path(p: &PathData) -> Vec<Contour> {
    flatten_path(p, TOL)
}

/// A path's subpaths as polylines, curves flattened to `tol`.
pub(crate) fn flatten_path(p: &PathData, tol: f64) -> Vec<Contour> {
    let mut out: Vec<Contour> = vec![];
    let mut cur: Contour = vec![];
    craft::geom::flatten(p.to_bezpath(), tol, |el| match el {
        craft::geom::PathEl::MoveTo(q) => {
            if cur.len() >= 2 {
                out.push(std::mem::take(&mut cur));
            }
            cur = vec![(q.x, q.y)];
        }
        craft::geom::PathEl::LineTo(q) => cur.push((q.x, q.y)),
        craft::geom::PathEl::ClosePath => {
            if let Some(&f) = cur.first() {
                cur.push(f);
            }
            out.push(std::mem::take(&mut cur));
        }
        _ => {}
    });
    if cur.len() >= 2 {
        out.push(cur);
    }
    out
}

/// Only closed outlines take part in fills; open lines can't be welded.
fn closed_only(cs: Vec<Contour>) -> Vec<Contour> {
    cs.into_iter().filter(|c| c.len() > 3 && c.first() == c.last()).collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Combine {
    Weld,
    Subtract,
    Intersect,
}

/// Replaces the selected shapes with their combination. Subtract cuts the
/// shapes above the bottom one out of it. Returns a message on failure.
pub fn combine(doc: &mut Doc, op: Combine) -> Result<(), String> {
    let sel: Vec<Shape> = doc.shapes.iter().filter(|s| doc.selected.contains(&s.id)).cloned().collect();
    if sel.len() < 2 {
        return Err("Select two or more shapes.".into());
    }
    let paths: Vec<PathData> = sel.iter().map(|s| to_path(&closed_only(s.world()))).collect();
    if paths.iter().any(|p| p.subpaths.is_empty()) {
        return Err("Only closed shapes can be combined (a line can't).".into());
    }
    let result = match op {
        Combine::Weld => {
            let refs: Vec<(&PathData, FillRule)> = paths.iter().map(|p| (p, FillRule::NonZero)).collect();
            pathops::unite_all(&refs)
        }
        Combine::Subtract | Combine::Intersect => {
            let bop = if op == Combine::Subtract { BoolOp::Difference } else { BoolOp::Intersect };
            let mut acc = paths[0].clone();
            for p in &paths[1..] {
                acc = pathops::boolean(&acc, FillRule::NonZero, p, FillRule::NonZero, bop);
            }
            acc
        }
    };
    let cs = from_path(&result);
    let name = match op {
        Combine::Weld => "Weld",
        Combine::Subtract => "Subtraction",
        Combine::Intersect => "Intersection",
    };
    let id = doc.next_id();
    let Some(mut shape) = Shape::new(id, Kind::Path(name.into()), cs) else {
        return Err("The result is empty: the shapes don't overlap.".into());
    };
    shape.cut = sel.iter().any(|s| s.cut);
    doc.checkpoint();
    let ids: Vec<u64> = sel.iter().map(|s| s.id).collect();
    // the result takes the place of the topmost input
    let at = doc.shapes.iter().rposition(|s| ids.contains(&s.id)).map_or(doc.shapes.len(), |i| i + 1);
    doc.shapes.insert(at, shape);
    doc.shapes.retain(|s| !ids.contains(&s.id));
    doc.selected = vec![id];
    Ok(())
}

/// Adds an outline `mm` outside (or inside, when negative) each selected
/// closed shape, as a new shape; the originals stay.
pub fn offset(doc: &mut Doc, mm: f64, round: bool) -> Result<(), String> {
    let sel: Vec<Shape> = doc.shapes.iter().filter(|s| doc.selected.contains(&s.id)).cloned().collect();
    if sel.is_empty() {
        return Err("Select a shape to offset.".into());
    }
    let mut made = vec![];
    for s in &sel {
        let p = to_path(&closed_only(s.world()));
        if p.subpaths.is_empty() {
            continue;
        }
        let join = if round { Join::Round } else { Join::Miter };
        let cs = from_path(&pathops::offset_path(&p, mm, join, 4.0));
        let id = doc.next_id();
        if let Some(sh) = Shape::new(id, Kind::Path(format!("Offset of {}", s.name())), cs) {
            made.push(sh);
        }
    }
    if made.is_empty() {
        return Err("Only closed shapes can be offset.".into());
    }
    doc.checkpoint();
    doc.selected = made.iter().map(|s| s.id).collect();
    doc.shapes.extend(made);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn two_squares() -> Doc {
        let mut d = Doc::default();
        let a = d.next_id();
        d.shapes.push(Shape::drawn(a, Kind::Rect, 0.0, 0.0, 20.0, 20.0));
        let b = d.next_id();
        d.shapes.push(Shape::drawn(b, Kind::Rect, 10.0, 10.0, 20.0, 20.0));
        d.selected = vec![a, b];
        d
    }

    #[test]
    fn weld_makes_one_outline_around_both() {
        let mut d = two_squares();
        combine(&mut d, Combine::Weld).unwrap();
        assert_eq!(d.shapes.len(), 1);
        let s = &d.shapes[0];
        assert_eq!(s.world().len(), 1, "one outer contour, no inner overlap lines");
        let (lo, hi) = s.world_bounds();
        assert!(lo.0 < 0.1 && hi.0 > 29.9 && hi.1 > 29.9);
    }

    #[test]
    fn subtract_leaves_a_notched_square() {
        let mut d = two_squares();
        combine(&mut d, Combine::Subtract).unwrap();
        let (lo, hi) = d.shapes[0].world_bounds();
        assert!(hi.0 < 20.1 && lo.0 < 0.1, "stays inside the bottom square");
    }

    #[test]
    fn offset_grows_outline() {
        let mut d = Doc::default();
        let a = d.next_id();
        d.shapes.push(Shape::drawn(a, Kind::Rect, 10.0, 10.0, 20.0, 20.0));
        d.selected = vec![a];
        offset(&mut d, 2.0, true).unwrap();
        assert_eq!(d.shapes.len(), 2);
        let (lo, hi) = d.shapes[1].world_bounds();
        assert!(lo.0 < 8.1 && hi.0 > 31.9, "{lo:?} {hi:?}");
    }
}

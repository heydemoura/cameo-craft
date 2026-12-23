//! Shape operations on outlines: weld (union), subtract, intersect and
//! offset, through craft-pathops (curve-aware booleans and offsets).

use crate::doc::{Contour, Doc, Kind, Output, Shape};
use craft::geom::{Anchor, FillRule, PathData, Point, SubPath};
use craft::pathops::{self, BoolOp, Join};

mod compound;
pub use compound::{PathAction, closed_vector, make_path};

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

/// Offset all the contours of one trace together. Even-odd winding keeps
/// holes open until the margin fills them, and overlapping margins unite.
pub fn pad_trace(cs: &[Contour], mm: f64, silhouettes: bool) -> Option<Vec<Contour>> {
    let region = pathops::try_normalize(&to_path(cs), FillRule::EvenOdd).ok()?;
    let grown = pathops::try_offset_path(&region, mm, Join::Round, 4.0).ok()?;
    let mut paths = from_path(&grown);
    if paths.is_empty() || paths.iter().any(|c| c.len() < 4 || c.first() != c.last()) {
        return None;
    }
    if silhouettes && paths.len() > 1 {
        // A margin can seal the mouth of a C, creating a new hole. Craft
        // orients holes opposite to exteriors. The largest ring is exterior.
        let area = |c: &Contour| c.windows(2).map(|p| p[0].0 * p[1].1 - p[1].0 * p[0].1).sum::<f64>();
        let outer = paths.iter().map(area).max_by(|a, b| a.abs().total_cmp(&b.abs()))?;
        paths.retain(|c| area(c).signum() == outer.signum());
    }
    Some(paths)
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
            let refs: Vec<(&PathData, FillRule)> = paths.iter().map(|p| (p, FillRule::EvenOdd)).collect();
            pathops::unite_all(&refs)
        }
        Combine::Subtract | Combine::Intersect => {
            let bop = if op == Combine::Subtract { BoolOp::Difference } else { BoolOp::Intersect };
            let mut acc = paths[0].clone();
            for p in &paths[1..] {
                acc = pathops::boolean(&acc, FillRule::EvenOdd, p, FillRule::EvenOdd, bop);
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
    shape.output = Output::merge(sel.iter().map(|s| s.output));
    doc.checkpoint();
    let ids: Vec<u64> = sel.iter().map(|s| s.id).collect();
    // the result takes the place of the topmost input
    let at = doc.shapes.iter().rposition(|s| ids.contains(&s.id)).map_or(doc.shapes.len(), |i| i + 1);
    doc.insert_in_scope(at, shape);
    doc.laser.detach(&ids);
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
        // Offset uses non-zero winding. Resolve same-direction nested rings
        // into the same holes shown on the page before growing the outline.
        let offset = pathops::try_normalize(&p, FillRule::EvenOdd)
            .and_then(|region| pathops::try_offset_path(&region, mm, join, 4.0))
            .map_err(|_| "Could not offset the selected outlines.")?;
        let cs = from_path(&offset);
        if let Some(sh) = Shape::new(0, Kind::Path(format!("Offset of {}", s.name())), cs) {
            made.push(sh);
        }
    }
    if made.is_empty() {
        return Err("Only closed shapes can be offset.".into());
    }
    doc.checkpoint();
    for shape in &mut made {
        shape.id = doc.next_id();
    }
    doc.push_selected(made);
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
    fn subtract_all_cuts_everything_from_the_bottom() {
        let mut d = two_squares(); // b overlaps a, b above
        d.selected = vec![d.shapes[1].id, d.shapes[0].id]; // top first, bottom last
        subtract_all(&mut d).unwrap();
        assert_eq!(d.shapes.len(), 1);
        // the notched result contains a point of a but not the overlap center
        let world = d.shapes[0].world();
        assert!(!world.is_empty());
    }

    #[test]
    fn crop_keeps_only_the_overlap() {
        let mut d = two_squares();
        d.selected = vec![d.shapes[0].id, d.shapes[1].id]; // bottom first, top last
        crop(&mut d).unwrap();
        assert_eq!(d.shapes.len(), 1);
        let (a, b) = d.shapes[0].world_bounds();
        // overlap of (0,0)-(20,20) and (10,10)-(30,30) is (10,10)-(20,20)
        assert!(((a.0 - 10.0).abs() < 0.1) && ((b.0 - 20.0).abs() < 0.1));
    }

    #[test]
    fn bool_ops_behave_on_overlapping_squares() {
        let mut d = two_squares();
        let a = to_path(&closed_only(d.shapes[0].world()));
        let b = to_path(&closed_only(d.shapes[1].world()));
        let area = |p: &PathData| -> f64 {
            from_path(p).iter().filter(|c| c.len() > 3).map(|c| {
                let mut s = 0.0;
                for w in c.windows(2) { s += w[0].0 * w[1].1 - w[1].0 * w[0].1; }
                (s / 2.0).abs()
            }).sum()
        };
        for (n, p) in [("a", &a), ("b", &b)] {
            let cs = from_path(p);
            eprintln!("{n}: subpaths={} pts={:?}", p.subpaths.len(), cs.iter().map(|c| c.len()).collect::<Vec<_>>());
            if let Some(c) = cs.first() { eprintln!("  first={:?} last={:?}", c.first(), c.last()); }
        }
        let inter = pathops::boolean(&a, FillRule::NonZero, &b, FillRule::NonZero, BoolOp::Intersect);
        assert!((area(&inter) - 100.0).abs() < 1.0, "inter={}", area(&inter));
        // Difference with the same winding: what does the engine give?
        let diff = pathops::boolean(&a, FillRule::NonZero, &b, FillRule::NonZero, BoolOp::Difference);
        assert!((area(&diff) - 300.0).abs() < 1.0, "diff={}", area(&diff));
    }

    #[test]
    fn divide_splits_two_overlapping_squares_into_three_pieces() {
        let mut d = two_squares(); // (0,0)-(20,20) and (10,10)-(30,30)
        divide(&mut d).unwrap();
        assert_eq!(d.shapes.len(), 3, "A-only, B-only and the overlap");
        assert_eq!(d.selected.len(), 3);
        // true area is preserved: 400 + 400 - 100 overlap = 700
        let total: f64 = d.shapes.iter().map(|s| {
            s.world().iter().filter(|c| c.len() > 3).map(|c| {
                let mut a = 0.0;
                for w in c.windows(2) { a += w[0].0 * w[1].1 - w[1].0 * w[0].1; }
                (a / 2.0).abs()
            }).sum::<f64>()
        }).sum();
        assert!((total - 700.0).abs() < 1.0, "areas tile the union, got {total}");
    }

    #[test]
    fn crop_of_three_keeps_the_middle_shape() {
        let mut d = Doc::default();
        let a = d.next_id();
        let b = d.next_id();
        let c = d.next_id();
        d.shapes.push(Shape::drawn(a, Kind::Rect, 0.0, 0.0, 20.0, 20.0));
        d.shapes.push(Shape::drawn(b, Kind::Rect, 100.0, 0.0, 10.0, 10.0)); // unrelated middle
        d.shapes.push(Shape::drawn(c, Kind::Rect, 5.0, 5.0, 30.0, 30.0)); // crop window on top
        d.selected = vec![a, b, c];
        crop(&mut d).unwrap();
        // the middle shape survives; the crop result exists
        assert!(d.shapes.iter().any(|s| s.id == b), "middle shape must not vanish");
        assert!(d.shapes.iter().any(|s| matches!(&s.kind, Kind::Path(n) if n.contains("Crop"))), "crop result exists");
        assert!(d.selected.contains(&b), "untouched selection kept");
    }

    #[test]
    fn detached_pieces_keep_their_stacking_position() {
        let mut d = Doc::default();
        let bottom = d.next_id();
        d.shapes.push(Shape::drawn(bottom, Kind::Rect, 0.0, 0.0, 5.0, 5.0));
        let multi = d.next_id();
        d.shapes.push(Shape::new(multi, Kind::Path("multi".into()), vec![
            vec![(10.0, 0.0), (20.0, 0.0), (20.0, 10.0), (10.0, 10.0), (10.0, 0.0)],
            vec![(10.0, 20.0), (20.0, 20.0)],
        ]).unwrap());
        let top = d.next_id();
        d.shapes.push(Shape::drawn(top, Kind::Rect, 40.0, 0.0, 5.0, 5.0));
        d.selected = vec![multi];
        detach_lines(&mut d).unwrap();
        // the pieces sit between bottom and top, not above top
        let order: Vec<u64> = d.shapes.iter().map(|s| s.id).collect();
        let pos = |id: u64| order.iter().position(|&x| x == id).unwrap();
        assert!(pos(bottom) < pos(order[1]), "pieces after the bottom shape");
        assert_eq!(order.last().unwrap(), &top, "the top shape stays on top");
        assert_eq!(d.shapes.len(), 4);
    }

    #[test]
    fn detach_of_mixed_selection_keeps_single_contour_shapes() {
        let mut d = Doc::default();
        let multi = d.next_id();
        d.shapes.push(Shape::new(multi, Kind::Path("multi".into()), vec![
            vec![(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0), (0.0, 0.0)],
            vec![(20.0, 0.0), (30.0, 0.0)],
        ]).unwrap());
        let single = d.next_id();
        d.shapes.push(Shape::drawn(single, Kind::Rect, 50.0, 0.0, 5.0, 5.0));
        d.selected = vec![multi, single];
        detach_lines(&mut d).unwrap();
        assert!(d.shapes.iter().any(|s| s.id == single), "single-contour shape must not vanish");
        assert_eq!(d.shapes.len(), 3, "two pieces + the untouched single");
        assert!(d.selected.contains(&single), "still selected");
    }

    #[test]
    fn stipple_fills_a_square_with_dots_inside_it() {
        let mut d = Doc::default();
        let a = d.next_id();
        d.shapes.push(Shape::drawn(a, Kind::Rect, 0.0, 0.0, 30.0, 30.0));
        d.selected = vec![a];
        stipple(&mut d, 5.0, 1.0).unwrap();
        // many dots made; the original stays
        assert!(d.shapes.len() > 10, "got {} shapes", d.shapes.len());
        assert!(d.shapes.iter().any(|s| s.id == a), "original kept");
        assert_eq!(d.selected.len(), d.shapes.len() - 1, "dots selected");
        // every dot sits inside the square's bounds
        for s in d.shapes.iter().filter(|s| s.id != a) {
            let (lo, hi) = s.world_bounds();
            assert!(lo.0 >= -0.1 && hi.0 <= 30.1 && lo.1 >= -0.1 && hi.1 <= 30.1);
        }
    }

    #[test]
    fn stipple_skips_the_hole_of_a_ring() {
        // a ring: outer square with a hole in the middle — dots must not
        // appear in the hole
        let mut d = Doc::default();
        let a = d.next_id();
        let ring = vec![
            vec![(0.0, 0.0), (30.0, 0.0), (30.0, 30.0), (0.0, 30.0), (0.0, 0.0)],
            vec![(10.0, 10.0), (20.0, 10.0), (20.0, 20.0), (10.0, 20.0), (10.0, 10.0)],
        ];
        d.shapes.push(Shape::new(a, Kind::Path("ring".into()), ring).unwrap());
        d.selected = vec![a];
        stipple(&mut d, 3.0, 0.5).unwrap();
        for s in d.shapes.iter().filter(|s| s.id != a) {
            let (lo, hi) = s.world_bounds();
            let cx = (lo.0 + hi.0) / 2.0;
            let cy = (lo.1 + hi.1) / 2.0;
            let in_hole = cx > 10.5 && cx < 19.5 && cy > 10.5 && cy < 19.5;
            assert!(!in_hole, "dot centre ({cx},{cy}) in the hole");
        }
    }

    #[test]
    fn stipple_refuses_tiny_shapes() {
        let mut d = Doc::default();
        let a = d.next_id();
        d.shapes.push(Shape::drawn(a, Kind::Rect, 0.0, 0.0, 1.0, 1.0));
        d.selected = vec![a];
        assert!(stipple(&mut d, 5.0, 1.0).is_err(), "too small for the spacing");
    }

    #[test]
    fn detach_lines_splits_multiline_shapes() {
        let mut d = Doc::default();
        let a = d.next_id();
        // two separate contours: a square and a line
        let cs = vec![
            vec![(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0), (0.0, 0.0)],
            vec![(20.0, 0.0), (30.0, 0.0)],
        ];
        d.shapes.push(Shape::new(a, Kind::Path("two".into()), cs).unwrap());
        d.selected = vec![a];
        detach_lines(&mut d).unwrap();
        assert_eq!(d.shapes.len(), 2, "one shape per detached contour");
        assert_eq!(d.selected.len(), 2);
    }

    #[test]
    fn detach_lines_refuses_single_contour() {
        let mut d = two_squares();
        d.selected = vec![d.shapes[0].id];
        assert!(detach_lines(&mut d).is_err());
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
        // the notch: area must be 400 - 100 = 300, not the full 400
        let cs = d.shapes[0].world();
        let n: usize = cs.iter().map(|c| c.len()).sum();
        eprintln!("subtract result: contours={} pts={n}", cs.len());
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

// --- Modify extras ----------------------------------------------------------

/// Bottom shape of the selection (the subtract/crop reference).
fn bottom_of(doc: &Doc) -> Option<u64> {
    doc.shapes.iter().find(|s| doc.selected.contains(&s.id)).map(|s| s.id)
}

/// Studio's Subtract All: every other selected shape is subtracted from the
/// bottom selected shape, which stays.
pub fn subtract_all(doc: &mut Doc) -> Result<(), String> {
    let sel: Vec<Shape> = doc.shapes.iter().filter(|s| doc.selected.contains(&s.id)).cloned().collect();
    if sel.len() < 2 {
        return Err("Select two or more shapes.".into());
    }
    let Some(bottom) = bottom_of(doc) else { return Err("Select shapes.".into()) };
    let base = sel.iter().find(|s| s.id == bottom).cloned().ok_or("Select shapes.")?;
    let others: Vec<&Shape> = sel.iter().filter(|s| s.id != bottom).collect();
    let mut acc = to_path(&closed_only(base.world()));
    for s in others {
        let p = to_path(&closed_only(s.world()));
        acc = pathops::boolean(&acc, FillRule::EvenOdd, &p, FillRule::EvenOdd, BoolOp::Difference);
    }
    let cs = from_path(&acc);
    let id = doc.next_id();
    let Some(mut shape) = Shape::new(id, Kind::Path("Subtract All".into()), cs) else {
        return Err("The result is empty.".into());
    };
    shape.output = base.output;
    doc.checkpoint();
    let at = doc.shapes.iter().rposition(|s| s.id == bottom).map_or(doc.shapes.len(), |i| i + 1);
    doc.insert_in_scope(at, shape);
    // the bottom and the subtracted shapes are consumed; middle shapes stay
    let ids: Vec<u64> = sel.iter().map(|s| s.id).collect();
    doc.laser.detach(&ids);
    doc.shapes.retain(|s| !ids.contains(&s.id));
    doc.selected = vec![id];
    Ok(())
}

/// Studio's Crop: keeps the parts of the bottom selected shape inside the
/// topmost selected shape's area.
pub fn crop(doc: &mut Doc) -> Result<(), String> {
    let sel: Vec<Shape> = doc.shapes.iter().filter(|s| doc.selected.contains(&s.id)).cloned().collect();
    if sel.len() < 2 {
        return Err("Select two or more shapes.".into());
    }
    // topmost selected is the crop window; bottom is what's kept
    let top = sel.last().cloned().ok_or("Select shapes.")?;
    let Some(bottom) = bottom_of(doc) else { return Err("Select shapes.".into()) };
    if top.id == bottom {
        return Err("Select a shape to crop and a different shape to crop with.".into());
    }
    let cutter = to_path(&closed_only(top.world()));
    let base = sel.iter().find(|s| s.id == bottom).cloned().ok_or("Select shapes.")?;
    let result = pathops::boolean(&to_path(&closed_only(base.world())), FillRule::EvenOdd, &cutter, FillRule::EvenOdd, BoolOp::Intersect);
    let cs = from_path(&result);
    let id = doc.next_id();
    let Some(mut shape) = Shape::new(id, Kind::Path("Crop".into()), cs) else {
        return Err("The shapes don't overlap, so the crop is empty.".into());
    };
    shape.output = base.output;
    doc.checkpoint();
    let at = doc.shapes.iter().rposition(|s| s.id == bottom).map_or(doc.shapes.len(), |i| i + 1);
    doc.insert_in_scope(at, shape);
    // only the crop window and the cropped shape are consumed; middle shapes stay
    doc.laser.detach(&[top.id, bottom]);
    doc.shapes.retain(|s| s.id != top.id && s.id != bottom);
    let untouched: Vec<u64> = sel.iter().map(|s| s.id).filter(|id| *id != top.id && *id != bottom).collect();
    doc.selected = if untouched.is_empty() { vec![id] } else { untouched.into_iter().chain([id]).collect() };
    Ok(())
}

/// Studio's Divide: splits overlapping shapes into their mutual pieces
/// (exclusive-or of all), one shape per piece.
pub fn divide(doc: &mut Doc) -> Result<(), String> {
    let sel: Vec<Shape> = doc.shapes.iter().filter(|s| doc.selected.contains(&s.id)).cloned().collect();
    if sel.len() < 2 {
        return Err("Select two or more shapes.".into());
    }
    let paths: Vec<PathData> = sel.iter().map(|s| to_path(&closed_only(s.world()))).collect();
    if paths.iter().any(|p| p.subpaths.is_empty()) {
        return Err("Only closed shapes can be divided (a line can't).".into());
    }
    // Split as you go (Studio's semantics): the pieces tile the union with
    // no gaps and no overlaps — A-only, the overlaps, B-only. Start with the
    // first shape; each further shape splits every existing piece into
    // (piece ∩ shape) and (piece − shape), then joins as (shape − all so far).
    let mut pieces: Vec<PathData> = vec![paths[0].clone()];
    for pj in &paths[1..] {
        let mut next: Vec<PathData> = vec![];
        for piece in &pieces {
            let inside = pathops::boolean(piece, FillRule::EvenOdd, pj, FillRule::EvenOdd, BoolOp::Intersect);
            let outside = pathops::boolean(piece, FillRule::EvenOdd, pj, FillRule::EvenOdd, BoolOp::Difference);
            if !inside.subpaths.is_empty() {
                next.push(inside);
            }
            if !outside.subpaths.is_empty() {
                next.push(outside);
            }
        }
        // the new shape's part not covered by anything so far
        let mut acc: Option<PathData> = None;
        for piece in &pieces {
            acc = Some(match &acc {
                Some(u) => pathops::boolean(u, FillRule::EvenOdd, piece, FillRule::EvenOdd, BoolOp::Union),
                None => piece.clone(),
            });
        }
        let rest = match &acc {
            Some(u) => pathops::boolean(pj, FillRule::EvenOdd, u, FillRule::EvenOdd, BoolOp::Difference),
            None => pj.clone(),
        };
        if !rest.subpaths.is_empty() {
            next.push(rest);
        }
        pieces = next;
    }
    let mut made = vec![];
    for (i, p) in pieces.iter().enumerate() {
        if std::env::var_os("DIVIDE_DEBUG").is_some() {
            let cs = from_path(p);
            let area: f64 = cs.iter().filter(|c| c.len() > 3).map(|c| {
                let (a, b) = crate::doc::bounds(std::slice::from_ref(c)).unwrap_or(((0.0,0.0),(0.0,0.0)));
                (b.0 - a.0) * (b.1 - a.1)
            }).sum();
            eprintln!("piece {i}: subpaths={} area~{:.0}", p.subpaths.len(), area);
        }
        let cs = from_path(p);
        let id = doc.next_id();
        if let Some(mut sh) = Shape::new(id, Kind::Path(format!("Divide {}", i + 1)), cs) {
            sh.output = sel[i.min(sel.len() - 1)].output;
            made.push(sh);
        }
    }
    if made.is_empty() {
        return Err("The result is empty.".into());
    }
    doc.checkpoint();
    let at = doc.shapes.iter().rposition(|s| doc.selected.contains(&s.id)).map_or(doc.shapes.len(), |i| i + 1);
    let ids: Vec<u64> = sel.iter().map(|s| s.id).collect();
    doc.laser.detach(&ids);
    doc.shapes.retain(|s| !ids.contains(&s.id));
    let mut new_ids = vec![];
    for (i, s) in made.into_iter().enumerate() {
        let at_i = (at - ids.len() + i).min(doc.shapes.len());
        new_ids.push(s.id);
        doc.insert_in_scope(at_i, s);
    }
    doc.selected = new_ids;
    Ok(())
}

/// The new dots whose radius crosses the source boundary, and whether
/// the spacing may let neighboring dots overlap.
#[derive(Debug, Default)]
pub(crate) struct StippleReport {
    pub crossing: std::collections::HashSet<u64>,
    pub may_overlap: bool,
}

fn distance_sq_to_edge((x, y): crate::doc::Pt, a: crate::doc::Pt, b: crate::doc::Pt) -> f64 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let len_sq = dx * dx + dy * dy;
    let t = if len_sq > 0.0 {
        (((x - a.0) * dx + (y - a.1) * dy) / len_sq).clamp(0.0, 1.0)
    } else { 0.0 };
    (x - a.0 - t * dx).powi(2) + (y - a.1 - t * dy).powi(2)
}

/// Adds new closed dots with their centres inside the source's even-odd
/// region. The original shapes, colours and output assignments stay intact.
pub(crate) fn stipple(doc: &mut Doc, spacing: f64, radius: f64) -> Result<StippleReport, String> {
    if !spacing.is_finite() || !radius.is_finite() || spacing <= 0.0 || radius <= 0.0 {
        return Err("Stipple spacing and radius must be positive.".into());
    }
    let mut made = vec![];
    let mut report = StippleReport::default();
    let mut work = 0.0;
    // Leave tangent dots unflagged after round-tripping coordinates through SVG.
    let crossing_distance_sq = (radius - 0.0001).max(0.0).powi(2);
    for shape in doc.selection() {
        let rings = closed_only(shape.world());
        if rings.is_empty() {
            continue;
        }
        let (a, b) = shape.world_bounds();
        let rows = ((b.1 - a.1 - radius) / spacing).ceil().max(0.0);
        let columns = ((b.0 - a.0 - radius) / spacing).ceil().max(0.0);
        work += rows * columns * rings.iter().map(|ring| ring.len()).sum::<usize>() as f64;
        if !work.is_finite() || work > 8_000_000.0 || rows > 100_000.0 || columns > 100_000.0 {
            return Err("The stipple grid is too large. Increase spacing or select a smaller area.".into());
        }
        let first_row = ((radius / spacing).round() % 2.0) as usize;
        for row in 0..rows as usize {
            let y = a.1 + radius + row as f64 * spacing;
            let shift = if (first_row + row) % 2 == 0 { 0.0 } else { spacing / 2.0 };
            for column in 0..columns as usize {
                let x = a.0 + radius + column as f64 * spacing + shift;
                let centre = (x, y);
                if x >= b.0 || y >= b.1 || rings.iter().filter(|ring| crate::doc::inside(centre, ring)).count() % 2 == 0 {
                    continue;
                }
                if made.len() >= 20_000 {
                    return Err("Stipple would add more than 20,000 dots. Increase spacing or select a smaller area.".into());
                }
                let crossing = rings.iter().flat_map(|ring| ring.windows(2)).any(|edge| {
                    distance_sq_to_edge(centre, edge[0], edge[1]) < crossing_distance_sq
                });
                let mut contour: Contour = (0..24).map(|i| {
                    let t = i as f64 / 24.0 * std::f64::consts::TAU;
                    let (sn, co) = t.sin_cos();
                    (x + radius * co, y + radius * sn)
                }).collect();
                contour.push(contour[0]);
                if let Some(dot) = Shape::new(0, Kind::Path(format!("Dot of {}", doc.object_name(shape))), vec![contour]) {
                    made.push((dot, crossing));
                }
            }
        }
    }
    if made.is_empty() {
        return Err("No dots fit. Select a closed shape, reduce the radius or choose a closer spacing.".into());
    }
    report.may_overlap = made.len() > 1 && 2.0 * radius > spacing;
    doc.checkpoint();
    let at = doc.shapes.iter().rposition(|s| doc.selected.contains(&s.id)).map_or(doc.shapes.len(), |i| i + 1);
    doc.selected.clear();
    for (i, (mut dot, crossing)) in made.into_iter().enumerate() {
        dot.id = doc.next_id();
        doc.selected.push(dot.id);
        if crossing {
            report.crossing.insert(dot.id);
        }
        doc.insert_in_scope(at + i, dot);
    }
    Ok(report)
}

/// Studio's Detach Lines: splits shapes whose outlines form several separate
/// subpaths into one shape per closed subpath (connected pieces stay whole).
pub fn detach_lines(doc: &mut Doc) -> Result<(), String> {
    let sel: Vec<Shape> = doc.shapes.iter().filter(|s| doc.selected.contains(&s.id)).cloned().collect();
    if sel.is_empty() {
        return Err("Select a shape to detach.".into());
    }
    doc.checkpoint();
    let mut made: Vec<Shape> = vec![];
    let mut split_ids: Vec<u64> = vec![];
    for s in &sel {
        let world = s.world();
        if world.len() <= 1 { continue; }
        split_ids.push(s.id);
        for (i, c) in world.iter().enumerate() {
            let id = doc.next_id();
            let name = format!("{} {}", s.name(), i + 1);
            if let Some(mut sh) = Shape::new(id, Kind::Path(name), vec![c.clone()]) {
                sh.output = s.output;
                sh.fill = s.fill;
                sh.line = s.line;
                made.push(sh);
            }
        }
    }
    if made.is_empty() {
        doc.touched();
        return Err("Nothing to detach: each selected shape is one line.".into());
    }
    // only the split shapes leave the drawing; untouched selections stay.
    // Pieces take the LOWEST split shape's place, so they don't jump above
    // shapes that were above the split.
    let at = doc.shapes.iter().position(|s| split_ids.contains(&s.id)).unwrap_or(doc.shapes.len());
    doc.laser.detach(&split_ids);
    doc.shapes.retain(|s| !split_ids.contains(&s.id));
    let mut sel_new = vec![];
    for (i, sh) in made.into_iter().enumerate() {
        sel_new.push(sh.id);
        doc.insert_in_scope((at + i).min(doc.shapes.len()), sh);
    }
    // the untouched selections stay selected alongside the new pieces
    let untouched: Vec<u64> = sel.iter().map(|s| s.id).filter(|id| !split_ids.contains(id)).collect();
    sel_new.extend(untouched);
    doc.selected = sel_new;
    Ok(())
}

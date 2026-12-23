//! Kerf is the full width of material removed. The beam centre follows the
//! waste side of a boundary, including holes assigned to other operations.
use crate::doc::{Contour, Pt, inside};
use craft::geom::{Anchor, FillRule, PathData, Point, SubPath};
use craft::pathops::{self, Join};

const COMPLEX: &str = "Too many edges for kerf compensation. Simplify or split this job.";
const INVALID: &str = "Kerf needs closed outlines that do not overlap, cross or touch.";
const COLLAPSE: &str = "Kerf would close a gap, split an outline or remove a hole. Reduce the kerf.";

fn side(a: Pt, b: Pt, c: Pt) -> f64 {
    (b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0)
}

fn area(path: &[Pt]) -> f64 {
    path.windows(2).map(|p| side(path[0], p[0], p[1])).sum::<f64>().abs() / 2.
}

/// Validate before normalization (which could silently repair a crossing).
/// Record *which* outlines surround each ring, not just the nesting depth.
fn nesting(paths: &[Contour]) -> Result<Vec<Vec<usize>>, &'static str> {
    let count: usize = paths.iter().map(Vec::len).sum();
    let mut budget = 25_000_000usize;
    if count > 500_000 || count.saturating_mul(paths.len()) > budget {
        return Err(COMPLEX);
    }
    let mut edges = Vec::with_capacity(count);
    for (i, path) in paths.iter().enumerate() {
        if path.len() < 4
            || path.first() != path.last()
            || path.iter().any(|&(x, y)| !(x.abs() <= 1e6 && y.abs() <= 1e6))
            || area(path) == 0.
        {
            return Err(INVALID);
        }
        for (j, pair) in path.windows(2).enumerate() {
            let (a, b) = (pair[0], pair[1]);
            if a == b {
                return Err(INVALID);
            }
            edges.push(if a < b { (a, b, i, j) } else { (b, a, i, j) });
        }
    }
    // Sweep in x just like the planner, here before G-code rounding.
    edges.sort_unstable_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
    for (n, &(a, b, i, j)) in edges.iter().enumerate() {
        for &(c, d, k, l) in &edges[n + 1..] {
            if c.0 > b.0 {
                break;
            }
            budget = budget.checked_sub(1).ok_or(COMPLEX)?;
            let straddles = |u: f64, v: f64| u.min(v) <= 0. && u.max(v) >= 0.;
            if c.1.min(d.1) > a.1.max(b.1)
                || a.1.min(b.1) > c.1.max(d.1)
                || !straddles(side(a, b, c), side(a, b, d))
                || !straddles(side(c, d, a), side(c, d, b))
            {
                continue;
            }
            let adjacent = i == k && (j.abs_diff(l) == 1 || j.abs_diff(l) == paths[i].len() - 2);
            // Neighbours can share an endpoint but must not double back.
            if !adjacent || (side(a, b, c) == 0. && side(a, b, d) == 0. && b != c) {
                return Err(INVALID);
            }
        }
    }
    Ok(paths
        .iter()
        .enumerate()
        .map(|(i, path)| {
            paths.iter().enumerate().filter_map(|(j, other)| (i != j && inside(path[0], other)).then_some(j)).collect()
        })
        .collect())
}

/// Supply all enabled Cut paths together. Offset separately to preserve
/// contour indices and operation settings, then recheck the whole job.
pub(super) fn compensate(paths: Vec<Contour>, kerf_mm: f64) -> Result<Vec<Contour>, String> {
    if !(0.0..=0.5).contains(&kerf_mm) {
        return Err("Kerf must be between 0 and 0.5 mm.".into());
    }
    let parents = nesting(&paths)?;
    if kerf_mm == 0. {
        return Ok(paths);
    }
    let mut out = Vec::with_capacity(paths.len());
    let mut points = 0usize;
    for (path, ancestors) in paths.into_iter().zip(&parents) {
        let hole = ancestors.len() % 2 == 1;
        let delta = if hole { -kerf_mm / 2. } else { kerf_mm / 2. };
        let anchors = path[..path.len() - 1].iter().map(|&(x, y)| Anchor::corner(Point::new(x, y))).collect();
        let src = PathData::new(vec![SubPath::new(anchors, true)]);
        let region = pathops::try_normalize(&src, FillRule::EvenOdd).map_err(|_| INVALID)?;
        let offset = pathops::try_offset_path(&region, delta, Join::Round, 4.).map_err(|_| COLLAPSE)?;
        if region.subpaths.len() != 1 || offset.subpaths.len() != 1 || !offset.subpaths[0].closed {
            return Err(COLLAPSE.into());
        }
        let mut ring = crate::ops::flatten_path(&offset, 0.001).pop().ok_or(COLLAPSE)?;
        ring.dedup();
        points += ring.len();
        if points > 500_000 {
            return Err(COMPLEX.into());
        }
        if ring.len() < 4 || (area(&ring) - area(&path)) * delta <= 0. {
            return Err(COLLAPSE.into());
        }
        out.push(ring);
    }
    if nesting(&out).map_err(|e| if e == INVALID { COLLAPSE } else { e })? != parents {
        return Err(COLLAPSE.into());
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn square(a: f64, b: f64) -> Contour {
        vec![(a, a), (b, a), (b, b), (a, b), (a, a)]
    }

    #[test]
    fn shuffled_holes_and_islands_keep_their_operation_indices() {
        let mut outer = square(1., 20.);
        outer.reverse();
        let rings = compensate(vec![square(5., 15.), square(7., 9.), outer], 0.2).unwrap();
        for (ring, (min, max)) in rings.iter().zip([(5.1, 14.9), (6.9, 9.1), (0.9, 20.1)]) {
            assert_eq!(ring.first(), ring.last());
            for axis in [|p: &Pt| p.0, |p: &Pt| p.1] {
                assert!((ring.iter().map(axis).fold(f64::INFINITY, f64::min) - min).abs() < 0.001);
                assert!((ring.iter().map(axis).fold(f64::NEG_INFINITY, f64::max) - max).abs() < 0.001);
            }
        }
    }

    #[test]
    fn refuses_collapse_and_collisions_across_operations() {
        assert!(compensate(vec![square(1., 20.), square(5., 5.1)], 0.2).is_err());
        assert!(compensate(vec![square(1., 5.), square(5.05, 7.)], 0.2).is_err());
        assert!(compensate(vec![square(1., 20.), square(2., 15.), square(2.05, 10.)], 0.2).is_err());
    }

    #[test]
    fn rejects_invalid_source_before_normalization() {
        let path = square(2., 6.);
        assert_eq!(compensate(vec![path.clone()], 0.).unwrap(), vec![path.clone()]);
        assert!(compensate(vec![path.clone()], 0.5).is_ok());
        for bad in [-0.1, 0.501, f64::NAN, f64::INFINITY] {
            assert!(compensate(vec![path.clone()], bad).is_err());
        }
        assert!(compensate(vec![path[..4].to_vec()], 0.1).is_err());
        assert!(compensate(vec![path.clone(), square(6., 12.)], 0.1).is_err());
        let mut bow = path.clone();
        bow.swap(1, 2);
        bow[1].1 += 0.5;
        assert!(compensate(vec![bow], 0.1).is_err());
        let mut nan = path;
        nan[2].0 = f64::NAN;
        assert!(compensate(vec![nan], 0.1).is_err());
    }
}

//! SVG → polylines in mm. Curves are flattened; fills/strokes are ignored,
//! every path outline is cut.

use crate::job::Contour;
use anyhow::{Context, Result};
use usvg::tiny_skia_path::{PathSegment, Point};

const PX_TO_MM: f64 = 25.4 / 96.0;

pub fn load(path: &std::path::Path, tolerance_mm: f64, offset_mm: (f64, f64)) -> Result<Vec<Contour>> {
    let data = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
    let tree = usvg::Tree::from_data(&data, &usvg::Options::default()).context("parsing SVG")?;
    let mut out = vec![];
    walk(tree.root(), tolerance_mm, offset_mm, &mut out);
    Ok(out)
}

fn walk(g: &usvg::Group, tol: f64, off: (f64, f64), out: &mut Vec<Contour>) {
    for node in g.children() {
        match node {
            usvg::Node::Group(g) => walk(g, tol, off, out),
            usvg::Node::Path(p) => {
                let ts = p.abs_transform();
                let map = |pt: Point| {
                    let mut q = pt;
                    ts.map_point(&mut q);
                    (q.x as f64 * PX_TO_MM + off.0, q.y as f64 * PX_TO_MM + off.1)
                };
                flatten(p.data(), tol, map, out);
            }
            _ => {}
        }
    }
}

fn flatten(path: &usvg::tiny_skia_path::Path, tol: f64, map: impl Fn(Point) -> (f64, f64), out: &mut Vec<Contour>) {
    let mut cur: Contour = vec![];
    let mut start = Point::zero();
    let mut last = Point::zero();
    let push = |cur: &mut Contour, out: &mut Vec<Contour>| {
        if cur.len() >= 2 {
            out.push(std::mem::take(cur));
        } else {
            cur.clear();
        }
    };
    for seg in path.segments() {
        match seg {
            PathSegment::MoveTo(p) => {
                push(&mut cur, out);
                cur.push(map(p));
                start = p;
                last = p;
            }
            PathSegment::LineTo(p) => {
                cur.push(map(p));
                last = p;
            }
            PathSegment::QuadTo(c, p) => {
                let n = steps(&[last, c, p], tol);
                for i in 1..=n {
                    let t = i as f32 / n as f32;
                    let u = 1.0 - t;
                    cur.push(map(Point::from_xy(
                        u * u * last.x + 2.0 * u * t * c.x + t * t * p.x,
                        u * u * last.y + 2.0 * u * t * c.y + t * t * p.y,
                    )));
                }
                last = p;
            }
            PathSegment::CubicTo(c1, c2, p) => {
                let n = steps(&[last, c1, c2, p], tol);
                for i in 1..=n {
                    let t = i as f32 / n as f32;
                    let u = 1.0 - t;
                    let (a, b, c, d) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
                    cur.push(map(Point::from_xy(
                        a * last.x + b * c1.x + c * c2.x + d * p.x,
                        a * last.y + b * c1.y + c * c2.y + d * p.y,
                    )));
                }
                last = p;
            }
            PathSegment::Close => {
                cur.push(map(start));
                last = start;
            }
        }
    }
    push(&mut cur, out);
}

/// Segment count from control-polygon length (conservative, cheap).
fn steps(pts: &[Point], tol_mm: f64) -> usize {
    let len: f32 = pts.windows(2).map(|w| w[0].distance(w[1])).sum();
    let len_mm = len as f64 * PX_TO_MM;
    ((len_mm / (tol_mm * 8.0).max(0.05)).ceil() as usize).clamp(2, 512)
}

#[cfg(test)]
mod tests {
    #[test]
    fn square_in_mm() {
        let dir = std::env::temp_dir().join("cameo5a-test.svg");
        std::fs::write(&dir, r#"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="100mm" viewBox="0 0 100 100">
            <rect x="10" y="10" width="20" height="20" fill="none" stroke="black"/></svg>"#).unwrap();
        let cs = super::load(&dir, 0.1, (0.0, 0.0)).unwrap();
        assert_eq!(cs.len(), 1);
        let c = &cs[0];
        assert!((c[0].0 - 10.0).abs() < 0.01 && (c[0].1 - 10.0).abs() < 0.01, "{c:?}");
        assert!(c.iter().any(|p| (p.0 - 30.0).abs() < 0.01 && (p.1 - 30.0).abs() < 0.01));
    }
}

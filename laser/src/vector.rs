//! Validate cut topology after quantization. Once intersecting/touching loops
//! have been ruled out, one vertex suffices for a strict containment test.
use super::*;
use std::collections::HashMap;

type P = (i64, i64); // integral micrometres, bounded before scaling
type Edge = (P, P);

fn grid((x, y): Point) -> P {
    ((x * 1000.).round() as i64, (y * 1000.).round() as i64)
}

fn side(a: P, b: P, c: P) -> i64 {
    (b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0)
}

fn touches((a, b): Edge, (c, d): Edge) -> bool {
    let straddles = |u: i64, v: i64| u.min(v) <= 0 && u.max(v) >= 0;
    // Called with overlapping x bounds.
    a.1.min(b.1) <= c.1.max(d.1)
        && c.1.min(d.1) <= a.1.max(b.1)
        && straddles(side(a, b, c), side(a, b, d))
        && straddles(side(c, d, a), side(c, d, b))
}

struct Cut<'a> {
    op: &'a Operation<'a>,
    points: Path,
    bounds: Bounds,
    depth: usize,
}

impl Cut<'_> {
    fn surrounds(&self, inner: &Self, job: &mut Builder) -> Result<bool, String> {
        let ((x, y), (r, b)) = self.bounds;
        let ((a, c), (d, e)) = inner.bounds;
        if a <= x || c <= y || d >= r || e >= b {
            return Ok(false);
        }
        job.work(self.points.len())?;
        let p = grid(inner.points[0]);
        let mut inside = false;
        for pair in self.points.windows(2) {
            let (f, g) = (grid(pair[0]), grid(pair[1]));
            if (f.1 > p.1) != (g.1 > p.1) && (side(f, g, p) > 0) == (g.1 > f.1) {
                inside = !inside;
            }
        }
        Ok(inside)
    }
}

fn draw(job: &mut Builder, op: &Operation<'_>, points: &[Point]) -> Result<(), String> {
    let s = power(job.profile, op);
    for pass in 1..=op.passes {
        job.push(op, pass, points[0], None)?;
        for &p in &points[1..] {
            job.push(op, pass, p, Some(s))?;
        }
    }
    Ok(())
}

#[derive(Default)]
pub(super) struct Vectors<'a> {
    cuts: Vec<Cut<'a>>,
    seen: HashMap<Edge, u64>,
}

impl<'a> Vectors<'a> {
    pub(super) fn add(&mut self, job: &mut Builder, op: &'a Operation<'a>) -> Result<(), String> {
        for geometry in &op.geometry {
            let Geometry::Paths(paths) = geometry else {
                return Err("Use Image for pictures, or trace them for a line operation.".into());
            };
            if paths.is_empty() {
                return Err("A vector shape has no paths.".into());
            }
            for path in paths {
                if path.len() > MAX_MOVES {
                    return Err(TOO_LARGE.into());
                }
                job.work(path.len())?;
                let mut points = Vec::with_capacity(path.len());
                let mut bounds = EMPTY;
                for &p in path {
                    let p = checked(job.profile, p)?;
                    if points.last() != Some(&p) {
                        include(&mut bounds, p);
                        points.push(p);
                    }
                }
                if points.len() < 2 {
                    return Err("A laser path collapses at 0.001 mm precision.".into());
                }
                for pair in points.windows(2) {
                    let (a, b) = (grid(pair[0]), grid(pair[1]));
                    if self.seen.len() >= MAX_MOVES {
                        return Err(TOO_LARGE.into());
                    }
                    if let Some(previous) = self.seen.insert((a.min(b), a.max(b)), op.id) {
                        return Err(format!(
                            "Duplicate laser segment in operations {previous} and {}. Remove overlapping output or use passes.",
                            op.id
                        ));
                    }
                }
                if op.mode == Mode::Cut {
                    if points.first() != points.last() || points.len() < 4 {
                        return Err(
                            "Cut needs a closed outline. Close the path or use Score.".into()
                        );
                    }
                    self.cuts.push(Cut {
                        op,
                        points,
                        bounds,
                        depth: 0,
                    });
                } else {
                    draw(job, op, &points)?;
                }
            }
        }
        Ok(())
    }

    pub(super) fn finish(mut self, job: &mut Builder) -> Result<(), String> {
        drop(self.seen);
        let mut edges = Vec::new();
        for (i, cut) in self.cuts.iter().enumerate() {
            for (j, w) in cut.points.windows(2).enumerate() {
                let (a, b) = (grid(w[0]), grid(w[1]));
                edges.push((a.min(b), a.max(b), i, j));
            }
        }
        edges.sort_unstable();
        for (n, &(a, b, i, j)) in edges.iter().enumerate() {
            for &(c, d, k, l) in &edges[n + 1..] {
                if c.0 > b.0 {
                    break;
                }
                job.work(1)?;
                if !touches((a, b), (c, d)) {
                    continue;
                }
                let adjacent = i == k
                    && (j.abs_diff(l) == 1 || j.abs_diff(l) == self.cuts[i].points.len() - 2);
                // Adjacent edges may meet at one endpoint. A reversal along an
                // edge, however, burns the same portion twice.
                if adjacent && (side(a, b, c) != 0 || side(a, b, d) != 0 || b == c) {
                    continue;
                }
                return Err("Cut outlines intersect, overlap or touch. Separate the paths or combine the shapes.".into());
            }
        }
        job.work(self.cuts.len().saturating_mul(self.cuts.len()))?;
        for i in 0..self.cuts.len() {
            for j in 0..self.cuts.len() {
                if self.cuts[j].surrounds(&self.cuts[i], job)? {
                    self.cuts[i].depth += 1;
                }
            }
        }
        self.cuts.sort_by_key(|cut| std::cmp::Reverse(cut.depth));
        for cut in self.cuts {
            draw(job, cut.op, &cut.points)?;
        }
        Ok(())
    }
}

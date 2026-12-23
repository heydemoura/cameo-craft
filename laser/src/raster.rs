//! Horizontal, one-way scanning. Process one row at a time and never clip
//! the acceleration margin to fit the bed.
use super::*;

#[derive(Clone, Copy)]
struct Span {
    left: f64,
    right: f64,
    s: u16,
}

fn row(
    job: &mut Builder,
    op: &Operation<'_>,
    pass: u8,
    y: f64,
    spans: &[Span],
) -> Result<(), String> {
    let Some(first) = spans.first() else {
        return Ok(());
    };
    // A1 planning assumptions. Qualify the acceleration and beam-off margin
    // against the connected firmware before enabling powered scanning.
    let speed = component(op.speed) / 60.;
    let lead = (speed.powi(2) / (2. * 500.) * 1000.).ceil() / 1000. + 1.;
    let mut x = first.left;
    job.push(op, pass, (x - lead, y), None)?;
    job.push(op, pass, (x, y), Some(0))?;
    for span in spans {
        if x != span.left {
            job.push(op, pass, (span.left, y), Some(0))?;
        }
        job.push(op, pass, (span.right, y), Some(span.s))?;
        x = span.right;
    }
    job.push(op, pass, (x + lead, y), Some(0))
}

fn centres(lo: f64, hi: f64, spacing: f64) -> impl Iterator<Item = f64> {
    let n = (((hi - lo) / spacing).round() as usize).max(1);
    let start = (hi + lo - spacing * (n - 1) as f64) * 0.5;
    (0..n).map(move |i| start + i as f64 * spacing)
}

fn fill(job: &mut Builder, op: &Operation<'_>, pass: u8) -> Result<(), String> {
    let mut bounds = EMPTY;
    let mut shapes = Vec::new();
    for geometry in &op.geometry {
        let Geometry::Paths(paths) = geometry else {
            return Err("Use Image to engrave a picture.".into());
        };
        let mut edges = Vec::new();
        for path in paths {
            job.work(path.len())?;
            if path.len() < 4 {
                return Err("Fill needs closed outlines.".into());
            }
            let first = checked(job.profile, path[0])?;
            let mut a = first;
            let start = edges.len();
            include(&mut bounds, a);
            for &end in &path[1..] {
                let b = checked(job.profile, end)?;
                include(&mut bounds, b);
                if a.1 != b.1 {
                    edges.push((a, b));
                }
                a = b;
            }
            if a != first || edges.len() == start {
                return Err("Fill needs closed outlines with a nonzero area.".into());
            }
        }
        if edges.is_empty() {
            return Err("A fill shape has no paths.".into());
        }
        shapes.push(edges);
    }
    let ((_, top), (_, bottom)) = bounds;
    let s = power(job.profile, op);
    let mut touched = vec![false; shapes.len()];
    let mut xs = Vec::new();
    let mut spans: Vec<Span> = Vec::new();
    for y in centres(top, bottom, op.interval) {
        let y = component(y);
        spans.clear();
        for (edges, seen) in shapes.iter().zip(&mut touched) {
            job.work(edges.len())?;
            xs.clear();
            // Half-open edge rule counts each shared vertex once. Compute
            // parity within each compound shape so holes don't erase neighbours.
            for &((x0, y0), (x1, y1)) in edges {
                if (y0 > y) != (y1 > y) {
                    xs.push(component(x0 + (y - y0) * (x1 - x0) / (y1 - y0)));
                }
            }
            xs.sort_unstable_by(f64::total_cmp);
            if !xs.len().is_multiple_of(2) {
                return Err("Invalid fill crossings.".into());
            }
            for pair in xs.as_chunks::<2>().0 {
                if pair[0] < pair[1] {
                    spans.push(Span {
                        left: pair[0],
                        right: pair[1],
                        s,
                    });
                    *seen = true;
                }
            }
        }
        // Expose overlapping fills only once. Do not bridge genuine gaps.
        spans.sort_unstable_by(|a, b| a.left.total_cmp(&b.left));
        spans.dedup_by(|next, prev| {
            if next.left > prev.right {
                return false;
            }
            prev.right = prev.right.max(next.right);
            true
        });
        row(job, op, pass, y, &spans)?;
    }
    if touched.contains(&false) {
        return Err(
            "No scan row covers part of the fill. Check the outlines or reduce the interval."
                .into(),
        );
    }
    Ok(())
}

struct Image<'a> {
    rgba: &'a [u8],
    width: usize,
    height: usize,
    origin: Point,
    axis_x: Point,
    axis_y: Point,
    det: f64,
    bounds: Bounds,
}

impl<'a> Image<'a> {
    fn read(profile: Profile, geometry: &Geometry<'a>) -> Result<Self, String> {
        let &Geometry::Image {
            rgba,
            width,
            height,
            origin,
            x_axis,
            y_axis,
        } = geometry
        else {
            return Err("Image engraving needs a picture.".into());
        };
        let (w, h) = (width as usize, height as usize);
        if w == 0 || h == 0 || w.checked_mul(h).and_then(|n| n.checked_mul(4)) != Some(rgba.len()) {
            return Err("Invalid RGBA pixel dimensions.".into());
        }
        let mut bounds = EMPTY;
        for x in [(0., 0.), x_axis] {
            for y in [(0., 0.), y_axis] {
                include(
                    &mut bounds,
                    checked(profile, (origin.0 + x.0 + y.0, origin.1 + x.1 + y.1))?,
                );
            }
        }
        let det = x_axis.0 * y_axis.1 - x_axis.1 * y_axis.0;
        let ((l, t), (r, b)) = bounds;
        if det.abs() < 1e-6 || l >= r || t >= b {
            return Err("Image transform collapses at laser precision.".into());
        }
        Ok(Self {
            rgba,
            width: w,
            height: h,
            origin,
            axis_x: x_axis,
            axis_y: y_axis,
            det,
            bounds,
        })
    }

    // Inverse affine sampling in bed space. Transparent pixels and cells
    // outside the transformed source always switch off, even during dithering.
    fn darkness(&self, x: f64, y: f64) -> f64 {
        let (dx, dy) = (x - self.origin.0, y - self.origin.1);
        let u = (dx * self.axis_y.1 - dy * self.axis_y.0) / self.det;
        let v = (dy * self.axis_x.0 - dx * self.axis_x.1) / self.det;
        if !(0.0..1.0).contains(&u) || !(0.0..1.0).contains(&v) {
            return 0.;
        }
        let col = (u * self.width as f64) as usize;
        let row = (v * self.height as f64) as usize;
        let i = 4 * (row * self.width + col);
        let px = &self.rgba[i..i + 4];
        let luminance = (2126 * u32::from(px[0]) + 7152 * u32::from(px[1]) + 722 * u32::from(px[2]))
            as f64
            / 2_550_000.;
        (1. - luminance) * f64::from(px[3]) / 255.
    }

    fn scan(&self, job: &mut Builder, op: &Operation<'_>, pass: u8) -> Result<(), String> {
        let ((left, top), (right, bottom)) = self.bounds;
        let nx = (((right - left) / op.interval).round() as usize).max(1);
        let step = (right - left) / nx as f64;
        let max = power(job.profile, op);
        let mut current = vec![0.; nx + 2];
        let mut next = vec![0.; nx + 2];
        let mut spans: Vec<Span> = Vec::new();
        let start = job.preview.moves.len();
        for y in centres(top, bottom, op.interval) {
            job.work(nx)?;
            spans.clear();
            for i in 0..nx {
                let dark = self.darkness(left + (i as f64 + 0.5) * step, y);
                if dark <= 0. {
                    continue;
                }
                let s = match op.image {
                    ImageMode::Threshold => {
                        if (1. - dark) * 255. <= f64::from(op.threshold) {
                            max
                        } else {
                            0
                        }
                    }
                    ImageMode::Grayscale => (dark * f64::from(max)).round() as u16,
                    ImageMode::Dither => {
                        // Floyd-Steinberg diffusion on a pair of padded rows.
                        let v = dark + current[i + 1];
                        let on = v >= 0.5;
                        let e = (v - if on { 1. } else { 0. }) / 16.;
                        current[i + 2] += 7. * e;
                        next[i] += 3. * e;
                        next[i + 1] += 5. * e;
                        next[i + 2] += e;
                        if on { max } else { 0 }
                    }
                };
                if s == 0 {
                    continue;
                }
                let l = component(left + i as f64 * step);
                let r = component(left + (i + 1) as f64 * step);
                if let Some(prev) = spans.last_mut()
                    && prev.s == s
                    && prev.right == l
                {
                    prev.right = r;
                } else {
                    spans.push(Span {
                        left: l,
                        right: r,
                        s,
                    });
                }
            }
            row(job, op, pass, y, &spans)?;
            std::mem::swap(&mut current, &mut next);
            next.fill(0.);
        }
        if job.preview.moves.len() == start {
            return Err("Image produced no marks. Review threshold, power and interval.".into());
        }
        Ok(())
    }
}

pub(super) fn add(job: &mut Builder, op: &Operation<'_>) -> Result<(), String> {
    if !(0.05..=2.).contains(&op.interval) {
        return Err("Scan interval must be 0.05–2 mm.".into());
    }
    if op.mode == Mode::Fill {
        for pass in 1..=op.passes {
            fill(job, op, pass)?;
        }
    } else {
        let mut images: Vec<Image<'_>> = Vec::new();
        for source in &op.geometry {
            let img = Image::read(job.profile, source)?;
            let ((l, t), (r, b)) = img.bounds;
            job.work(images.len())?;
            if images.iter().any(|other| {
                let ((x, y), (u, v)) = other.bounds;
                l < u && r > x && t < v && b > y
            }) {
                return Err(
                    "Image bounds overlap in one operation. Separate them before engraving.".into(),
                );
            }
            images.push(img);
        }
        for pass in 1..=op.passes {
            for image in &images {
                image.scan(job, op, pass)?;
            }
        }
    }
    Ok(())
}

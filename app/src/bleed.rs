//! Print-only edge colour for placed rasters. Sample in physical page units,
//! then use the same added ink for preview, PDF and registration checks.

use std::sync::{Arc, Mutex};

use crate::doc::{Pt, Shape};
use crate::trace::Picture;

pub(crate) const MAX_MM: f64 = 3.0;

#[derive(Debug, Default)]
pub(crate) struct Bleed {
    pub mm: f64,
    cache: Mutex<Option<Cache>>,
}

#[derive(Debug)]
struct Cache {
    picture: Picture,
    size: Pt,
    mm: f64,
    ink: Option<Arc<Ink>>,
}

impl PartialEq for Bleed {
    fn eq(&self, other: &Self) -> bool {
        self.mm == other.mm
    }
}

impl Clone for Bleed {
    fn clone(&self) -> Self {
        // Undo records and duplicate pictures keep the setting but build
        // their own print-size cache when they become visible.
        Self::with_mm(self.mm)
    }
}

impl Bleed {
    pub fn with_mm(mm: f64) -> Self {
        Self { mm, ..Self::default() }
    }

    pub fn ink(&self, picture: &Picture, size: Pt) -> Option<Arc<Ink>> {
        let (w, h) = size;
        if !(self.mm > 0.0 && self.mm <= MAX_MM && w.is_finite() && h.is_finite() && w > 0.0 && h > 0.0) {
            return None;
        }
        let mut cache = self.cache.lock().unwrap_or_else(|err| err.into_inner());
        if let Some(hit) = cache.as_ref().filter(|entry| {
            entry.size == size && entry.mm == self.mm && Arc::ptr_eq(&entry.picture.0, &picture.0)
        }) {
            return hit.ink.clone();
        }
        let ink = expand(&picture.0, size, self.mm).map(Arc::new);
        *cache = Some(Cache { picture: picture.clone(), size, mm: self.mm, ink: ink.clone() });
        ink
    }
}

#[derive(Debug)]
pub(crate) struct Ink {
    pub width: usize,
    pub height: usize,
    pub rgba: Vec<[u8; 4]>,
    step: f64,
    pad: usize,
}

impl Ink {
    /// Map the ink grid to the picture even when it is rotated or mirrored.
    pub fn point_map(&self, shape: &Shape) -> impl Fn(usize, usize) -> Pt + use<> {
        let [a, b, c] = image_corners(shape);
        let ux = (b.0 - a.0) / shape.w * self.step;
        let uy = (b.1 - a.1) / shape.w * self.step;
        let vx = (c.0 - a.0) / shape.h * self.step;
        let vy = (c.1 - a.1) / shape.h * self.step;
        let pad = self.pad as f64;
        move |x, y| {
            let x = x as f64 - pad;
            let y = y as f64 - pad;
            (a.0 + x * ux + y * vx, a.1 + x * uy + y * vy)
        }
    }

    pub fn frame(&self, shape: &Shape) -> [Pt; 3] {
        let point = self.point_map(shape);
        [point(0, 0), point(self.width, 0), point(0, self.height)]
    }
}

/// Three corners in raster order, including both artwork flips.
pub(crate) fn image_corners(shape: &Shape) -> [Pt; 3] {
    let mut corners = shape.corners();
    if shape.flip_x {
        corners.swap(0, 1);
        corners.swap(2, 3);
    }
    if shape.flip_y {
        corners.swap(0, 3);
        corners.swap(1, 2);
    }
    [corners[0], corners[1], corners[3]]
}

pub(crate) fn blank(px: &[u8; 4]) -> bool {
    px[3] == 0 || px[..3] == [255; 3]
}

fn expand(source: &craft::trace::Raster, (w, h): Pt, mm: f64) -> Option<Ink> {
    // The extra ink layer can be smaller than the original. The original
    // pixels still print at their original resolution and transform.
    let step = (w.max(h) / 1200.0).max(0.125);
    let pad = (mm / step).ceil() as usize;
    let width = (w / step).ceil() as usize + 2 * pad;
    let height = (h / step).ceil() as usize + 2 * pad;
    let mut seed = vec![None; width * height];
    let raster = source.rgba.as_chunks::<4>().0;
    for y in pad..height - pad {
        let v = (y - pad) as f64 * step + step / 2.0;
        if v >= h { break; }
        let sy = (v / h * f64::from(source.height)) as usize;
        for x in pad..width - pad {
            let u = (x - pad) as f64 * step + step / 2.0;
            if u >= w { break; }
            let sx = (u / w * f64::from(source.width)) as usize;
            let i = sy * source.width as usize + sx;
            if !blank(&raster[i]) {
                seed[y * width + x] = Some(i);
            }
        }
    }
    if seed.iter().all(Option::is_none) {
        return None;
    }
    let outside = exterior(&seed, width, height);
    let mut rgba = vec![[0; 4]; width * height];
    // The nearest seed in each row, used by the separable distance transform.
    let mut horizontal = vec![None; width * height];
    for (row, nearest) in seed.chunks_exact(width).zip(horizontal.chunks_exact_mut(width)) {
        let mut last = None;
        for x in 0..width {
            if row[x].is_some() { last = Some(x); }
            nearest[x] = last;
        }
        last = None;
        for x in (0..width).rev() {
            if row[x].is_some() { last = Some(x); }
            if let Some(right) = last
                && nearest[x].is_none_or(|left| right - x < x - left)
            {
                nearest[x] = last;
            }
        }
    }
    let max_dist = (mm / step).powi(2);
    let mut envelope: Vec<(usize, f64, f64)> = Vec::with_capacity(height);
    let mut added = false;
    for x in 0..width {
        envelope.clear();
        for y in 0..height {
            let Some(sx) = horizontal[y * width + x] else { continue };
            let cost = (sx.abs_diff(x) as f64).powi(2);
            // Rows contribute parabolas whose lowest value gives the true
            // nearest pixel. Keep only those with a nonempty winning range.
            let start = loop {
                let Some(&(other, base, start)) = envelope.last() else { break f64::NEG_INFINITY };
                let delta = (y - other) as f64;
                let crossing = other as f64 + (delta * delta + cost - base) / (2.0 * delta);
                if crossing > start { break crossing; }
                envelope.pop();
            };
            envelope.push((y, cost, start));
        }
        if envelope.is_empty() { continue; }
        let mut at = 0;
        for y in 0..height {
            while envelope.get(at + 1).is_some_and(|entry| entry.2 <= y as f64) { at += 1; }
            let (sy, cost, _) = envelope[at];
            let i = y * width + x;
            if outside[i] && cost + (sy.abs_diff(y) as f64).powi(2) <= max_dist {
                let sx = horizontal[sy * width + x].expect("each envelope row has a seed");
                rgba[i] = raster[seed[sy * width + sx].expect("nearest site points at a seed")];
                added = true;
            }
        }
    }
    added.then_some(Ink { width, height, rgba, step, pad })
}

/// Padding surrounds the source, so one corner reaches all exterior
/// paper. Preserve enclosed white artwork and transparent holes.
fn exterior(seed: &[Option<usize>], width: usize, height: usize) -> Vec<bool> {
    let mut outside = vec![false; seed.len()];
    let mut stack = vec![0];
    outside[0] = true;
    while let Some(i) = stack.pop() {
        let x = i % width;
        let y = i / width;
        let sides = [
            (x > 0).then(|| i - 1),
            (x + 1 < width).then_some(i + 1),
            (y > 0).then(|| i - width),
            (y + 1 < height).then_some(i + width),
        ];
        for site in sides.into_iter().flatten() {
            if !outside[site] && seed[site].is_none() {
                outside[site] = true;
                stack.push(site);
            }
        }
    }
    outside
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expands_the_outside_and_keeps_enclosed_white_detail() {
        let sample = craft::trace::Raster::from_fn(16, 16, |x, y| {
            if (5..11).contains(&x) && (5..11).contains(&y) { [255; 4] }
            else if (2..14).contains(&x) && (2..14).contains(&y) { [231, 36, 54, 255] }
            else { [0; 4] }
        });
        let ink = expand(&sample, (16., 16.), 2.).unwrap();
        let at = |x, y| {
            let col = (x / ink.step) as usize + ink.pad;
            let row = (y / ink.step) as usize + ink.pad;
            ink.rgba[row * ink.width + col]
        };
        assert_eq!(at(1.5, 8.0), [231, 36, 54, 255]);
        assert_eq!(at(5.5, 8.0), [0; 4]);
    }
}

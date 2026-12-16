//! Image → cut lines: a picture traced to outlines with craft-trace, in
//! black and white (the dark parts are what gets cut around).

use std::sync::Arc;

use anyhow::{anyhow, Result};
use craft::trace::{self as ct, Mode, Raster, TraceParams};

use crate::doc::Contour;

/// The longest side a picture is traced at, px: enough detail for a blade,
/// and quick enough to retrace while a setting changes.
const MAX_SIDE: u32 = 900;

/// A picture, shared between undo snapshots; equal when it is the same one.
#[derive(Clone, Debug)]
pub struct Picture(pub Arc<Raster>);

impl PartialEq for Picture {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

/// What a traced shape was made from and how.
#[derive(Clone, Debug, PartialEq)]
pub struct TraceSpec {
    pub name: String,
    pub picture: Picture,
    /// Pixels darker than this (0–255) are cut around.
    pub threshold: u8,
    /// Specks smaller than this many pixels are dropped.
    pub noise: u32,
    /// 0 (follow every pixel) – 100 (smooth curves).
    pub smooth: f64,
    /// Swap dark and light: cut around the light parts instead.
    pub invert: bool,
}

impl TraceSpec {
    pub fn new(name: String, picture: Raster) -> TraceSpec {
        TraceSpec { name, picture: Picture(Arc::new(picture)), threshold: 128, noise: 25, smooth: 50.0, invert: false }
    }
}

/// Decodes a PNG, JPEG, GIF, WebP… and scales it down to [`MAX_SIDE`].
pub fn load(bytes: &[u8]) -> Result<Raster> {
    let r = Raster::decode_to_fit(bytes).map_err(|e| anyhow!("{e}"))?;
    Ok(shrink(&r))
}

/// Box-filtered downscale so the longest side is at most [`MAX_SIDE`];
/// transparent pixels count as white (paper).
pub fn shrink(r: &Raster) -> Raster {
    let side = r.width.max(r.height);
    let k = side.div_ceil(MAX_SIDE).max(1);
    let flat = |x: u32, y: u32| -> [f64; 3] {
        let p = r.pixel(x, y);
        let a = p[3] as f64 / 255.0;
        [0, 1, 2].map(|i| p[i] as f64 * a + 255.0 * (1.0 - a))
    };
    if k == 1 {
        return Raster::from_fn(r.width, r.height, |x, y| {
            let c = flat(x, y);
            [c[0] as u8, c[1] as u8, c[2] as u8, 255]
        });
    }
    let (w, h) = (r.width.div_ceil(k), r.height.div_ceil(k));
    Raster::from_fn(w, h, |x, y| {
        let (mut sum, mut n) = ([0.0f64; 3], 0.0f64);
        for yy in y * k..((y + 1) * k).min(r.height) {
            for xx in x * k..((x + 1) * k).min(r.width) {
                let c = flat(xx, yy);
                for i in 0..3 {
                    sum[i] += c[i];
                }
                n += 1.0;
            }
        }
        let c = sum.map(|v| (v / n.max(1.0)).round() as u8);
        [c[0], c[1], c[2], 255]
    })
}

/// The outlines of the dark parts, in pixels (y down).
pub fn outline(spec: &TraceSpec) -> Result<Vec<Contour>> {
    let src = &spec.picture.0;
    let inverted;
    let img: &Raster = if spec.invert {
        inverted = Raster::from_fn(src.width, src.height, |x, y| {
            let p = src.pixel(x, y);
            [255 - p[0], 255 - p[1], 255 - p[2], p[3]]
        });
        &inverted
    } else {
        src
    };
    let params = TraceParams {
        mode: Mode::BlackAndWhite,
        threshold: spec.threshold,
        noise: spec.noise,
        paths: 100.0 - spec.smooth.clamp(0.0, 100.0),
        ignore_white: true,
        fills: true,
        strokes: false,
        ..TraceParams::default()
    };
    let result = ct::trace(img, &params);
    let mut out = vec![];
    for p in result.paths.iter().filter(|p| luma(p.color) < 128.0) {
        out.extend(crate::ops::flatten_path(&p.path, 0.25));
    }
    if out.is_empty() {
        return Err(anyhow!("nothing dark enough to trace: try a higher threshold"));
    }
    Ok(out)
}

fn luma(c: [u8; 3]) -> f64 {
    0.299 * c[0] as f64 + 0.587 * c[1] as f64 + 0.114 * c[2] as f64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn traces_a_dark_square_with_a_hole() {
        // 100×100 white, a black 60×60 square with a 20×20 white hole
        let img = Raster::from_fn(100, 100, |x, y| {
            let sq = (20..80).contains(&x) && (20..80).contains(&y);
            let hole = (40..60).contains(&x) && (40..60).contains(&y);
            if sq && !hole { [0, 0, 0, 255] } else { [255, 255, 255, 255] }
        });
        let spec = TraceSpec::new("t".into(), img);
        let cs = outline(&spec).expect("trace");
        assert_eq!(cs.len(), 2, "outer edge and the hole: {}", cs.len());
        let b = crate::doc::bounds(&cs).unwrap();
        assert!((b.0.0 - 20.0).abs() < 1.0 && (b.1.0 - 80.0).abs() < 1.0, "{b:?}");
        assert!(cs.iter().all(|c| c.first() == c.last()));
        // inverted: the white parts — the page around and the hole
        let inv = TraceSpec { invert: true, ..spec };
        assert!(outline(&inv).is_ok());
    }

    #[test]
    fn big_pictures_shrink() {
        let img = Raster::from_fn(2000, 1000, |_, _| [255, 255, 255, 255]);
        let s = shrink(&img);
        assert!(s.width <= MAX_SIDE && s.height <= MAX_SIDE / 2 + 1, "{}x{}", s.width, s.height);
    }

    /// Text and traced shapes take the same road to the machine as SVGs:
    /// job::build (1 mm overlap on closed contours, mat bounds) and
    /// protocol::pack (every command through check_command).
    #[test]
    fn text_and_trace_go_through_the_same_checks() {
        use crate::doc::{Doc, Kind, Shape};
        use cameo5a::job::{self, Mat, Settings};
        let img = Raster::from_fn(100, 100, |x, y| {
            if (20..80).contains(&x) && (20..80).contains(&y) { [0, 0, 0, 255] } else { [255, 255, 255, 255] }
        });
        let spec = TraceSpec::new("t".into(), img);
        let mut d = Doc::default();
        let id = d.next_id();
        let mut sh = Shape::new(id, Kind::Trace(spec.clone()), outline(&spec).unwrap()).unwrap();
        (sh.x, sh.y) = (10.0, 10.0);
        d.add(sh);
        if !crate::text::families().is_empty() {
            let t = crate::text::TextSpec::new("Ab");
            let id = d.next_id();
            let mut sh = Shape::new(id, Kind::Text(t.clone()), crate::text::outline(&t).unwrap()).unwrap();
            (sh.x, sh.y) = (100.0, 100.0);
            d.add(sh);
        }
        let cs = d.cut_contours();
        assert!(cs.iter().all(|c| c.first() == c.last()), "all closed, so all get the overlap");
        let settings = |overlap| Settings { mat: Mat::M12x12, speed: 5, force: 10, accel: 3, offset: 18, depth: 1, overlap };
        let plain = job::build(&settings(0.0), &cs).unwrap();
        let lapped = job::build(&settings(1.0), &cs).unwrap();
        assert!(lapped.body.len() > plain.body.len(), "closed contours get the lead-in/out");
        cameo5a::protocol::pack(&lapped.body).expect("every command passes the allowlist");
        // off the mat is refused, as for SVGs
        let far: Vec<_> = cs.iter().map(|c| c.iter().map(|&(x, y)| (x + 400.0, y)).collect()).collect();
        assert!(job::build(&settings(1.0), &far).is_err());
    }
}

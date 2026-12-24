//! Trace image details or the outer silhouettes of separate objects with craft-trace.

use std::sync::{Arc, Mutex};

use anyhow::{Result, anyhow};
use craft::trace::{self as ct, Mode, Raster, TraceParams};

use crate::doc::Contour;

/// The longest side a picture is traced at, px: enough detail for a blade,
/// and quick enough to retrace while a setting changes.
const MAX_SIDE: u32 = 900;

/// The name of a trace made from the whole canvas rather than one picture.
pub const CANVAS: &str = "canvas";

/// A picture, shared between undo snapshots; equal when it is the same one.
#[derive(Clone, Debug)]
pub struct Picture(pub Arc<Raster>);

impl PartialEq for Picture {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum TraceMode {
    Lines,
    Silhouettes,
}

/// Physical clearance from the ink. Only the distance belongs to the
/// document. Share one derived outline across repaints and undo snapshots.
#[derive(Clone, Default, Debug)]
pub struct Padding {
    pub mm: f64,
    cache: Arc<Mutex<Option<Offset>>>,
}

#[derive(Debug)]
struct Offset {
    mode: TraceMode,
    mm: f64,
    source: Vec<Contour>,
    paths: Option<Vec<Contour>>,
}

impl PartialEq for Padding {
    fn eq(&self, other: &Self) -> bool {
        self.mm == other.mm
    }
}

impl Padding {
    /// Coordinates are scaled to mm but still local. Moving, rotating and
    /// flipping the trace can reuse the same (expensive) planar offset.
    pub fn paths(&self, source: Vec<Contour>, mode: TraceMode) -> Option<Vec<Contour>> {
        let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(hit) = cache.as_ref()
            && hit.mm == self.mm && hit.mode == mode && hit.source == source
        {
            return hit.paths.clone();
        }
        let paths = crate::ops::pad_trace(&source, self.mm, mode == TraceMode::Silhouettes);
        *cache = Some(Offset { mm: self.mm, mode, source, paths: paths.clone() });
        paths
    }
}

/// What a traced shape was made from and how.
#[derive(Clone, Debug, PartialEq)]
pub struct TraceSpec {
    pub name: String,
    pub picture: Picture,
    pub mode: TraceMode,
    pub padding: Padding,
    /// Per-pixel distance from the background, shared across edits and undo.
    pub(crate) contrast: Arc<[u8]>,
    pub min_contrast: u8,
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
    pub fn new(name: String, raw: &Raster, mode: TraceMode) -> Self {
        let (flat, alpha) = shrink(raw);
        let (contrast, min_contrast) = separation(&flat, alpha);
        Self {
            name,
            picture: Picture(Arc::new(flat)),
            mode,
            padding: Padding::default(),
            contrast: contrast.into(),
            min_contrast,
            threshold: 128,
            noise: 25,
            smooth: 50.0,
            invert: false,
        }
    }

    /// The whole canvas, drawn on white paper, and how far each of its
    /// pixels stands out from the background.
    pub fn canvas(colour: Raster, contrast: Vec<u8>) -> Self {
        Self {
            name: CANVAS.into(),
            picture: Picture(Arc::new(colour)),
            mode: TraceMode::Silhouettes,
            padding: Padding::default(),
            contrast: contrast.into(),
            min_contrast: MIN_CONTRAST,
            threshold: 128,
            noise: 25,
            smooth: 50.0,
            invert: false,
        }
    }

    pub fn copy_settings(&mut self, from: &TraceSpec) {
        self.mode = from.mode;
        self.padding.mm = from.padding.mm;
        self.min_contrast = from.min_contrast;
        self.threshold = from.threshold;
        self.noise = from.noise;
        self.smooth = from.smooth;
        self.invert = from.invert;
    }
}

/// How different from the background counts as artwork, unless it is translucent.
const MIN_CONTRAST: u8 = 24;

/// A picture as black ink whose opacity is its distance from its own
/// background, on one scale for every picture: `MIN_CONTRAST` is the edge.
pub fn contrast_mask(raw: &Raster) -> Raster {
    let (flat, alpha) = shrink(raw);
    let (contrast, min) = separation(&flat, alpha);
    let level = |c: u8| (c as u32 * MIN_CONTRAST as u32 / min as u32).min(255) as u8;
    Raster::from_fn(flat.width, flat.height, |x, y| [0, 0, 0, level(contrast[(y * flat.width + x) as usize])])
}

/// Estimate the background from the picture's perimeter. Use opacity for a
/// transparent background, including white artwork that disappears on paper.
/// On a solid background, any differing channel counts, even for pale colours.
fn separation(flat: &Raster, mut alpha: Vec<u8>) -> (Vec<u8>, u8) {
    let (w, h) = (flat.width as usize, flat.height as usize);
    let rim = (0..w).flat_map(|x| [x, (h - 1) * w + x]).chain((1..h.saturating_sub(1)).flat_map(|y| [y * w, y * w + w - 1]));
    let mut border: Vec<_> = rim
        .map(|i| {
            let rgb = &flat.rgba[i * 4..];
            [rgb[0], rgb[1], rgb[2], alpha[i]]
        })
        .collect();
    let mid = border.len() / 2;
    let mut median = |channel: usize| border.select_nth_unstable_by_key(mid, |p| p[channel]).1[channel];
    let base = median(3);
    if base < 128 {
        for a in &mut alpha {
            *a = a.saturating_sub(base);
        }
        let peak = alpha.iter().copied().max().unwrap_or(0);
        // A faint sticker can itself be translucent.
        if peak > 0 {
            return (alpha, (peak / 2).clamp(1, 96));
        }
    }
    let bg = [0, 1, 2].map(median);
    let contrast = flat.rgba.chunks_exact(4).map(|p| p[0].abs_diff(bg[0]).max(p[1].abs_diff(bg[1])).max(p[2].abs_diff(bg[2]))).collect();
    (contrast, MIN_CONTRAST)
}

/// Only background connected to a paper edge is outside. Fill holes and
/// nested islands, preserving open notches and the gaps between objects.
fn silhouettes(spec: &TraceSpec) -> Raster {
    let src = &spec.picture.0;
    let (w, h) = (src.width as usize, src.height as usize);
    let mut exterior = vec![false; w * h];
    let mut stack = Vec::new();
    let visit = |i: usize, exterior: &mut [bool], stack: &mut Vec<usize>| {
        if !exterior[i] && spec.contrast[i] < spec.min_contrast {
            exterior[i] = true;
            stack.push(i);
        }
    };
    for x in 0..w {
        visit(x, &mut exterior, &mut stack);
        visit((h - 1) * w + x, &mut exterior, &mut stack);
    }
    for y in 0..h {
        visit(y * w, &mut exterior, &mut stack);
        visit(y * w + w - 1, &mut exterior, &mut stack);
    }
    while let Some(i) = stack.pop() {
        if i % w > 0 {
            visit(i - 1, &mut exterior, &mut stack);
        }
        if i % w + 1 < w {
            visit(i + 1, &mut exterior, &mut stack);
        }
        if i >= w {
            visit(i - w, &mut exterior, &mut stack);
        }
        if i + w < exterior.len() {
            visit(i + w, &mut exterior, &mut stack);
        }
    }
    Raster::from_fn(src.width, src.height, |x, y| if exterior[y as usize * w + x as usize] { [255; 4] } else { [0, 0, 0, 255] })
}

/// Average the same source blocks for both modes. Lines keep their original
/// white-paper composite, while silhouettes can also use the original alpha.
fn shrink(r: &Raster) -> (Raster, Vec<u8>) {
    let k = r.width.max(r.height).div_ceil(MAX_SIDE).max(1);
    let (width, height) = (r.width.div_ceil(k), r.height.div_ceil(k));
    let len = (width * height) as usize;
    let mut rgba = Vec::with_capacity(len * 4);
    let mut alpha = Vec::with_capacity(len);
    for y in 0..height {
        for x in 0..width {
            let mut sum = [0.0; 3];
            let mut coverage = 0.0;
            let mut n = 0.0;
            for yy in y * k..((y + 1) * k).min(r.height) {
                for xx in x * k..((x + 1) * k).min(r.width) {
                    let p = r.pixel(xx, yy);
                    let a = p[3] as f64 / 255.0;
                    for i in 0..3 {
                        sum[i] += p[i] as f64 * a + 255.0 * (1.0 - a);
                    }
                    coverage += p[3] as f64;
                    n += 1.0;
                }
            }
            rgba.extend(sum.map(|c| (c / n) as u8));
            rgba.push(255);
            alpha.push((coverage / n) as u8);
        }
    }
    (Raster { width, height, rgba }, alpha)
}

/// Image details or exterior boundaries, in source pixels (y down).
pub fn outline(spec: &TraceSpec) -> Result<Vec<Contour>> {
    let src = &spec.picture.0;
    let processed;
    let outer = spec.mode == TraceMode::Silhouettes;
    let img = if outer {
        processed = silhouettes(spec);
        &processed
    } else if spec.invert {
        processed = Raster::from_fn(src.width, src.height, |x, y| {
            let p = src.pixel(x, y);
            [255 - p[0], 255 - p[1], 255 - p[2], p[3]]
        });
        &processed
    } else {
        src
    };
    let params = TraceParams {
        mode: Mode::BlackAndWhite,
        threshold: if outer { 128 } else { spec.threshold },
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
        let contours = crate::ops::flatten_path(&p.path, 0.25);
        if outer {
            // Each fitted component starts with its perimeter, followed by holes.
            out.extend(contours.into_iter().next());
        } else {
            out.extend(contours);
        }
    }
    if out.is_empty() {
        return Err(if outer {
            anyhow!("No silhouettes found. Try an image with a clear background or choose Image lines.")
        } else {
            anyhow!("No image lines found. Try Silhouettes or a darker image.")
        });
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
        let spec = TraceSpec::new("t".into(), &img, TraceMode::Lines);
        let cs = outline(&spec).expect("trace");
        assert_eq!(cs.len(), 2, "outer edge and the hole: {}", cs.len());
        let b = crate::doc::bounds(&cs).unwrap();
        assert!((b.0.0 - 20.0).abs() < 1.0 && (b.1.0 - 80.0).abs() < 1.0, "{b:?}");
        assert!(cs.iter().all(|c| c.first() == c.last()));
        // inverted: the white parts — the page around and the hole
        let inv = TraceSpec { invert: true, ..spec };
        assert!(outline(&inv).is_ok());
    }

    fn rectangle(x: f64, y: f64, w: f64, h: f64) -> Contour {
        vec![(x, y), (x + w, y), (x + w, y + h), (x, y + h), (x, y)]
    }

    #[test]
    fn padding_rounds_corners_shrinks_holes_and_unites_overlaps() {
        let rect = rectangle(0., 0., 20., 10.);
        let pad = |cs: &[Contour]| crate::ops::pad_trace(cs, 2., false).unwrap();
        let padded = pad(std::slice::from_ref(&rect));
        assert_eq!(padded.len(), 1);
        let area = padded[0].windows(2).map(|p| p[0].0 * p[1].1 - p[1].0 * p[0].1).sum::<f64>().abs() / 2.;
        assert!((area - (320. + 4. * std::f64::consts::PI)).abs() < 0.3, "{area}");
        let ring = pad(&[rect.clone(), rectangle(5., 2., 10., 6.)]);
        assert_eq!(ring.len(), 2);
        assert!(ring.iter().any(|c| crate::doc::bounds(std::slice::from_ref(c)) == Some(((7., 4.), (13., 6.)))));
        assert_eq!(pad(&[rect.clone(), rectangle(23., 0., 10., 8.)]).len(), 1);
        assert_eq!(pad(&[rect, rectangle(25., 0., 10., 8.)]).len(), 2);
    }

    #[test]
    fn padding_a_silhouette_never_adds_an_interior_cut_when_a_notch_closes() {
        let c = vec![(0., 0.), (20., 0.), (20., 9.), (15., 9.), (15., 5.), (5., 5.), (5., 15.),
                     (15., 15.), (15., 11.), (20., 11.), (20., 20.), (0., 20.), (0., 0.)];
        let pad = Padding { mm: 2., ..Padding::default() };
        assert_eq!(pad.paths(vec![c.clone()], TraceMode::Lines).unwrap().len(), 2);
        assert_eq!(pad.paths(vec![c], TraceMode::Silhouettes).unwrap().len(), 1);
    }

    #[test]
    fn padding_stays_in_mm_through_transforms_and_retracing() {
        use crate::doc::{Kind, Shape, bounds};
        let img = Raster::from_fn(30, 30, |_, _| [255; 4]);
        let mut spec = TraceSpec::new("label".into(), &img, TraceMode::Lines);
        let mut sh = Shape::new(1, Kind::Trace(spec.clone()), vec![rectangle(5., 5., 20., 10.)]).unwrap();
        assert_eq!(sh.cut_paths().unwrap(), sh.world());
        spec.padding.mm = 2.;
        sh.kind = Kind::Trace(spec.clone());
        assert_eq!(bounds(&sh.cut_paths().unwrap()), Some(((3., 3.), (27., 17.))));
        assert!(sh.hit((3., 10.), 0.1), "visible padding is selectable");
        sh.w *= 2.;
        sh.h *= 3.;
        sh.flip_x = true;
        sh.rot = 90.;
        sh.x = 50.;
        sh.y = 50.;
        let check = |sh: &Shape| {
            let ((x, y), (r, b)) = sh.world_bounds();
            let ((a, d), (e, f)) = bounds(&sh.cut_paths().unwrap()).unwrap();
            for margin in [x - a, y - d, e - r, f - b] {
                assert!((margin - 2.).abs() < 0.001, "{margin}");
            }
        };
        check(&sh);
        sh.retrace(spec, vec![rectangle(7., 4., 10., 12.)]);
        check(&sh);
    }

    fn silhouettes_of(image: &Raster) -> Vec<Contour> {
        let spec = TraceSpec::new("objects".into(), image, TraceMode::Silhouettes);
        let paths = outline(&spec).expect("find the objects");
        assert!(paths.iter().all(|c| c.len() > 3 && c.first() == c.last()));
        paths
    }

    #[test]
    fn six_flowers_keep_their_centres_and_stay_separate() {
        let image = Raster::from_fn(320, 220, |x, y| {
            let dx = (x % 105) as f64 - 52.;
            let dy = (y % 110) as f64 - 55.;
            let radius = dx.hypot(dy);
            if radius > 14. && radius < 35. + 7. * (6. * dy.atan2(dx)).cos() { [48, 72, 120, 255] } else { [255; 4] }
        });
        let mut spec = TraceSpec::new("flowers".into(), &image, TraceMode::Lines);
        assert_eq!(outline(&spec).unwrap().len(), 12);
        spec.mode = TraceMode::Silhouettes;
        let paths = outline(&spec).unwrap();
        assert_eq!(paths.len(), 6);
        assert_eq!(crate::ops::pad_trace(&paths, 2., true).unwrap().len(), 6);
        for c in paths {
            let ((x, y), (r, b)) = crate::doc::bounds(&[c]).unwrap();
            assert!((80.0..88.0).contains(&(r - x)) && (70.0..84.0).contains(&(b - y)));
        }
        spec.mode = TraceMode::Lines;
        assert_eq!(outline(&spec).unwrap().len(), 12);
    }

    #[test]
    fn silhouettes_ignore_nested_islands_but_keep_objects_in_open_notches() {
        let image = Raster::from_fn(180, 100, |x, y| {
            let u = (10..85).contains(&x) && (10..90).contains(&y) && (!(22..73).contains(&x) || y > 75);
            let ring = (100..170).contains(&x) && (10..90).contains(&y) && !((112..158).contains(&x) && (22..78).contains(&y));
            let dots = (40..60).contains(&y) && ((35..55).contains(&x) || (125..145).contains(&x));
            if u || ring || dots { [10, 20, 30, 255] } else { [247; 4] }
        });
        let shapes = silhouettes_of(&image);
        assert_eq!(shapes.len(), 3);
        // The U and its separate inset dot both survive. The ring keeps only its outside.
        let mut xs: Vec<_> = shapes.into_iter().map(|c| crate::doc::bounds(&[c]).unwrap().0.0.round() as i32).collect();
        xs.sort();
        assert_eq!(xs, [10, 35, 100]);
    }

    #[test]
    fn silhouettes_use_alpha_for_white_art_and_ignore_invisible_rgb() {
        let image = Raster::from_fn(1800, 540, |x, y| {
            if (140..420).contains(&x) && (70..500).contains(&y) {
                [255; 4]
            } else if (820..1500).contains(&x) && (50..470).contains(&y) {
                [250, 250, 100, 180]
            } else {
                [0, 0, 0, 0]
            }
        });
        let spec = TraceSpec::new("white".into(), &image, TraceMode::Silhouettes);
        assert_eq!(spec.picture.0.width, 900);
        let cs = outline(&spec).unwrap();
        assert_eq!(cs.len(), 2);
        let (a, b) = crate::doc::bounds(&cs).unwrap();
        assert!((a.0 - 70.).abs() < 1. && (b.0 - 750.).abs() < 1.);
    }

    #[test]
    fn silhouettes_find_light_colours_on_paper_and_on_dark_backgrounds() {
        for background in [[255; 4], [20, 24, 45, 255]] {
            let image = Raster::from_fn(200, 120, |x, y| {
                if (10..60).contains(&x) && (20..80).contains(&y) {
                    [255, 245, 140, 255]
                } else if (95..196).contains(&x) && (40..90).contains(&y) {
                    [245, 180, 230, 255]
                } else if x == 75 && y == 95 {
                    [155, 40, 112, 255]
                } else {
                    background
                }
            });
            assert_eq!(silhouettes_of(&image).len(), 2);
        }
    }

    #[test]
    fn uniform_images_never_cut_a_page_frame() {
        for pixel in [[255; 4], [0, 0, 0, 0], [15, 20, 10, 96], [10, 10, 10, 160], [5, 5, 10, 255]] {
            let image = Raster::from_fn(65, 33, |_, _| pixel);
            let spec = TraceSpec::new("blank".into(), &image, TraceMode::Silhouettes);
            assert!(outline(&spec).is_err());
        }
    }

    #[test]
    fn big_pictures_shrink() {
        let img = Raster::from_fn(2000, 1000, |_, _| [255, 255, 255, 255]);
        let (s, _) = shrink(&img);
        assert!(s.width <= MAX_SIDE && s.height <= MAX_SIDE / 2 + 1, "{}x{}", s.width, s.height);
    }

    /// Text and traced shapes take the same road to the machine as SVGs:
    /// job::build (1 mm overlap on closed contours, mat bounds) and
    /// protocol::pack (every command through check_command).
    #[test]
    fn text_and_trace_go_through_the_same_checks() {
        use crate::doc::{Doc, Kind, Shape};
        use cameo5a::job::{self, Mat, Settings};
        let img =
            Raster::from_fn(100, 100, |x, y| if (20..80).contains(&x) && (20..80).contains(&y) { [0, 0, 0, 255] } else { [255, 255, 255, 255] });
        let spec = TraceSpec::new("t".into(), &img, TraceMode::Lines);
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

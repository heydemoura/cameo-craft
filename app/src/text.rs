//! Text → cut outlines: the installed fonts (craft-font-catalog), shaped with
//! HarfRust (kerning, ligatures) and flattened to contours in millimetres.

use std::sync::Arc;

use anyhow::{anyhow, ensure, Context, Result};
use cameo5a::job::Contour;
use craft::font_catalog::{Catalog, FontOutline, Generic};
use craft::geom::{flatten, Affine, PathEl};
use harfrust::{FontRef, ShapeOptions, ShaperData, UnicodeBuffer};

/// Flattening tolerance, mm.
const TOL: f64 = 0.02;

/// What a text shape says and how it's set.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct TextSpec {
    pub text: String,
    pub family: String,
    pub style: String,
    /// Em size in mm (the font size).
    pub size_mm: f64,
    /// Extra space between letters, mm.
    pub spacing_mm: f64,
    /// Line distance as a multiple of the size.
    pub line: f64,
    /// Signed arc sweep in degrees. Stored separately in Source::CurvedText
    /// to preserve the positional layout of straight text in v1 projects.
    #[serde(skip)]
    pub curve: f64,
    #[serde(skip)]
    pub(crate) path: Option<crate::text_path::Fit>,
}

impl TextSpec {
    pub fn new(text: &str) -> TextSpec {
        let family = default_family();
        let style = regular_of(&styles(&family));
        TextSpec {
            text: text.into(),
            family,
            style,
            size_mm: 20.0,
            spacing_mm: 0.0,
            line: 1.2,
            curve: 0.0,
            path: None,
        }
    }
}

fn catalog() -> &'static Arc<Catalog> {
    Catalog::global()
}

/// Starts the font scan so the first text doesn't wait for it.
pub fn warm_up() {
    catalog().scan_in_background();
}

pub fn families() -> Arc<[String]> {
    catalog().families()
}

pub fn styles(family: &str) -> Vec<String> {
    let mut v: Vec<String> = catalog().styles(family).into_iter().map(|f| f.style).collect();
    v.dedup();
    v
}

/// The upright, normal-weight style among `names` ("Regular", "Book", …).
pub fn regular_of(names: &[String]) -> String {
    ["Regular", "Book", "Normal", "Roman", "Medium"]
        .iter()
        .find_map(|r| names.iter().find(|n| n.eq_ignore_ascii_case(r)))
        .or(names.first())
        .cloned()
        .unwrap_or_else(|| "Regular".into())
}

pub fn default_family() -> String {
    #[cfg(target_arch = "wasm32")]
    return crate::sys::fonts::FIRST.into();
    #[cfg(not(target_arch = "wasm32"))]
    let c = catalog();
    #[cfg(not(target_arch = "wasm32"))]
    c.generic_family(Generic::SansSerif)
        .or_else(|| c.families().first().cloned())
        .unwrap_or_else(|| "Sans".into())
}

/// Rotate a shaped cluster rigidly, positioning its midpoint on the arc.
/// The inner edge runs along the baseline for an arch, or along the
/// ascender line for a bowl. This leaves room for upright letterforms.
fn on_arc(width: f64, midpoint: f64, baseline: f64, sweep: f64) -> Affine {
    if sweep.abs() < 1e-12 {
        return Affine::IDENTITY;
    }
    let radius = width / sweep;
    let angle = (midpoint - width / 2.0) / radius;
    let anchor = if sweep > 0.0 { baseline } else { 0.0 };
    let x = width / 2.0 + radius * angle.sin();
    let y = anchor + radius * (1.0 - angle.cos());
    Affine::translate((x, y)) * Affine::rotate(angle) * Affine::translate((-midpoint, -anchor))
}

/// The outline of `spec` in mm, y down, the first baseline at the font's ascent.
pub fn outline(spec: &TextSpec) -> Result<Vec<Contour>> {
    layout(spec).map(|(paths, _)| paths)
}

pub(crate) fn font_warning(spec: &TextSpec) -> Option<String> {
    use craft::font_catalog::Match;
    match catalog().resolve(&spec.family, &spec.style) {
        Some((_, Match::Exact)) => None,
        Some((face, _)) => Some(format!("{} {} is unavailable. Edits use {}.", spec.family, spec.style, face.style)),
        None => Some(format!("{} is unavailable. Edits use {}.", spec.family, default_family())),
    }
}

pub(crate) fn layout(spec: &TextSpec) -> Result<(Vec<Contour>, f64)> {
    ensure!(spec.curve.abs() <= 360., "Curve must be between −360° and 360°.");
    let sweep = spec.curve.to_radians();
    ensure!(sweep == 0.0 || !spec.text.contains(['\n', '\r']), "Curve needs a single line of text.");
    ensure!(spec.path.is_none() || (sweep == 0.0 && !spec.text.contains(['\n', '\r'])), "A guide needs a single line of text.");
    let track = spec.path.as_ref().and_then(|fit| fit.track());
    ensure!(spec.path.is_none() || track.is_some(), "Choose a guide with a visible path.");
    let clustered = sweep != 0.0 || track.is_some();
    let c = catalog();
    let (face, _) = c
        .resolve(&spec.family, &spec.style)
        .or_else(|| c.resolve(&default_family(), "Regular"))
        .ok_or_else(|| anyhow!("no fonts installed"))?;
    let data = c.load(&face).with_context(|| format!("loading {}", face.family))?;
    let glyphs = FontOutline::new(&data, &face.variations).map_err(|e| anyhow!("{e}"))?;
    let font = FontRef::from_index(&data.bytes, data.index).map_err(|e| anyhow!("{e}"))?;
    let shaper_data = ShaperData::new(&font);
    let shaper = shaper_data.shaper(&font).build();

    let m = glyphs.metrics();
    let s = spec.size_mm / m.units_per_em.max(1) as f64;
    let mut out = vec![];
    let mut advance_mm = 0.0;
    for (i, line) in spec.text.lines().enumerate() {
        let base = m.ascent as f64 * s + i as f64 * spec.line * spec.size_mm;
        let mut buf = UnicodeBuffer::new();
        buf.push_str(line);
        buf.guess_segment_properties();
        let shaped = shaper.shape(buf, ShapeOptions::new());
        let positions = shaped.glyph_positions();
        let advance = |p: &harfrust::GlyphPosition| p.x_advance as f64 * s;
        // Keep marks attached and ligatures whole. Curve spacing goes
        // between clusters, with no extra spacing at the end of the line.
        let clusters = shaped.glyph_infos().chunk_by(|a, b| a.cluster == b.cluster);
        let width = if clustered {
            let gaps = clusters.clone().count().saturating_sub(1);
            let w = positions.iter().map(advance).sum::<f64>() + gaps as f64 * spec.spacing_mm;
            ensure!(w > 0.0 && w.is_finite(), "Increase letter spacing to fit this text.");
            w
        } else {
            0.0
        };
        advance_mm = width;
        let mut pen = 0.0;
        let mut start = 0;
        for cluster in clusters {
            let group = &positions[start..start + cluster.len()];
            start += cluster.len();
            let midpoint = pen + group.iter().map(advance).sum::<f64>() / 2.0;
            let placement = if let (Some(fit), Some(track)) = (&spec.path, &track) {
                let ((x, y), (tx, ty)) = track.at(fit.start_mm + midpoint);
                let offset = if fit.below { fit.offset_mm + base } else { -fit.offset_mm };
                Affine::translate((x - ty * offset, y + tx * offset))
                    * Affine::rotate(ty.atan2(tx)) * Affine::translate((-midpoint, -base))
            } else if sweep != 0.0 {
                on_arc(width, midpoint, base, sweep)
            } else {
                Affine::IDENTITY
            };
            for (info, pos) in cluster.iter().zip(group) {
                let x = pen + pos.x_offset as f64 * s;
                let y = base - pos.y_offset as f64 * s;
                if let Ok(path) = glyphs.outline(info.glyph_id) {
                    // font units, y up → mm, y down
                    let t = Affine::new([s, 0.0, 0.0, -s, x, y]);
                    push_flat(&mut out, placement * t * path);
                }
                // Preserve v1's per-glyph spacing for straight text.
                pen += advance(pos) + if clustered { 0.0 } else { spec.spacing_mm };
            }
            if clustered {
                pen += spec.spacing_mm;
            }
        }
    }
    if out.is_empty() {
        return Err(anyhow!("nothing to cut in that text"));
    }
    Ok((out, advance_mm))
}

fn push_flat(out: &mut Vec<Contour>, path: craft::geom::BezPath) {
    let mut cur: Contour = vec![];
    flatten(path, TOL, |el| match el {
        PathEl::MoveTo(q) => {
            if cur.len() >= 2 {
                out.push(std::mem::take(&mut cur));
            }
            cur = vec![(q.x, q.y)];
        }
        PathEl::LineTo(q) => cur.push((q.x, q.y)),
        PathEl::ClosePath => {
            if let Some(&f) = cur.first().filter(|f| cur.last() != Some(f)) {
                cur.push(f);
            }
            if cur.len() >= 3 {
                out.push(std::mem::take(&mut cur));
            }
            cur.clear();
        }
        _ => {}
    });
    if cur.len() >= 2 {
        out.push(cur);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opposite_sweeps_keep_the_centre_upright_and_turn_each_end() {
        use craft::geom::Point;
        use std::f64::consts::PI;

        for sign in [-1.0, 1.0] {
            let map = |x| on_arc(100., x, 15., sign * PI);
            let anchor = if sign > 0.0 { 15.0 } else { 0.0 };
            let middle = map(50.) * Point::new(50., anchor);
            assert_eq!(middle, Point::new(50., anchor));
            let left = map(0.) * Point::new(0., anchor);
            let right = map(100.) * Point::new(100., anchor);
            assert!((left.y - right.y).abs() < 1e-8);
            assert!(((left.y - middle.y) * sign - 100. / PI).abs() < 1e-8);
            assert!((right.x - left.x - 200. / PI).abs() < 1e-8);
            let top = map(0.) * Point::new(0., anchor - 10.);
            assert!((top.y - left.y).abs() < 1e-8);
            assert!((top.x - left.x + 10. * sign).abs() < 1e-8);
        }
    }

    #[test]
    fn curved_text_has_closed_cut_paths_and_resets_exactly() {
        if families().is_empty() {
            return;
        }
        let mut spec = TextSpec::new("Café 123");
        spec.spacing_mm = 1.5;
        let straight = outline(&spec).unwrap();
        for angle in [-360., -120., 120., 360.] {
            spec.curve = angle;
            let curved = outline(&spec).unwrap();
            assert_ne!(curved, straight);
            assert_eq!(curved.len(), straight.len());
            assert!(curved.iter().all(|c| c.first() == c.last()));
            assert!(curved.iter().flatten().all(|p| p.0.is_finite() && p.1.is_finite()));
        }
        spec.curve = 0.;
        assert_eq!(outline(&spec).unwrap(), straight);
        spec.curve = 120.;
        spec.spacing_mm = -500.;
        assert!(outline(&spec).is_err());
        spec.spacing_mm = 1.;
        spec.text.push_str("\n123");
        assert!(outline(&spec).is_err());
    }

    #[test]
    fn regular_style_is_picked() {
        let v = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(regular_of(&v(&["Bold", "Book", "Oblique"])), "Book");
        assert_eq!(regular_of(&v(&["Bold", "Regular"])), "Regular");
        assert_eq!(regular_of(&v(&["Light"])), "Light");
        assert_eq!(regular_of(&[]), "Regular");
    }

    #[test]
    fn text_outlines_in_mm() {
        // needs an installed font; skip quietly on a bare machine
        if families().is_empty() {
            return;
        }
        let spec = TextSpec::new("Hi");
        let cs = outline(&spec).expect("outline");
        assert!(cs.len() >= 2, "H and i give several contours");
        let b = crate::doc::bounds(&cs).unwrap();
        let (w, h) = (b.1.0 - b.0.0, b.1.1 - b.0.1);
        assert!(h > 10.0 && h < 25.0, "20 mm text is roughly cap-height tall: {h}");
        assert!(w > 8.0 && w < 40.0, "{w}");
        assert!(cs.iter().all(|c| c.first() == c.last()), "glyph contours are closed");
    }
}

//! Text → cut outlines: the installed fonts (craft-font-catalog), shaped with
//! HarfRust (kerning, ligatures) and flattened to contours in millimetres.

use std::sync::Arc;

use anyhow::{anyhow, Context, Result};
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
    let c = catalog();
    c.generic_family(Generic::SansSerif)
        .or_else(|| c.families().first().cloned())
        .unwrap_or_else(|| "Sans".into())
}

/// The outline of `spec` in mm, y down, the first baseline at the font's ascent.
pub fn outline(spec: &TextSpec) -> Result<Vec<Contour>> {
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
    for (i, line) in spec.text.lines().enumerate() {
        let base = m.ascent as f64 * s + i as f64 * spec.line * spec.size_mm;
        let mut buf = UnicodeBuffer::new();
        buf.push_str(line);
        buf.guess_segment_properties();
        let shaped = shaper.shape(buf, ShapeOptions::new());
        let mut pen = 0.0;
        for (info, pos) in shaped.glyph_infos().iter().zip(shaped.glyph_positions()) {
            let x = pen + pos.x_offset as f64 * s;
            let y = base - pos.y_offset as f64 * s;
            if let Ok(path) = glyphs.outline(info.glyph_id) {
                // font units, y up → mm, y down
                let t = Affine::new([s, 0.0, 0.0, -s, x, y]);
                push_flat(&mut out, t * path);
            }
            pen += pos.x_advance as f64 * s + spec.spacing_mm;
        }
    }
    if out.is_empty() {
        return Err(anyhow!("nothing to cut in that text"));
    }
    Ok(out)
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

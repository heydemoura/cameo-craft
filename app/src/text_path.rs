//! Place shaped text clusters on a guide measured in page millimetres.

use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};

use crate::doc::{Contour, Doc, Kind, Pt, Shape};
use crate::text::TextSpec;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Fit {
    pub guide: Option<u64>,
    pub contour: usize,
    pub points: Contour,
    pub start_mm: f64,
    pub offset_mm: f64,
    pub reversed: bool,
    pub below: bool,
    pub advance_mm: f64,
}

struct Segment {
    from: Pt,
    direction: Pt,
    start: f64,
    length: f64,
}

pub(crate) struct Track {
    segments: Vec<Segment>,
    pub length: f64,
}

impl Track {
    pub fn new(points: &[Pt], reversed: bool) -> Option<Self> {
        let mut length = 0.0;
        let mut segments = Vec::with_capacity(points.len().saturating_sub(1));
        let mut add = |from: Pt, to: Pt| {
            let (dx, dy) = (to.0 - from.0, to.1 - from.1);
            let step = dx.hypot(dy);
            if step > 1e-7 && step.is_finite() {
                segments.push(Segment { from, direction: (dx / step, dy / step), start: length, length: step });
                length += step;
            }
        };
        if reversed {
            for w in points.windows(2).rev() { add(w[1], w[0]); }
        } else {
            for w in points.windows(2) { add(w[0], w[1]); }
        }
        (!segments.is_empty()).then_some(Self { segments, length })
    }

    // Extend the end tangents for overflow so the whole label remains visible.
    pub fn at(&self, distance: f64) -> (Pt, Pt) {
        let i = self.segments.partition_point(|s| s.start + s.length <= distance);
        let s = &self.segments[i.min(self.segments.len() - 1)];
        let along = distance - s.start;
        ((s.from.0 + s.direction.0 * along, s.from.1 + s.direction.1 * along), s.direction)
    }

    pub fn nearest(&self, p: Pt) -> (f64, f64) {
        self.segments.iter().map(|s| {
            let (dx, dy) = (p.0 - s.from.0, p.1 - s.from.1);
            let along = (dx * s.direction.0 + dy * s.direction.1).clamp(0.0, s.length);
            let error = (dx - along * s.direction.0).hypot(dy - along * s.direction.1);
            (s.start + along, error)
        }).min_by(|a, b| a.1.total_cmp(&b.1)).expect("track has a segment")
    }
}

impl Fit {
    pub fn track(&self) -> Option<Track> {
        Track::new(&self.points, self.reversed)
    }

    pub fn valid(&self) -> bool {
        self.guide.is_none_or(|id| id > 0 && id <= i64::MAX as u64)
            && self.points.iter().all(|&(x, y)| x.abs() <= 1e9 && y.abs() <= 1e9)
            && (0.0..=1e9).contains(&self.start_mm) && (0.0..=200.0).contains(&self.offset_mm)
            && (0.0..=1e9).contains(&self.advance_mm) && self.track().is_some()
    }

    pub fn overflow(&self) -> f64 {
        self.track().map_or(0.0, |track| (self.start_mm + self.advance_mm - track.length).max(0.0))
    }

    pub fn guide_points(&self, doc: &Doc) -> Option<Contour> {
        let id = self.guide?;
        let shape = doc.shapes.iter().find(|shape| shape.id == id && can_guide(shape))?;
        let points = shape.world().into_iter().nth(self.contour)?;
        Track::new(&points, false)?;
        Some(points)
    }
}

pub(crate) fn can_guide(shape: &Shape) -> bool {
    !matches!(shape.kind, Kind::Text(_) | Kind::Picture(_))
}

pub(crate) fn pick(doc: &Doc, at: Pt, tolerance: f64) -> Option<Fit> {
    doc.shapes.iter().rev().filter(|s| can_guide(s) && doc.in_scope(s) && !doc.hidden(s))
        .flat_map(|shape| shape.world().into_iter().enumerate().filter_map(move |(contour, points)| {
            let track = Track::new(&points, false)?;
            let (_, distance) = track.nearest(at);
            (distance <= tolerance).then_some((distance, Fit {
                guide: Some(shape.id), contour, points, start_mm: 0.0, offset_mm: 0.0,
                reversed: false, below: false, advance_mm: 0.0,
            }))
        })).min_by(|a, b| a.0.total_cmp(&b.0)).map(|(_, fit)| fit)
}

pub(crate) fn reshape(original: &Shape, mut spec: TextSpec) -> Result<Shape> {
    let (paths, advance_mm) = crate::text::layout(&spec)?;
    let mut shape = original.clone();
    if let Some(fit) = &mut spec.path {
        fit.advance_mm = advance_mm;
        shape.place_outline(paths);
    } else {
        shape.rebase(paths);
    }
    shape.kind = Kind::Text(spec);
    Ok(shape)
}

pub(crate) fn fit_text(doc: &mut Doc, id: u64, next: Fit) -> Result<()> {
    let shape = doc.shapes.iter().find(|s| s.id == id).ok_or_else(|| anyhow::anyhow!("Select a text object."))?;
    let Kind::Text(mut spec) = shape.kind.clone() else { anyhow::bail!("Select a text object.") };
    ensure!(!spec.text.contains(['\r', '\n']), "Fitting text to a path needs a single line.");
    spec.curve = 0.0;
    spec.path = Some(next);
    let edited = reshape(shape, spec)?;
    doc.checkpoint();
    if let Some(shape) = doc.shapes.iter_mut().find(|s| s.id == id) {
        *shape = edited;
    }
    Ok(())
}

/// A guide edit and its dependent outlines share the guide's undo step.
/// Saved outlines are kept when a guide disappears or its font is unavailable.
pub(crate) fn refresh(doc: &mut Doc) -> Option<u64> {
    let mut missing = None;
    let mut updated = Vec::new();
    for (i, shape) in doc.shapes.iter().enumerate() {
        let Kind::Text(spec) = &shape.kind else { continue };
        let Some(fit) = spec.path.as_ref().filter(|fit| fit.guide.is_some()) else { continue };
        let Some(points) = fit.guide_points(doc) else {
            missing.get_or_insert(shape.id);
            continue;
        };
        if points != fit.points && crate::text::font_warning(spec).is_none() {
            let mut spec = spec.clone();
            if let Some(fit) = &mut spec.path {
                fit.points = points;
                if let Some(track) = fit.track() {
                    fit.start_mm = fit.start_mm.min(track.length);
                }
            }
            if let Ok(shape) = reshape(shape, spec) {
                updated.push((i, shape));
            }
        }
    }
    for (i, shape) in updated {
        doc.shapes[i] = shape;
    }
    missing
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Studio, paper::Paper, project, regmarks::RegMarks};

    #[test]
    fn custom_guide_retains_edited_words_reversed_placement_and_lettering_on_deletion() {
        let points = vec![(15.0, 60.0), (50.0, 35.0), (85.0, 35.0), (125.0, 58.0)];
        let guide = Shape::new(1, Kind::Path("Label guide".into()), vec![points.clone()]).unwrap();
        let mut spec = TextSpec::new("Sample");
        spec.size_mm = 8.0;
        let label = Shape::new(2, Kind::Text(spec.clone()), crate::text::outline(&spec).unwrap()).unwrap();
        let mut doc = Doc::from_shapes(vec![guide, label]);
        let forward = pick(&doc, (60.0, 35.0), 0.1).unwrap();
        let track = forward.track().unwrap();
        assert_eq!(track.at(0.0).0, points[0]);
        fit_text(&mut doc, 2, forward).unwrap();
        let initial = doc.shapes[1].base.clone();

        let Kind::Text(mut spec) = doc.shapes[1].kind.clone() else { panic!("text disappeared") };
        let fit = spec.path.as_mut().unwrap();
        fit.reversed = true;
        fit.start_mm = 12.5;
        fit.offset_mm = 2.0;
        spec.text = "Vinyl label".into();
        doc.shapes[1] = reshape(&doc.shapes[1], spec).unwrap();
        assert_ne!(doc.shapes[1].base, initial);
        let original = doc.shapes[1].world();
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("label.cameo");
        project::write(&file, &doc, Paper::default(), RegMarks::default(), false).unwrap();
        assert_eq!(std::fs::read(&file).unwrap()[6], 5);
        let mut s = Studio::new();
        s.doc = project::read(&file).unwrap().0;
        assert_eq!(s.doc.shapes, doc.shapes);
        assert_eq!(s.doc.shapes[1].world(), original);

        s.doc.selected = vec![1];
        s.doc.delete_selected();
        s.update_text_guides(&craft::egui::Context::default());
        assert_eq!(s.text_paths.missing.take(), Some(2));
        assert_eq!(s.doc.shapes[0].world(), original);
        s.answer_missing_guide(2, true);
        let Kind::Text(spec) = &s.doc.shapes[0].kind else { panic!("text became outlines") };
        assert_eq!(spec.text, "Vinyl label");
        assert_eq!(spec.path.as_ref().unwrap().guide, None);
        assert_eq!(s.doc.shapes[0].world(), original);
        s.doc.undo();
        s.doc.undo();
        assert_eq!(s.doc.shapes, doc.shapes);
    }

    #[test]
    fn a_moved_guide_updates_its_label_and_copies_use_their_own_guide() {
        let guide = Shape::drawn(1, Kind::Line, 15., 30., 85., 40.);
        let spec = TextSpec::new("Test");
        let label = Shape::new(2, Kind::Text(spec.clone()), crate::text::outline(&spec).unwrap()).unwrap();
        let mut doc = Doc::from_shapes(vec![guide, label]);
        let fit = pick(&doc, (15., 30.), 0.1).unwrap();
        fit_text(&mut doc, 2, fit).unwrap();
        let original = doc.shapes[1].clone();

        doc.checkpoint();
        doc.shapes[0].x += 10.0;
        assert_eq!(refresh(&mut doc), None);
        assert!((doc.shapes[1].x - original.x - 10.0).abs() < 1e-6);
        doc.undo();
        assert_eq!(doc.shapes[1], original);

        doc.selected = vec![1, 2];
        doc.duplicate_selected();
        assert_eq!(refresh(&mut doc), None);
        let Kind::Text(copy) = &doc.shapes[3].kind else { panic!("expected text copy") };
        assert_eq!(copy.path.as_ref().unwrap().guide, Some(doc.shapes[2].id));
        assert!((doc.shapes[3].x - original.x - 5.0).abs() < 1e-6);

        let mut overlong = copy.clone();
        overlong.text = "A label much longer than this particular short guide".into();
        let overflow = reshape(&doc.shapes[3], overlong).unwrap();
        let Kind::Text(spec) = overflow.kind else { panic!("expected text on path") };
        assert!(spec.path.unwrap().overflow() > 0.);
        assert!(overflow.base.len() > original.base.len());
    }
}

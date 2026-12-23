//! A cut-only rhinestone template along the visible outlines of one object.

use crate::Studio;
use crate::doc::{Contour, Kind, Output, Pt, Shape};

pub(super) const DIAMETER: std::ops::RangeInclusive<f64> = 1.0..=10.0;
pub(super) const GAP: std::ops::RangeInclusive<f64> = 0.2..=20.0;
const LIMIT: usize = 2_000;

fn distance(a: Pt, b: Pt) -> f64 {
    (a.0 - b.0).hypot(a.1 - b.1)
}

// Walk the polyline once. Closed paths share the first and last hole.
// Open paths include both ends. Distribute spare length across all gaps.
fn sample(path: &[Pt], length: f64, intervals: usize, count: usize) -> Contour {
    let mut points = Vec::with_capacity(count);
    let mut start = 0.;
    for pair in path.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        let segment = distance(a, b);
        if segment == 0. {
            continue;
        }
        while points.len() < count {
            let at = length * (points.len() as f64 / intervals as f64);
            if at > start + segment {
                break;
            }
            let t = ((at - start) / segment).clamp(0., 1.);
            points.push((a.0 + t * (b.0 - a.0), a.1 + t * (b.1 - a.1)));
        }
        start += segment;
    }
    points
}

fn centres(paths: &[Contour], pitch: f64) -> Result<Contour, String> {
    let mut placed = Contour::new();
    let mut budget = LIMIT;
    for path in paths {
        let length: f64 = path.windows(2).map(|w| distance(w[0], w[1])).sum();
        if !length.is_finite() {
            return Err("Invalid outline coordinates.".into());
        }
        let open = usize::from(path.first() != path.last());
        let intervals = (length / pitch).floor() as usize;
        if intervals < 2 - open {
            continue;
        }
        budget = budget
            .checked_sub(intervals.saturating_add(open))
            .ok_or("Over 2,000 positions. Increase the gap or use a shorter outline.")?;

        // Chords are shorter than arcs. On a tight curve an extra fraction
        // of a millimetre per gap can save every second hole. Try up to two
        // coarser spacings and keep the densest collision-free result.
        let mut best = Contour::new();
        for n in (intervals.saturating_sub(2).max(2 - open)..=intervals).rev() {
            let mut row = Contour::new();
            for p in sample(path, length, n, n + open) {
                let clear = |q: &Pt| {
                    let (dx, dy) = (p.0 - q.0, p.1 - q.1);
                    dx * dx + dy * dy >= pitch * pitch - 1e-9
                };
                if placed.iter().chain(&row).all(clear) {
                    row.push(p);
                }
            }
            if row.len() > best.len() {
                best = row;
            }
            if best.len() >= n + open - 1 {
                break;
            }
        }
        placed.extend(best);
    }
    if placed.len() < 2 {
        return Err("Too little room for two holes. Reduce the diameter or gap.".into());
    }
    Ok(placed)
}

fn hole((x, y): Pt, radius: f64) -> Contour {
    let mut circle: Contour = (0..32)
        .map(|i| {
            let (sin, cos) = (std::f64::consts::TAU * i as f64 / 32.).sin_cos();
            (x + radius * cos, y + radius * sin)
        })
        .collect();
    circle.push(circle[0]);
    circle
}

impl Studio {
    pub(super) fn add_rhinestones(&mut self) -> Result<usize, String> {
        let diameter = self
            .stone_diameter
            .filter(|d| DIAMETER.contains(d))
            .ok_or("Use a hole diameter of 1–10 mm.")?;
        let gap = self
            .stone_gap
            .filter(|g| GAP.contains(g))
            .ok_or("Use a gap of 0.2–20 mm.")?;
        let Some(source) = self
            .doc
            .selection()
            .next()
            .filter(|s| self.doc.selected.len() == 1 && !matches!(s.kind, Kind::Picture(_)))
        else {
            return Err("Select one shape or trace a picture first.".into());
        };

        let points = centres(&source.world(), diameter + gap)?;
        let paths: Vec<_> = points.into_iter().map(|p| hole(p, diameter / 2.)).collect();
        let sheet = self.paper.area();
        if paths
            .iter()
            .flatten()
            .any(|&(x, y)| x < 0. || y < 0. || x > sheet.0 || y > sheet.1)
        {
            return Err("Holes leave the page. Move the shape or reduce the diameter.".into());
        }
        if let Some(reason) = self.path_problem(&paths) {
            return Err(reason);
        }
        self.marks.registration(sheet, self.machine().setup.mat)?;
        if let Some(guides) = self.page_guides()
            && paths.iter().any(|p| !guides.allows(p))
        {
            return Err("Move the holes inside the registration border and clear of hatched corners.".into());
        }

        let count = paths.len();
        let name = Kind::Path(format!("Rhinestones · {count}"));
        let mut template = Shape::new(self.doc.next_id(), name, paths).expect("at least two holes");
        template.line = None;
        self.doc.checkpoint();
        self.doc.selection_mut().next().unwrap().output = Output::Skip;
        self.doc.selected = vec![template.id];
        self.doc.insert_in_scope(self.doc.append_index(), template);
        Ok(count)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doc::Doc;
    use crate::{Job, print_sheet, project};

    #[test]
    fn open_ends_and_closed_seam_share_spare_length_without_duplicates() {
        let line = vec![(0., 0.), (2., 0.), (2., 0.), (10., 0.)];
        assert_eq!(centres(&[line], 4.).unwrap(), [(0., 0.), (5., 0.), (10., 0.)]);
        let rect = Shape::drawn(1, Kind::Rect, 20., 20., 8., 8.);
        let points = centres(&rect.world(), 4.).unwrap();
        assert_eq!(points.len(), 8);
        assert_eq!(points[0], (20., 20.));
        assert_eq!(points[7], (20., 24.));
    }

    #[test]
    fn tight_curves_preserve_even_spacing() {
        // Circumference just over 10 pitches, but 10 chords would be too short.
        let disc = Shape::drawn(1, Kind::Ellipse, 20., 20., 12.8, 12.8);
        let points = centres(&disc.world(), 4.).unwrap();
        assert_eq!(points.len(), 9);
        for j in 0..points.len() {
            let spacing = distance(points[j], points[(j + 1) % points.len()]);
            assert!((4.37..4.39).contains(&spacing));
        }
    }

    #[test]
    fn sharp_corners_crossings_and_nearby_outlines_keep_the_gap() {
        let mut star = Shape::drawn(1, Kind::Star(7), 25., 20., 80., 50.);
        star.rot = 38.;
        star.flip_x = true;
        let mut paths = star.world();
        paths.extend(star.world());
        paths.push(vec![(10., 36.), (104., 36.), (10., 37.)]);
        let points = centres(&paths, 4.).unwrap();
        assert!(points.len() > 50);
        for (i, &p) in points.iter().enumerate() {
            assert!(points[..i].iter().all(|&q| distance(p, q) >= 4. - 1e-8));
        }
    }

    fn design() -> Studio {
        let mut s = Studio::new();
        s.doc = Doc::from_shapes(vec![Shape::drawn(1, Kind::Rect, 30., 30., 20., 20.)]);
        s.doc.select_all();
        s
    }

    #[test]
    fn template_alone_cuts_and_source_prints_after_save_undo_and_redo() {
        let mut s = design();
        s.doc.shapes[0].rot = 30.;
        let before = s.doc.shapes.clone();
        let corner = before[0].world()[0][0];
        let pdf = |s: &Studio| print_sheet::sheet_pdf(&s.doc, &s.marks, 210., 297., false);
        let ink = pdf(&s);
        assert_eq!(s.add_rhinestones().unwrap(), 20);
        assert_eq!(s.doc.shapes[0].output, Output::Skip);
        assert_eq!(s.doc.selected, [2]);
        assert!(!s.doc.shapes[1].has_artwork());
        assert_eq!(pdf(&s), ink);
        let cuts = s.job_contours(Job::Design);
        assert_eq!(cuts.len(), 20);
        assert!(cuts.iter().all(|c| c.first() == c.last()));
        assert!(cuts[0].iter().all(|&p| (distance(p, corner) - 1.6).abs() < 1e-8));
        let file = tempfile::NamedTempFile::new().unwrap();
        project::write(file.path(), &s.doc, s.paper, s.marks, false).unwrap();
        assert_eq!(project::read(file.path()).unwrap().0.shapes, s.doc.shapes);
        s.doc.undo();
        assert_eq!(s.doc.shapes, before);
        assert_eq!(s.doc.selected, [1]);
        s.doc.redo();
        assert_eq!(s.job_contours(Job::Design), cuts);
    }

    #[test]
    fn too_many_or_invalid_holes_leave_no_partial_edit() {
        assert!(
            centres(&[vec![(0., 0.), (8000., 0.)]], 4.)
                .unwrap_err()
                .contains("2,000")
        );
        assert!(centres(&[vec![(0., 0.), (f64::NAN, 0.)]], 4.).is_err());
        assert!(centres(&[vec![(0., 0.), (1., 0.)]], 4.).is_err());
        let mut s = design();
        s.stone_diameter = Some(f64::NAN);
        assert!(s.add_rhinestones().is_err());
        s.stone_diameter = Some(3.);
        s.stone_gap = Some(0.);
        assert!(s.add_rhinestones().is_err());
        s.stone_gap = Some(1.);
        s.marks.enabled = true;
        assert!(s.add_rhinestones().unwrap_err().contains("registration"));
        s.marks.enabled = false;
        s.doc.shapes[0].x = 1.;
        assert!(s.add_rhinestones().unwrap_err().contains("page"));
        assert_eq!(s.doc.shapes.len(), 1);
        assert_eq!(s.doc.shapes[0].output, Output::Cut);
        assert_eq!(s.doc.selected, [1]);
        assert!(!s.doc.can_undo());
        assert_eq!(s.doc.next_id(), 2);
    }
}

//! Temporary samples live in the canvas until release. A finished stroke is a
//! normal path, so projects, printing and the blade all use the same geometry.
use crate::doc::{Contour, Doc, Kind, Pt, Shape, bounds};
use craft::behavior::{PointerButton, PointerEvent};
use craft::egui::Pos2;

pub(super) struct Stroke {
    points: Contour,
    released: bool,
}

impl Stroke {
    pub fn start(p: Pt) -> Self {
        Self {
            points: vec![p],
            released: false,
        }
    }

    // Consume all movement between repaints. A press or release can share
    // a frame with unrelated hover events, and Craft can report a release
    // one pass after delivering its samples.
    pub fn record(&mut self, events: &[PointerEvent], current: Pt, project: impl Fn(Pos2) -> Pt) {
        if self.released {
            return;
        }
        let from = events
            .iter()
            .position(|e| {
                matches!(
                    e,
                    PointerEvent::Pressed {
                        button: PointerButton::Primary,
                        ..
                    }
                )
            })
            .map_or(0, |index| index + 1);
        for event in &events[from..] {
            match event {
                PointerEvent::Moved { at, .. } => self.sample(project(*at)),
                PointerEvent::Released {
                    button: PointerButton::Primary,
                    pos,
                    ..
                } => {
                    self.sample(project(*pos));
                    self.released = true;
                    return;
                }
                _ => {}
            }
        }
        self.sample(current);
    }

    fn sample(&mut self, p: Pt) {
        // Repaints while stationary and grid snapping can repeat a position.
        if self.points.last() != Some(&p) {
            self.points.push(p);
        }
    }

    pub fn outline(&self, smoothing: f64, close: bool) -> Option<Contour> {
        let first = self.points[0];
        let returned = self.points.last() == Some(&first);
        let closed = close || returned;
        let points = &self.points[..self.points.len() - usize::from(returned)];
        if points.len() < 2 || (closed && points.len() < 3) {
            return None;
        }

        // Round each corner by cutting a fraction off the adjoining edges.
        // Open endpoints stay put. A closed stroke treats the seam like any
        // other corner. Keep the raw samples for zero smoothing.
        let fraction = smoothing.clamp(0., 100.) / 400.;
        let towards = |a: Pt, b: Pt| (a.0 + fraction * (b.0 - a.0), a.1 + fraction * (b.1 - a.1));
        let mut path = if fraction == 0. || points.len() == 2 {
            points.to_vec()
        } else {
            let mut out = Vec::with_capacity(2 * points.len() + 1);
            if !closed {
                out.push(first);
            }
            let mut round_edge = |a, b| {
                out.push(towards(a, b));
                out.push(towards(b, a));
            };
            for pair in points.windows(2) {
                round_edge(pair[0], pair[1]);
            }
            let last = *points.last().unwrap();
            if closed {
                round_edge(last, first);
            } else {
                out.push(last);
            }
            out
        };
        if closed {
            path.push(path[0]);
        }
        Some(path)
    }

    pub fn finish(&self, doc: &mut Doc, smoothing: f64, close: bool) -> bool {
        let Some(path) = self.outline(smoothing, close) else {
            return false;
        };
        let Some((a, b)) = bounds(std::slice::from_ref(&path)) else {
            return false;
        };
        // Apply the same accidental-drag threshold as the other drawing tools.
        if (b.0 - a.0).max(b.1 - a.1) <= 0.5 {
            return false;
        }
        let shape =
            Shape::new(doc.next_id(), Kind::Path("Freehand".into()), vec![path]).expect("a stroke with bounds has an outline");
        doc.add(shape);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_batched_drag_keeps_intermediate_points_but_neither_hover() {
        let at = |x| Pos2::new(x, 3.);
        let project = |p: Pos2| (p.x as f64, p.y as f64);
        let mut stroke = Stroke::start(project(at(0.)));
        let events = [
            PointerEvent::moved(at(-10.), None),
            PointerEvent::pressed(at(0.), 0., 1),
            PointerEvent::moved(at(2.), None),
            PointerEvent::moved(at(3.), None),
            PointerEvent::released(at(4.)),
            PointerEvent::moved(at(10.), None),
        ];
        stroke.record(&events, project(at(10.)), project);
        stroke.record(&events[5..], project(at(4.)), project);
        assert_eq!(stroke.outline(0., false).unwrap(), [(0., 3.), (2., 3.), (3., 3.), (4., 3.)]);
    }

    fn corner() -> Stroke {
        let mut stroke = Stroke::start((1., 2.));
        stroke.sample((1., 2.));
        stroke.sample((5., 2.));
        stroke.sample((5., 6.));
        stroke
    }

    #[test]
    fn raw_strokes_drop_duplicates_and_smoothing_preserves_open_endpoints() {
        let stroke = corner();
        assert_eq!(stroke.outline(0., false).unwrap(), [(1., 2.), (5., 2.), (5., 6.)]);
        let smooth = stroke.outline(100., false).unwrap();
        assert_eq!(smooth.first(), Some(&(1., 2.)));
        assert_eq!(smooth.last(), Some(&(5., 6.)));
        assert!(!smooth.contains(&(5., 2.)));
        assert!(smooth.contains(&(4., 2.)) && smooth.contains(&(5., 3.)));
    }

    #[test]
    fn closing_explicitly_or_returning_to_start_produces_one_seam() {
        let mut stroke = corner();
        let closed = stroke.outline(65., true).unwrap();
        assert_eq!(closed.first(), closed.last());
        assert!(closed.windows(2).all(|p| p[0] != p[1]));
        stroke.sample((1., 2.));
        assert_eq!(stroke.outline(65., false).unwrap(), closed);
    }

    #[test]
    fn preview_becomes_one_editable_cut_and_survives_a_project_round_trip() {
        let stroke = corner();
        let mut doc = Doc::default();
        let preview = stroke.outline(100., true).unwrap();
        assert!(stroke.finish(&mut doc, 100., true));
        assert_eq!(doc.selected, [1]);
        assert_eq!(doc.cut_contours(), [preview]);
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("stroke.cameo");
        crate::project::write(&file, &doc, Default::default(), Default::default(), false).unwrap();
        assert_eq!(crate::project::read(&file).unwrap().0.shapes, doc.shapes);
        doc.undo();
        assert!(doc.shapes.is_empty() && !doc.can_undo());
        doc.redo();
        doc.nudge((10., 20.));
        assert_eq!(doc.cut_contours()[0][0], (12., 22.));
    }

    #[test]
    fn dots_short_drags_and_two_point_loops_leave_history_intact() {
        let mut doc = Doc::default();
        let mut stroke = Stroke::start((0., 0.));
        assert!(!stroke.finish(&mut doc, 40., false));
        stroke.sample((0.1, 0.));
        assert!(!stroke.finish(&mut doc, 40., false));
        let mut line = Stroke::start((0., 0.));
        line.sample((10., 5.));
        assert!(!line.finish(&mut doc, 40., true));
        assert!(doc.shapes.is_empty() && !doc.can_undo());
        assert!(line.finish(&mut doc, 40., false));
        assert_eq!(doc.selected, [1]);
    }
}

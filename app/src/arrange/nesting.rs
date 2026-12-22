//! Nest whole objects in page coordinates. Work with the union of the visible
//! and cut bounds so a padded trace reserves space for its blade path too.

use crate::doc::{Doc, Pt, Shape, bounds};
use crate::regmarks::RegMarks;
use craft::behavior::kurbo::Rect;
use std::collections::HashMap;

#[derive(Clone, Copy)]
pub struct Nesting {
    pub gap: Option<f64>,
    pub margin: Option<f64>,
    pub turn: bool,
}

impl Default for Nesting {
    fn default() -> Self {
        Self {
            gap: Some(3.),
            margin: Some(5.),
            turn: false,
        }
    }
}

fn footprint(s: &Shape) -> Result<Rect, String> {
    let (a, b) = s.world_bounds();
    let mut rect = Rect::from_points(a, b);
    if s.padded()
        && let Some((a, b)) = bounds(&s.cut_paths()?)
    {
        rect = rect.union(Rect::from_points(a, b));
    }
    if !rect.is_finite() {
        return Err(format!("Check the size and position of {}.", s.name()));
    }
    Ok(rect)
}

const EPS: f64 = 1e-8;

/// At a given height, advance across the occupied intervals, sorted by
/// left edge. A lower row can only open up at the bottom of a blocker.
pub(crate) fn first_fit(page: Rect, blocked: &[Rect], w: f64, h: f64, budget: &mut usize) -> Result<Option<Rect>, String> {
    let mut y = page.y0;
    while y + h <= page.y1 + EPS {
        let mut x = page.x0;
        let mut next = f64::INFINITY;
        for b in blocked {
            *budget = budget
                .checked_sub(1)
                .ok_or("Too many obstacles to nest. Try a smaller selection.")?;
            if x + w <= b.x0 + EPS {
                break;
            }
            if x >= b.x1 - EPS || y >= b.y1 - EPS || y + h <= b.y0 + EPS {
                continue;
            }
            x = b.x1;
            next = next.min(b.y1);
            if x + w > page.x1 + EPS {
                break;
            }
        }
        if x + w <= page.x1 + EPS {
            return Ok(Some(Rect::new(x, y, x + w, y + h)));
        }
        y = next;
    }
    Ok(None)
}

impl Doc {
    pub fn nest(&mut self, sheet: Pt, mat: Pt, marks: RegMarks, options: Nesting) -> Result<usize, String> {
        let Some(gap) = options.gap.filter(|n| (0.1..=100.).contains(n)) else {
            return Err("Enter a gap from 0.1 to 100 mm.".into());
        };
        let Some(margin) = options.margin.filter(|n| (1.0..=100.).contains(n)) else {
            return Err("Enter a margin from 1 to 100 mm.".into());
        };
        let units = self.units();
        if units.len() < 2 {
            return Err("Select at least two objects to nest.".into());
        }
        let mut blocked = vec![];
        let mut page = Rect::from_points((0., 0.), sheet);
        if let Some(guides) = marks.guides(sheet) {
            marks.validate(sheet.0, sheet.1)?;
            let (a, b) = guides.border();
            page = Rect::from_points(a, b);
            for (a, b) in guides.hatched() {
                blocked.push(Rect::from_points(a, b).inflate(margin, margin));
            }
        }
        if self.selection().any(Shape::is_cut) {
            page = page.intersect(Rect::from_points((0., 0.), mat));
        }
        page = page.inflate(-margin, -margin);

        // Resolve membership once, including any unselected siblings in a group.
        let owner: HashMap<_, _> = units
            .iter()
            .enumerate()
            .flat_map(|(n, ids)| ids.iter().map(move |&id| (id, n)))
            .collect();
        let mut boxes = vec![None::<Rect>; units.len()];
        for s in &self.shapes {
            let r = footprint(s)?;
            if let Some(&i) = owner.get(&s.id) {
                boxes[i] = Some(boxes[i].map_or(r, |b| b.union(r)));
            } else {
                blocked.push(r.inflate(gap, gap));
            }
        }
        blocked.sort_by(|a, b| a.x0.total_cmp(&b.x0));

        // Large pieces first, keeping the stacking order as a stable tie-break.
        let mut pieces: Vec<_> = boxes.into_iter().enumerate().map(|(i, b)| (i, b.unwrap())).collect();
        pieces.sort_by(|a, b| b.1.area().total_cmp(&a.1.area()));
        let mut moves = vec![None; pieces.len()];
        let mut budget = 20_000_000; // limit interactive work for very fragmented sheets
        for (i, from) in pieces {
            let (w, h) = (from.width(), from.height());
            let mut best = first_fit(page, &blocked, w, h, &mut budget)?.map(|r| (r, false));
            if options.turn
                && (w - h).abs() > EPS
                && let Some(r) = first_fit(page, &blocked, h, w, &mut budget)?
                && best.is_none_or(|(b, _)| (r.y1, r.x0) < (b.y1, b.x0))
            {
                best = Some((r, true));
            }
            let Some((to, turn)) = best else {
                return Err("Could not fit all objects. Reduce the gap or margin, or try a larger sheet.".into());
            };
            let obstacle = to.inflate(gap, gap);
            let at = blocked.partition_point(|b| b.x0 < obstacle.x0);
            blocked.insert(at, obstacle);
            if turn || (to.x0 - from.x0).abs() > EPS || (to.y0 - from.y0).abs() > EPS {
                moves[i] = Some((from, to, turn));
            }
        }

        // Commit only after every unit fits. A quarter turn maps the old
        // bottom-left to the new top-left, including all the group's offsets.
        if moves.iter().all(Option::is_none) {
            return Ok(0);
        }
        self.checkpoint();
        for s in &mut self.shapes {
            let Some(&i) = owner.get(&s.id) else { continue };
            let Some((from, to, turn)) = moves[i] else { continue };
            if turn {
                let (x, y) = s.center();
                s.x = to.x0 + (from.y1 - y) - s.w / 2.;
                s.y = to.y0 + (x - from.x0) - s.h / 2.;
                s.rot = (s.rot + 90.).rem_euclid(360.);
            } else {
                s.x += to.x0 - from.x0;
                s.y += to.y0 - from.y0;
            }
        }
        Ok(units.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doc::Kind;
    use crate::trace::{TraceMode, TraceSpec};

    const A4: Pt = (210., 297.);

    fn objects(sizes: &[Pt]) -> Doc {
        let mut d = Doc::default();
        for &(w, h) in sizes {
            let id = d.next_id();
            d.shapes.push(Shape::drawn(id, Kind::Rect, 80., 120., w, h));
        }
        d.select_all();
        d
    }

    #[test]
    fn gap_applies_to_unselected_objects_and_each_new_neighbour() {
        let mut d = objects(&[(8., 6.), (15., 10.), (10., 10.)]);
        d.shapes[2].x = 5.;
        d.shapes[2].y = 5.;
        d.selected.pop();
        let before = d.shapes.clone();
        let options = Nesting {
            gap: Some(4.),
            ..Default::default()
        };
        let marks = RegMarks::default();
        assert_eq!(d.nest(A4, A4, marks, options), Ok(2));
        assert_eq!(d.shapes[2], before[2]);
        assert_eq!((d.shapes[1].x, d.shapes[1].y), (19., 5.));
        assert_eq!((d.shapes[0].x, d.shapes[0].y), (38., 5.));
        let after = d.shapes.clone();
        assert_eq!(d.nest(A4, A4, marks, options), Ok(0));
        assert_eq!(d.undo_depth(), 1);
        d.undo();
        assert_eq!(d.shapes, before);
        d.redo();
        assert_eq!(d.shapes, after);
    }

    #[test]
    fn quarter_turn_moves_group_as_one_and_preserves_flips() {
        let mut d = objects(&[(10., 10.), (10., 10.), (9., 9.)]);
        d.shapes[0].flip_y = true;
        d.shapes[1].y += 20.;
        d.selected.pop();
        assert!(d.group_selected());
        d.select_all();
        let sheet = (55., 20.);
        let options = Nesting {
            turn: true,
            ..Default::default()
        };
        assert_eq!(d.nest(sheet, A4, RegMarks::default(), options), Ok(2));
        assert_eq!(d.shapes[0].center(), (30., 10.));
        assert_eq!(d.shapes[1].center(), (10., 10.));
        assert_eq!(d.shapes[2].x, 38.);
        assert!(d.shapes[0].flip_y);
        assert_eq!(d.shapes[0].rot, 90.);
        assert_eq!(d.shapes[1].rot, 90.);
        assert_eq!(d.units().len(), 2);
    }

    #[test]
    fn invalid_input_or_no_room_leaves_the_entire_document_untouched() {
        let mut d = objects(&[(18., 18.), (16., 16.)]);
        let before = d.shapes.clone();
        let rev = d.revision;
        let settings = Nesting::default();
        let marks = RegMarks::default();
        let small = (30., 30.);
        assert!(d.nest(A4, small, marks, settings).is_err());
        assert!(d.nest(small, A4, marks, settings).is_err());
        assert!(d.nest(A4, A4, marks, Nesting { gap: None, ..settings }).is_err());
        let invalid = RegMarks {
            enabled: true,
            length_mm: 120.,
            ..marks
        };
        assert!(d.nest(A4, A4, invalid, settings).is_err());
        assert_eq!(d.shapes, before);
        assert_eq!(d.revision, rev);
        assert!(!d.can_undo());
    }

    #[test]
    fn rotated_padded_trace_stays_clear_of_neighbours_and_registration_corners() {
        let mut d = objects(&[(40., 25.), (20., 20.), (90., 45.)]);
        let image = craft::trace::Raster::from_fn(20, 20, |_, _| [0, 0, 0, 255]);
        let mut spec = TraceSpec::new("label".into(), &image, TraceMode::Lines);
        spec.padding.mm = 4.;
        d.shapes[0].kind = Kind::Trace(spec);
        d.shapes[0].rot = 34.;
        let marks = RegMarks {
            enabled: true,
            ..Default::default()
        };
        let guides = marks.guides(A4).unwrap();
        assert_eq!(d.nest(A4, A4, marks, Nesting::default()), Ok(3));
        assert!(d.cut_contours().iter().all(|p| guides.allows(p)));
        for (i, shape) in d.shapes.iter().enumerate() {
            let b = footprint(shape).unwrap().inflate(3. - EPS, 3. - EPS);
            for other in &d.shapes[..i] {
                assert_eq!(b.intersect(footprint(other).unwrap()).area(), 0.);
            }
        }
        assert_eq!(d.shapes[0].rot, 34.);
    }
}

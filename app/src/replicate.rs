//! Replicate: copies of the selection beside it (plain or mirrored), turned
//! copies around a centre, grids, and filling the page. Each copy of a group
//! is a new group; the copies end up selected, the originals stay.

use crate::doc::{Doc, Pt, Shape, rotate};

// The panel also builds the entire grid for a live preview. Bound both
// the number of new objects and the geometry cloned for dense traces.
const MAX_GRID_SHAPES: usize = 10_000;
const MAX_GRID_POINTS: usize = 1_000_000;

/// Which side of the selection a copy goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Side {
    Left,
    Right,
    Above,
    Below,
}

impl Doc {
    /// Copies of the selection, `count` of them in a row on `side`, `gap` mm
    /// apart; `mirror` flips each copy across the edge it sits on (so a
    /// mirrored copy to the right reads as a reflection). Returns how many.
    pub fn replicate_side(&mut self, side: Side, count: usize, gap: f64, mirror: bool) -> usize {
        let Some((lo, hi)) = self.selection_bounds() else { return 0 };
        if count == 0 || !self.laser.can_duplicate(&self.selected, count) {
            return 0;
        }
        let orig = self.copy_selection();
        let (w, h) = (hi.0 - lo.0, hi.1 - lo.1);
        let step = match side {
            Side::Right => (w + gap, 0.0),
            Side::Left => (-(w + gap), 0.0),
            Side::Below => (0.0, h + gap),
            Side::Above => (0.0, -(h + gap)),
        };
        let horizontal = matches!(side, Side::Left | Side::Right);
        self.checkpoint();
        let mut all = vec![];
        for k in 1..=count {
            let mut copies = self.fresh_copies(&orig);
            // odd copies are mirrored, so a row alternates like a reflection
            let flip = mirror && k % 2 == 1;
            for s in &mut copies {
                if flip {
                    mirror_in_box(s, (lo, hi), horizontal);
                }
                s.x += step.0 * k as f64;
                s.y += step.1 * k as f64;
            }
            all.extend(copies);
        }
        let n = all.len();
        self.laser.duplicate(&orig, &all);
        self.push_selected(all);
        n
    }

    /// `n` copies in all (the original counts as the first) turned evenly
    /// about `pivot`, each by 360/n more than the one before.
    pub fn replicate_around(&mut self, n: usize, pivot: Pt) -> usize {
        if n < 2 || self.selected.is_empty() || !self.laser.can_duplicate(&self.selected, n - 1) {
            return 0;
        }
        let orig = self.copy_selection();
        self.checkpoint();
        let mut all = vec![];
        for k in 1..n {
            let deg = 360.0 * k as f64 / n as f64;
            let mut copies = self.fresh_copies(&orig);
            for s in &mut copies {
                let c = rotate(s.center(), pivot, deg);
                (s.x, s.y) = (c.0 - s.w / 2.0, c.1 - s.h / 2.0);
                s.rot = (s.rot + deg).rem_euclid(360.0);
            }
            all.extend(copies);
        }
        let n = all.len();
        self.laser.duplicate(&orig, &all);
        self.push_selected(all);
        n
    }

    fn grid_fits_budget(&self, rows: usize, cols: usize) -> bool {
        let Some(cells) = rows.checked_mul(cols) else { return false };
        if cells < 2 || self.selected.is_empty() {
            return false;
        }
        let copies = cells - 1; // the first cell already exists
        if self.selected.len() > MAX_GRID_SHAPES / copies || !self.laser.can_duplicate(&self.selected, copies) {
            return false;
        }
        self.selection()
            .flat_map(|s| &s.base)
            .try_fold(MAX_GRID_POINTS / copies, |left, contour| left.checked_sub(contour.len()))
            .is_some()
    }

    /// A `rows` × `cols` grid with the original at the top-left, `gap` mm
    /// between cells.
    pub fn replicate_grid(&mut self, rows: usize, cols: usize, gap: Pt) -> usize {
        if !self.grid_fits_budget(rows, cols) {
            return 0;
        }
        let Some((lo, hi)) = self.selection_bounds() else { return 0 };
        let orig = self.copy_selection();
        let (w, h) = (hi.0 - lo.0, hi.1 - lo.1);
        self.checkpoint();
        let mut all = vec![];
        for r in 0..rows {
            for c in 0..cols {
                if r == 0 && c == 0 {
                    continue;
                }
                let mut copies = self.fresh_copies(&orig);
                for s in &mut copies {
                    s.x += c as f64 * (w + gap.0);
                    s.y += r as f64 * (h + gap.1);
                }
                all.extend(copies);
            }
        }
        let n = all.len();
        self.laser.duplicate(&orig, &all);
        self.push_selected(all);
        n
    }

    /// Fills `area` with as many copies as fit, `gap` mm apart, starting
    /// with the original moved to the area's top-left corner.
    pub fn fill_area(&mut self, area: (Pt, Pt), gap: f64) -> usize {
        let Some((lo, hi)) = self.selection_bounds() else { return 0 };
        let (w, h) = (hi.0 - lo.0, hi.1 - lo.1);
        let (aw, ah) = (area.1.0 - area.0.0, area.1.1 - area.0.1);
        if w <= 0.0 || h <= 0.0 || w > aw || h > ah {
            return 0;
        }
        let cols = ((aw + gap) / (w + gap)).floor().max(1.0) as usize;
        let rows = ((ah + gap) / (h + gap)).floor().max(1.0) as usize;
        if !self.grid_fits_budget(rows, cols) {
            return 0;
        }
        // move the original into the corner first, in the same undo step
        let d = (area.0.0 - lo.0, area.0.1 - lo.1);
        self.checkpoint();
        for s in self.selection_mut() {
            s.x += d.0;
            s.y += d.1;
        }
        let undo_len = self.undo_depth();
        let n = self.replicate_grid(rows, cols, (gap, gap));
        self.merge_undo_to(undo_len);
        n
    }
}

/// Mirrors `s` across the centre line of `bx` (the selection's box).
fn mirror_in_box(s: &mut Shape, bx: (Pt, Pt), horizontal: bool) {
    let mid = ((bx.0.0 + bx.1.0) / 2.0, (bx.0.1 + bx.1.1) / 2.0);
    let c = s.center();
    if horizontal {
        s.flip_x = !s.flip_x;
        s.x = 2.0 * mid.0 - c.0 - s.w / 2.0;
    } else {
        s.flip_y = !s.flip_y;
        s.y = 2.0 * mid.1 - c.1 - s.h / 2.0;
    }
    s.rot = -s.rot;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doc::Kind;

    fn one(x: f64, y: f64, w: f64, h: f64) -> Doc {
        let mut d = Doc::default();
        let id = d.next_id();
        d.shapes.push(Shape::drawn(id, Kind::Rect, x, y, w, h));
        d.selected = vec![id];
        d
    }

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-6
    }

    #[test]
    fn side_copies_sit_beside_with_the_gap() {
        let mut d = one(10.0, 10.0, 20.0, 10.0);
        assert_eq!(d.replicate_side(Side::Right, 2, 5.0, false), 2);
        let xs: Vec<f64> = d.shapes.iter().map(|s| s.x).collect();
        assert_eq!(xs, vec![10.0, 35.0, 60.0]);
        assert_eq!(d.selected.len(), 2, "the copies are selected");
        d.undo();
        assert_eq!(d.shapes.len(), 1, "one undo step");
        d.selected = vec![d.shapes[0].id];
        d.replicate_side(Side::Above, 1, 0.0, true);
        assert!(close(d.shapes[1].y, 0.0) && d.shapes[1].flip_y && !d.shapes[0].flip_y);
    }

    #[test]
    fn copies_of_a_group_form_new_groups() {
        let mut d = one(0.0, 0.0, 10.0, 10.0);
        let id = d.next_id();
        d.shapes.push(Shape::drawn(id, Kind::Rect, 12.0, 0.0, 10.0, 10.0));
        d.select_all();
        d.group_selected();
        d.replicate_side(Side::Below, 2, 1.0, false);
        let groups: std::collections::HashSet<u64> = d.shapes.iter().map(|s| s.group[0]).collect();
        assert_eq!(groups.len(), 3);
        assert_eq!(d.units().len(), 2, "the two copied groups are selected");
    }

    #[test]
    fn copies_around_a_centre() {
        let mut d = one(-5.0, -25.0, 10.0, 10.0); // centred at (0, -20)
        assert_eq!(d.replicate_around(4, (0.0, 0.0)), 3);
        let c: Vec<Pt> = d.shapes.iter().map(|s| s.center()).collect();
        assert!(close(c[1].0, 20.0) && close(c[1].1, 0.0), "{:?}", c[1]);
        assert!(close(c[2].0, 0.0) && close(c[2].1, 20.0));
        assert!(close(d.shapes[3].rot, 270.0));
    }

    #[test]
    fn oversized_grids_leave_originals_and_history_intact() {
        let mut d = one(12.0, 20.0, 1.0, 1.0);
        let before = d.shapes.clone();
        assert_eq!(d.fill_area(((0.0, 0.0), (841.0, 1189.0)), 0.0), 0);
        assert_eq!(d.replicate_grid(usize::MAX, 2, (0.0, 0.0)), 0);
        assert_eq!(d.shapes, before);
        assert_eq!(d.selected, [before[0].id]);
        assert!(!d.can_undo());
    }

    #[test]
    fn grid_budget_counts_each_selected_shape_and_contour() {
        let mut d = one(12.0, 20.0, 1.0, 1.0);
        let id = d.next_id();
        d.shapes.push(Shape::drawn(id, Kind::Rect, 14.0, 20.0, 1.0, 1.0));
        d.select_all();
        assert_eq!(d.replicate_grid(1, MAX_GRID_SHAPES / 2 + 2, (0.0, 0.0)), 0);
        assert!(d.grid_fits_budget(50, 50));
        for shape in &mut d.shapes {
            shape.base.push(vec![(0.0, 0.0); 201]);
        }
        assert_eq!(d.replicate_grid(50, 50, (0.0, 0.0)), 0);
        assert_eq!(d.shapes.len(), 2);
        assert!(!d.can_undo());
    }

    #[test]
    fn grid_and_fill() {
        let mut d = one(0.0, 0.0, 10.0, 10.0);
        assert_eq!(d.replicate_grid(2, 3, (2.0, 4.0)), 5);
        let last = d.shapes.last().unwrap();
        assert!(close(last.x, 24.0) && close(last.y, 14.0));
        let mut d = one(50.0, 50.0, 10.0, 10.0);
        // 100 × 45 area, gap 5: 7 columns (7·10 + 6·5 = 100, exactly), 3 rows (40)
        assert_eq!(d.fill_area(((0.0, 0.0), (100.0, 45.0)), 5.0), 20);
        assert!(close(d.shapes[0].x, 0.0) && close(d.shapes[0].y, 0.0), "original moved to the corner");
        assert!(d.shapes.iter().all(|s| s.x + s.w <= 100.0 && s.y + s.h <= 45.0));
        d.undo();
        assert_eq!(d.shapes.len(), 1);
        assert!(close(d.shapes[0].x, 50.0), "the move and the copies are one undo step");
    }
}

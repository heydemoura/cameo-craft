//! Arranging the selection: groups, stacking order, align, distribute and
//! rotate. A group is a list of group ids on each member (outermost first);
//! the selection holds direct children of the group being edited. Each
//! child group moves as one piece until opened for editing.

// The UI for these lands with the Arrange designs.
#![allow(dead_code)]

use crate::doc::{Doc, Pt, Shape, rotate};
use std::collections::{HashMap, HashSet};

pub mod nesting;

/// Where `Doc::align` lines the units up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
    Left,
    CenterH,
    Right,
    Top,
    Middle,
    Bottom,
}

/// A unit's key: its outermost group, or the shape itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Key {
    Group(u64),
    Shape(u64),
}

fn union(a: (Pt, Pt), b: (Pt, Pt)) -> (Pt, Pt) {
    ((a.0.0.min(b.0.0), a.0.1.min(b.0.1)), (a.1.0.max(b.1.0), a.1.1.max(b.1.1)))
}

impl Doc {
    fn key(shape: &Shape, scope: &[u64]) -> Option<Key> {
        let local = shape.group.strip_prefix(scope)?;
        Some(local.first().map_or(Key::Shape(shape.id), |&id| Key::Group(id)))
    }

    fn key_of(&self, id: u64) -> Option<Key> {
        Self::key(self.shapes.iter().find(|shape| shape.id == id)?, &self.scope)
    }

    fn members(&self, key: Key) -> Vec<u64> {
        self.shapes.iter().filter(|shape| Self::key(shape, &self.scope) == Some(key))
            .map(|shape| shape.id).collect()
    }

    fn blocked_units(&self) -> HashSet<Key> {
        if !self.layers.values().any(|layer| layer.locked) {
            return HashSet::new();
        }
        self.shapes.iter().filter(|shape| self.locked(shape))
            .filter_map(|shape| Self::key(shape, &self.scope)).collect()
    }

    /// Recolour individual leaves without expanding a match to its siblings.
    /// An unopened unit containing a locked child has the same protection as in pick().
    pub(super) fn editable_artwork(&self) -> impl Iterator<Item = &Shape> {
        let blocked = self.blocked_units();
        self.shapes.iter().filter(move |shape| {
            Self::key(shape, &self.scope).is_some_and(|key| !blocked.contains(&key))
                && !self.hidden(shape) && !matches!(shape.kind, crate::doc::Kind::Picture(_))
        })
    }

    /// Topmost visible shape that can be edited in the current scope.
    pub fn pick(&self, p: Pt, tol: f64) -> Option<u64> {
        let blocked = self.blocked_units();
        self.shapes.iter().rev().find(|shape| {
            Self::key(shape, &self.scope).is_some_and(|key| !blocked.contains(&key))
                && !self.hidden(shape) && shape.hit(p, tol)
        }).map(|shape| shape.id)
    }

    pub(super) fn selected_group(&self) -> Option<u64> {
        let Key::Group(group) = self.key_of(*self.selected.first()?)? else { return None };
        let selected: HashSet<_> = self.selected.iter().copied().collect();
        self.shapes.iter()
            .filter(|shape| selected.contains(&shape.id))
            .all(|shape| Self::key(shape, &self.scope) == Some(Key::Group(group)))
            .then_some(group)
    }

    pub(super) fn enter_group(&mut self) -> bool {
        let Some(group) = self.selected_group() else { return false };
        self.open_group(group)
    }

    pub(super) fn open_group(&mut self, group: u64) -> bool {
        if self.layers.get(&group).is_some_and(|layer| layer.locked)
            || !self.shapes.iter().any(|shape| Self::key(shape, &self.scope) == Some(Key::Group(group)))
        {
            return false;
        }
        self.scope.push(group);
        self.selected.clear();
        self.touched();
        true
    }

    pub(super) fn leave_group(&mut self) -> bool {
        let Some(group) = self.scope.pop() else { return false };
        self.selected = self.members(Key::Group(group));
        self.complete_groups();
        self.touched();
        true
    }

    /// Undo, cut and delete can remove the group that was being edited.
    pub(super) fn reconcile_scope(&mut self) {
        if let Some(at) = self.scope.iter().position(|group| self.layers.get(group).is_some_and(|layer| layer.locked)) {
            self.scope.truncate(at);
        }
        while !self.scope.is_empty() && !self.shapes.iter().any(|shape| self.in_scope(shape)) {
            self.scope.pop();
        }
    }

    /// The selection as units (each a list of shape ids), bottom to top.
    pub fn units(&self) -> Vec<Vec<u64>> {
        let mut keys: Vec<Key> = vec![];
        for s in self.shapes.iter().filter(|s| self.selected.contains(&s.id)) {
            if let Some(key) = Self::key(s, &self.scope)
                && !keys.contains(&key)
            {
                keys.push(key);
            }
        }
        keys.into_iter().map(|k| self.members(k)).collect()
    }

    fn bounds_of(&self, ids: &[u64]) -> Option<(Pt, Pt)> {
        self.shapes.iter().filter(|s| ids.contains(&s.id)).map(|s| s.world_bounds()).reduce(union)
    }

    fn shift(&mut self, ids: &[u64], d: Pt) {
        for s in self.shapes.iter_mut().filter(|s| ids.contains(&s.id)) {
            s.x += d.0;
            s.y += d.1;
        }
    }

    /// Selects the unit `id` belongs to; with `add`, toggles it into the selection.
    pub fn select_unit(&mut self, id: u64, add: bool) {
        let Some(k) = self.key_of(id) else { return };
        if self.blocked_units().contains(&k) {
            if !add {
                self.selected.clear();
            }
            return;
        }
        let m = self.members(k);
        if add {
            if m.iter().all(|i| self.selected.contains(i)) {
                self.selected.retain(|i| !m.contains(i));
            } else {
                for i in m {
                    if !self.selected.contains(&i) {
                        self.selected.push(i);
                    }
                }
            }
        } else {
            self.selected = m;
        }
        self.touched();
    }

    /// Widens the selection to whole groups (after a marquee).
    pub fn complete_groups(&mut self) {
        let blocked = self.blocked_units();
        self.selected = self.units().into_iter().filter(|unit| {
            self.key_of(unit[0]).is_some_and(|key| !blocked.contains(&key))
        }).flatten().collect();
    }

    /// Groups two or more units; members become one block in the stacking
    /// order, at the place of the topmost one.
    pub fn group_selected(&mut self) -> bool {
        let units = self.units();
        if units.len() < 2 {
            return false;
        }
        self.checkpoint();
        let g = self.next_id();
        let ids: Vec<u64> = units.concat();
        let depth = self.scope.len();
        for s in self.shapes.iter_mut().filter(|s| ids.contains(&s.id)) {
            s.group.insert(depth, g);
        }
        self.gather(&ids);
        true
    }

    /// Ungroups the outermost level of each selected group.
    pub fn ungroup_selected(&mut self) -> bool {
        let sel = self.selected.clone();
        let depth = self.scope.len();
        if !self.selection().any(|shape| shape.group.len() > depth) {
            return false;
        }
        self.checkpoint();
        for s in self.shapes.iter_mut().filter(|s| sel.contains(&s.id)) {
            if s.group.len() > depth {
                s.group.remove(depth);
            }
        }
        true
    }

    /// Moves `ids` together, keeping their order, to where the topmost was.
    fn gather(&mut self, ids: &[u64]) {
        let Some(top) = self.shapes.iter().rposition(|s| ids.contains(&s.id)) else { return };
        let below_top = self.shapes[..top].iter().filter(|s| !ids.contains(&s.id)).count();
        let (picked, mut rest): (Vec<_>, Vec<_>) = std::mem::take(&mut self.shapes).into_iter().partition(|s| ids.contains(&s.id));
        let tail = rest.split_off(below_top);
        rest.extend(picked);
        rest.extend(tail);
        self.shapes = rest;
    }

    fn sibling_order(&self) -> Vec<Key> {
        let mut seen = HashSet::new();
        self.shapes.iter().filter_map(|shape| Self::key(shape, &self.scope))
            .filter(|key| seen.insert(*key)).collect()
    }

    fn selected_keys(&self) -> HashSet<Key> {
        self.selected.iter().filter_map(|&id| self.key_of(id)).collect()
    }

    fn reorder(&mut self, before: &[Key], after: &[Key]) {
        if before == after {
            return;
        }
        self.checkpoint();
        // Keep unrelated objects in precisely their previous stack slots.
        let mut units: HashMap<Key, Vec<Shape>> = HashMap::new();
        let mut slots = Vec::with_capacity(self.shapes.len());
        for shape in std::mem::take(&mut self.shapes) {
            if let Some(key) = Self::key(&shape, &self.scope) {
                units.entry(key).or_default().push(shape);
                slots.push(None);
            } else {
                slots.push(Some(shape));
            }
        }
        let mut reordered = after.iter().flat_map(|key| units.remove(key).unwrap_or_default());
        self.shapes = slots.into_iter().filter_map(|slot| slot.or_else(|| reordered.next())).collect();
    }

    pub fn bring_to_front(&mut self) {
        let before = self.sibling_order();
        let selected = self.selected_keys();
        let mut after = before.clone();
        after.sort_by_key(|key| selected.contains(key));
        self.reorder(&before, &after);
    }

    pub fn send_to_back(&mut self) {
        let before = self.sibling_order();
        let selected = self.selected_keys();
        let mut after = before.clone();
        after.sort_by_key(|key| !selected.contains(key));
        self.reorder(&before, &after);
    }

    /// Moves the selected units past one sibling in the current group.
    pub fn step(&mut self, forward: bool) {
        let before = self.sibling_order();
        let selected = self.selected_keys();
        let mut after = before.clone();
        if forward {
            for i in (0..after.len().saturating_sub(1)).rev() {
                if selected.contains(&after[i]) && !selected.contains(&after[i + 1]) {
                    after.swap(i, i + 1);
                }
            }
        } else {
            for i in 1..after.len() {
                if selected.contains(&after[i]) && !selected.contains(&after[i - 1]) {
                    after.swap(i, i - 1);
                }
            }
        }
        self.reorder(&before, &after);
    }

    /// Lines the units up on one edge or centre line: of `to` (the page)
    /// when given, else of the selection's bounds.
    pub fn align(&mut self, a: Align, to: Option<(Pt, Pt)>) {
        let units = self.units();
        let Some(all) = to.or_else(|| self.selection_bounds()) else { return };
        if units.is_empty() || (to.is_none() && units.len() < 2) {
            return;
        }
        self.checkpoint();
        for u in units {
            let Some((lo, hi)) = self.bounds_of(&u) else { continue };
            let d = match a {
                Align::Left => (all.0.0 - lo.0, 0.0),
                Align::Right => (all.1.0 - hi.0, 0.0),
                Align::CenterH => ((all.0.0 + all.1.0 - lo.0 - hi.0) / 2.0, 0.0),
                Align::Top => (0.0, all.0.1 - lo.1),
                Align::Bottom => (0.0, all.1.1 - hi.1),
                Align::Middle => (0.0, (all.0.1 + all.1.1 - lo.1 - hi.1) / 2.0),
            };
            self.shift(&u, d);
        }
    }

    /// Centres the selection, as one piece, in `area`.
    pub fn center_in(&mut self, area: (Pt, Pt)) {
        let Some((lo, hi)) = self.selection_bounds() else { return };
        self.checkpoint();
        let d = ((area.0.0 + area.1.0 - lo.0 - hi.0) / 2.0, (area.0.1 + area.1.1 - lo.1 - hi.1) / 2.0);
        let ids = self.selected.clone();
        self.shift(&ids, d);
    }

    /// Spaces three or more units evenly: equal gaps between them, the
    /// outermost two staying put.
    pub fn distribute(&mut self, horizontal: bool) {
        let mut units: Vec<(Vec<u64>, (Pt, Pt))> = self.units().into_iter().filter_map(|u| self.bounds_of(&u).map(|b| (u, b))).collect();
        if units.len() < 3 {
            return;
        }
        let lo = |b: &(Pt, Pt)| if horizontal { b.0.0 } else { b.0.1 };
        let hi = |b: &(Pt, Pt)| if horizontal { b.1.0 } else { b.1.1 };
        units.sort_by(|a, b| lo(&a.1).total_cmp(&lo(&b.1)));
        let start = lo(&units[0].1);
        let end = units.iter().map(|u| hi(&u.1)).fold(f64::MIN, f64::max);
        let sizes: f64 = units.iter().map(|u| hi(&u.1) - lo(&u.1)).sum();
        let gap = (end - start - sizes) / (units.len() - 1) as f64;
        self.checkpoint();
        let mut at = start;
        for (u, b) in units {
            let d = at - lo(&b);
            self.shift(&u, if horizontal { (d, 0.0) } else { (0.0, d) });
            at += hi(&b) - lo(&b) + gap;
        }
    }

    /// Turns the selection by `deg` (clockwise) about its centre, as one piece.
    pub fn rotate_selected(&mut self, deg: f64) {
        let Some((lo, hi)) = self.selection_bounds() else { return };
        self.checkpoint();
        let pivot = ((lo.0 + hi.0) / 2.0, (lo.1 + hi.1) / 2.0);
        for s in self.selection_mut() {
            let c = rotate(s.center(), pivot, deg);
            (s.x, s.y) = (c.0 - s.w / 2.0, c.1 - s.h / 2.0);
            s.rot = (s.rot + deg).rem_euclid(360.0);
        }
    }

    /// Places and sizes the selection as one piece: its bounding box gets
    /// the given left, top, width and height (`None` keeps that one).
    /// Shapes keep their places within the box; a shape turned by other
    /// than a right angle is scaled evenly, so it never skews.
    pub fn set_selection_box(&mut self, x: Option<f64>, y: Option<f64>, w: Option<f64>, h: Option<f64>) {
        let Some((lo, hi)) = self.selection_bounds() else { return };
        let (bw, bh) = (hi.0 - lo.0, hi.1 - lo.1);
        let nx = x.unwrap_or(lo.0);
        let ny = y.unwrap_or(lo.1);
        let sx = match w { Some(w) if bw > 1e-9 => w.max(0.01) / bw, _ => 1.0 };
        let sy = match h { Some(h) if bh > 1e-9 => h.max(0.01) / bh, _ => 1.0 };
        if nx == lo.0 && ny == lo.1 && sx == 1.0 && sy == 1.0 {
            return;
        }
        self.checkpoint();
        for s in self.selection_mut() {
            let c = s.center();
            let nc = (nx + (c.0 - lo.0) * sx, ny + (c.1 - lo.1) * sy);
            let quarter = (s.rot / 90.0).round();
            let (kw, kh) = if (s.rot - quarter * 90.0).abs() > 1e-6 {
                let k = (sx * sy).sqrt();
                (k, k)
            } else if quarter.rem_euclid(2.0) == 1.0 {
                (sy, sx)
            } else {
                (sx, sy)
            };
            s.w *= kw;
            s.h *= kh;
            (s.x, s.y) = (nc.0 - s.w / 2.0, nc.1 - s.h / 2.0);
        }
    }

    /// Sets every selected shape's own rotation to `deg`, each about its centre.
    pub fn set_rotation(&mut self, deg: f64) {
        if self.selected.is_empty() {
            return;
        }
        self.checkpoint();
        for s in self.selection_mut() {
            s.rot = deg.rem_euclid(360.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doc::{Kind, Shape};

    fn doc(boxes: &[(f64, f64, f64, f64)]) -> (Doc, Vec<u64>) {
        let mut d = Doc::default();
        let mut ids = vec![];
        for &(x, y, w, h) in boxes {
            let id = d.next_id();
            d.shapes.push(Shape::drawn(id, Kind::Rect, x, y, w, h));
            ids.push(id);
        }
        (d, ids)
    }

    #[test]
    fn nested_scope_edits_a_single_child_and_round_trips_without_a_scope() {
        let (mut doc, ids) = doc(&[
            (5., 5., 12., 12.), (30., 30., 10., 10.), (50., 30., 10., 10.),
            (75., 30., 10., 10.), (100., 30., 10., 10.),
        ]);
        doc.shapes[1].group = vec![7, 8];
        doc.shapes[2].group = vec![7, 8];
        doc.shapes[3].group = vec![7];
        doc.shapes[1].fill = Some([15, 90, 120]);
        doc.shapes[2].output = crate::doc::Output::Skip;
        let original = doc.shapes.clone();
        let print = |doc: &Doc| crate::print_sheet::sheet_pdf(doc, &Default::default(), 210., 297., false);
        let cut = doc.cut_contours();
        let ink = print(&doc);

        doc.select_unit(ids[1], false);
        assert_eq!(doc.selected, ids[1..4]);
        assert!(doc.enter_group());
        assert_eq!(doc.scope, [7]);
        assert_eq!(doc.cut_contours(), cut);
        assert_eq!(print(&doc), ink);
        assert!(doc.pick((10., 10.), 1.).is_none());
        doc.select_unit(ids[1], false);
        assert_eq!(doc.selected, ids[1..3]);
        assert!(doc.enter_group());
        assert_eq!(doc.scope, [7, 8]);

        doc.select_unit(ids[1], false);
        assert_eq!(doc.selected, [ids[1]]);
        doc.checkpoint();
        doc.nudge((0., 8.));
        doc.bring_to_front();
        assert_eq!(doc.shapes.iter().map(|shape| shape.id).collect::<Vec<_>>(),
            [ids[0], ids[2], ids[1], ids[3], ids[4]]);
        assert_eq!(doc.shapes[2].y, 38.);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Nested.cameo");
        crate::project::write(&path, &doc, Default::default(), Default::default(), false).unwrap();
        let (saved, ..) = crate::project::read(&path).unwrap();
        assert_eq!(saved.shapes, doc.shapes);
        assert!(saved.scope.is_empty());
        assert_eq!(saved.shapes[2].fill, Some([15, 90, 120]));
        assert_eq!(saved.shapes[1].output, crate::doc::Output::Skip);
        assert!(doc.leave_group());
        assert_eq!(doc.selected, [ids[2], ids[1]]);
        assert!(doc.leave_group());
        doc.undo();
        assert_eq!(doc.selected, ids[1..4], "history must not select a partial group outside isolation");
        doc.undo();
        assert_eq!(doc.shapes, original);
    }

    #[test]
    fn duplicate_inside_scope_keeps_the_parent_and_uses_a_fresh_child_id() {
        let (mut doc, ids) = doc(&[(5., 5., 12., 12.), (30., 30., 10., 10.), (55., 30., 10., 10.)]);
        doc.shapes[1].group = vec![7];
        doc.shapes[2].group = vec![7];
        // As with a loaded document, reserve IDs already assigned to groups.
        doc = Doc::from_shapes(doc.shapes);
        doc.select_unit(ids[1], false);
        assert!(doc.enter_group());
        doc.select_unit(ids[1], false);
        doc.duplicate_selected();
        assert_eq!(doc.shapes[3].group, [7]);
        assert_ne!(doc.shapes[3].id, ids[1]);
        assert_eq!(doc.scope, [7]);
        doc.select_all();
        assert_eq!(doc.selected.len(), 3);
        assert!(!doc.is_selected(ids[0]));
        doc.delete_selected();
        assert!(doc.scope.is_empty());
        assert_eq!(doc.shapes.len(), 1);
    }

    #[test]
    fn locked_child_protects_its_group_and_unlocked_siblings_remain_editable_inside() {
        use crate::layers::Layer;
        let (mut doc, ids) = doc(&[(5., 5., 12., 12.), (30., 30., 10., 10.), (55., 30., 10., 10.)]);
        doc.shapes[1].group = vec![7];
        doc.shapes[2].group = vec![7];
        doc.select_unit(ids[1], false);
        assert_eq!(doc.selected, ids[1..]);
        doc.set_layer(ids[1], Layer { locked: true, ..Default::default() });
        assert!(doc.selected.is_empty());
        assert!(doc.pick((60., 35.), 1.).is_none());
        doc.select_all();
        assert_eq!(doc.selected, ids[..1]);
        assert!(doc.open_group(7));
        let before = doc.shapes[1].clone();
        doc.select_all();
        assert_eq!(doc.selected, ids[2..]);
        doc.checkpoint();
        doc.nudge((0., 4.));
        assert_eq!(doc.shapes[1], before);
        assert_eq!(doc.shapes[2].y, 34.);
        doc.undo();
        assert_eq!(doc.shapes[2].y, 30.);
        doc.leave_group();
        assert!(doc.selected.is_empty());
        doc.set_layer(7, Layer { locked: true, ..Default::default() });
        assert!(!doc.open_group(7));
    }

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-6
    }

    #[test]
    fn groups_select_move_and_ungroup_as_one() {
        let (mut d, ids) = doc(&[(0.0, 0.0, 10.0, 10.0), (20.0, 0.0, 10.0, 10.0), (50.0, 0.0, 10.0, 10.0)]);
        d.selected = vec![ids[0], ids[1]];
        assert!(d.group_selected());
        d.selected.clear();
        d.select_unit(ids[1], false);
        assert_eq!(d.selected.len(), 2, "clicking a member selects the group");
        assert_eq!(d.units().len(), 1);
        d.select_unit(ids[2], true);
        assert_eq!(d.units().len(), 2);
        // nested: group the group with the third box, then ungroup one level
        assert!(d.group_selected());
        assert_eq!(d.units().len(), 1);
        assert!(d.ungroup_selected());
        assert_eq!(d.units().len(), 2, "back to the inner group plus the box");
        d.undo();
        assert_eq!(d.units().len(), 1);
    }

    #[test]
    fn duplicating_a_group_makes_a_new_group() {
        let (mut d, ids) = doc(&[(0.0, 0.0, 10.0, 10.0), (20.0, 0.0, 10.0, 10.0)]);
        d.selected = ids.clone();
        d.group_selected();
        d.duplicate_selected();
        let g0 = d.shapes[0].group.clone();
        let g2 = d.shapes[2].group.clone();
        assert_ne!(g0, g2);
        assert_eq!(d.shapes[2].group, d.shapes[3].group);
    }

    #[test]
    fn to_front_puts_the_whole_unit_on_top() {
        let (mut d, ids) = doc(&[(0.0, 0.0, 1.0, 1.0), (0.0, 0.0, 1.0, 1.0), (0.0, 0.0, 1.0, 1.0)]);
        d.selected = vec![ids[0]];
        d.bring_to_front();
        assert_eq!(d.shapes.last().unwrap().id, ids[0], "moved to top");
        assert_eq!(d.shapes.len(), 3, "nothing lost");
    }

    #[test]
    fn to_back_puts_the_whole_unit_at_the_bottom() {
        let (mut d, ids) = doc(&[(0.0, 0.0, 1.0, 1.0), (0.0, 0.0, 1.0, 1.0), (0.0, 0.0, 1.0, 1.0)]);
        d.selected = vec![ids[2]];
        d.send_to_back();
        assert_eq!(d.shapes.first().unwrap().id, ids[2], "moved to bottom");
        assert_eq!(d.shapes.len(), 3, "nothing lost");
    }

    #[test]
    fn to_front_keeps_group_members_together() {
        let (mut d, ids) = doc(&[(0.0, 0.0, 1.0, 1.0), (0.0, 0.0, 1.0, 1.0), (0.0, 0.0, 1.0, 1.0), (0.0, 0.0, 1.0, 1.0)]);
        d.selected = vec![ids[0], ids[1]];
        assert!(d.group_selected(), "grouping two members");
        d.selected = vec![ids[0]];
        d.bring_to_front();
        // the group's two members travel together to the top
        let last_two: Vec<u64> = d.shapes[d.shapes.len() - 2..].iter().map(|s| s.id).collect();
        assert!(last_two.contains(&ids[0]) && last_two.contains(&ids[1]), "group moved as one");
    }

    #[test]
    fn step_moves_past_one_unit() {
        let (mut d, ids) = doc(&[(0.0, 0.0, 1.0, 1.0), (0.0, 0.0, 1.0, 1.0), (0.0, 0.0, 1.0, 1.0), (0.0, 0.0, 1.0, 1.0)]);
        // group 1 and 2 → one unit in the middle
        d.selected = vec![ids[1], ids[2]];
        d.group_selected();
        d.selected = vec![ids[0]];
        d.step(true);
        let order: Vec<u64> = d.shapes.iter().map(|s| s.id).collect();
        assert_eq!(order, vec![ids[1], ids[2], ids[0], ids[3]], "jumped the whole group");
        d.step(false);
        let order: Vec<u64> = d.shapes.iter().map(|s| s.id).collect();
        assert_eq!(order, vec![ids[0], ids[1], ids[2], ids[3]]);
        d.step(false); // already at the bottom: no undo step
        assert_eq!(d.shapes[0].id, ids[0]);
    }

    #[test]
    fn group_gathers_members_at_the_top_one() {
        let (mut d, ids) = doc(&[(0.0, 0.0, 1.0, 1.0), (0.0, 0.0, 1.0, 1.0), (0.0, 0.0, 1.0, 1.0)]);
        d.selected = vec![ids[0], ids[2]];
        d.group_selected();
        let order: Vec<u64> = d.shapes.iter().map(|s| s.id).collect();
        assert_eq!(order, vec![ids[1], ids[0], ids[2]]);
    }

    #[test]
    fn align_and_center() {
        let (mut d, ids) = doc(&[(0.0, 0.0, 10.0, 10.0), (30.0, 20.0, 20.0, 5.0)]);
        d.selected = ids.clone();
        d.align(Align::Right, None);
        assert!(close(d.shapes[0].x, 40.0) && close(d.shapes[1].x, 30.0));
        d.align(Align::Top, None);
        assert!(close(d.shapes[1].y, 0.0));
        d.align(Align::Middle, None);
        assert!(close(d.shapes[0].center().1, d.shapes[1].center().1));
        // one shape aligns to the page only
        d.selected = vec![ids[0]];
        d.align(Align::Left, None);
        assert!(close(d.shapes[0].x, 40.0), "no page given: nothing to align to");
        d.align(Align::Left, Some(((0.0, 0.0), (304.8, 304.8))));
        assert!(close(d.shapes[0].x, 0.0));
        d.center_in(((0.0, 0.0), (100.0, 100.0)));
        assert!(close(d.shapes[0].center().0, 50.0) && close(d.shapes[0].center().1, 50.0));
    }

    #[test]
    fn distribute_makes_equal_gaps() {
        let (mut d, ids) = doc(&[(0.0, 0.0, 10.0, 10.0), (12.0, 0.0, 10.0, 10.0), (90.0, 0.0, 10.0, 10.0), (60.0, 0.0, 20.0, 10.0)]);
        d.selected = ids.clone();
        d.distribute(true);
        let mut b: Vec<(f64, f64)> = d.shapes.iter().map(|s| (s.x, s.x + s.w)).collect();
        b.sort_by(|a, c| a.0.total_cmp(&c.0));
        let gaps: Vec<f64> = b.windows(2).map(|w| w[1].0 - w[0].1).collect();
        assert!(gaps.iter().all(|g| close(*g, gaps[0])), "{gaps:?}");
        assert!(close(b[0].0, 0.0) && close(b[3].1, 100.0), "the outer two stay");
    }

    #[test]
    fn rotate_as_one_piece() {
        let (mut d, ids) = doc(&[(0.0, 0.0, 10.0, 10.0), (30.0, 0.0, 10.0, 10.0)]);
        d.selected = ids.clone();
        d.rotate_selected(90.0);
        // the pair turned about (20, 5): left box goes to the top
        assert!(close(d.shapes[0].center().0, 20.0) && close(d.shapes[0].center().1, -10.0));
        assert!(close(d.shapes[0].rot, 90.0));
        d.rotate_selected(-90.0);
        assert!(close(d.shapes[0].center().0, 5.0) && close(d.shapes[0].rot, 0.0));
        d.set_rotation(180.0);
        assert!(d.shapes.iter().all(|s| close(s.rot, 180.0)));
    }

    #[test]
    fn transform_the_selection_box() {
        let (mut d, ids) = doc(&[(0.0, 0.0, 10.0, 10.0), (30.0, 10.0, 10.0, 10.0)]);
        d.selected = ids.clone();
        d.set_selection_box(Some(100.0), Some(50.0), Some(80.0), None);
        let (lo, hi) = d.selection_bounds().unwrap();
        assert!(close(lo.0, 100.0) && close(lo.1, 50.0) && close(hi.0, 180.0) && close(hi.1, 70.0), "{lo:?} {hi:?}");
        assert!(close(d.shapes[0].w, 20.0) && close(d.shapes[0].h, 10.0));
        // a shape at 90°: width on the mat is its own height
        let (mut d, ids) = doc(&[(0.0, 0.0, 20.0, 10.0)]);
        d.selected = ids.clone();
        d.set_rotation(90.0);
        d.set_selection_box(None, None, Some(20.0), None);
        let (lo, hi) = d.selection_bounds().unwrap();
        assert!(close(hi.0 - lo.0, 20.0) && close(hi.1 - lo.1, 20.0), "{lo:?} {hi:?}");
        assert!(close(d.shapes[0].h, 20.0) && close(d.shapes[0].w, 20.0));
    }
}

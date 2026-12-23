//! Clipboard for shapes: cut, copy, paste and paste-in-front.
//!
//! Pure document model — the UI hangs commands off these when the designs
//! land. The clipboard holds shape snapshots with fresh ids on paste, so a
//! shape can be pasted any number of times. Position: paste-in-front puts
//! the copy on top of (and offset slightly from) the shape it was cut from,
//! like Studio; plain paste puts the copy on top of the stack.

use crate::doc::{Doc, Shape};
use crate::laser_setup::LaserSetup;
use crate::layers::Layers;

/// The app's clipboard: shape snapshots, oldest first.
#[derive(Default)]
pub struct Clipboard {
    shapes: Vec<Shape>,
    layers: Layers,
    laser: LaserSetup,
}

impl Clipboard {
    /// Copies the selection into the clipboard, replacing its content.
    pub fn copy(&mut self, doc: &Doc) -> Result<(), String> {
        let sel = doc.copy_selection();
        if sel.is_empty() {
            return Err("Select a shape to copy.".into());
        }
        self.layers = doc.layers_for(&sel);
        self.laser = doc.laser.for_shapes(&sel);
        self.shapes = sel;
        Ok(())
    }

    /// Copies the selection and removes it from the document.
    pub fn cut(&mut self, doc: &mut Doc) -> Result<(), String> {
        self.copy(doc)?;
        doc.delete_selected();
        Ok(())
    }

    /// Whether a paste is possible.
    pub fn can_paste(&self) -> bool {
        !self.shapes.is_empty()
    }

    /// Pastes the clipboard on top of the stack, selecting the copies.
    /// Each copy gets a fresh id. The copies land at their original mat
    /// position unless `offset` moves them.
    pub fn paste(&mut self, doc: &mut Doc) -> Result<(), String> {
        self.paste_at(doc, None)
    }

    /// Studio's Paste in Front: pastes on top of the selection's original
    /// position, nudged by `offset` mm (or the small default nudge when
    /// `None`). Selects the copies.
    pub fn paste_in_front(&mut self, doc: &mut Doc, offset: Option<(f64, f64)>) -> Result<(), String> {
        // Studio nudges pastes slightly so the copy is visible over the original.
        let nudge = offset.unwrap_or((2.0, -2.0));
        self.paste_at(doc, Some(nudge))
    }

    fn paste_at(&mut self, doc: &mut Doc, offset: Option<(f64, f64)>) -> Result<(), String> {
        if self.shapes.is_empty() {
            return Err("The clipboard is empty.".into());
        }
        if !doc.laser.can_paste(&self.laser) {
            return Err("Too many laser assignments. Paste fewer shapes.".into());
        }
        doc.checkpoint();
        // fresh shape ids and fresh group ids, so a pasted group is its own group
        let mut copies = doc.fresh_copies_from(&self.shapes, &self.layers, Some(&self.laser));
        if let Some((dx, dy)) = offset {
            for c in &mut copies {
                c.x += dx;
                c.y += dy;
            }
        }
        doc.push_selected(copies);
        Ok(())
    }

    /// Whether the clipboard holds anything (for menu enablement).
    pub fn is_empty(&self) -> bool {
        self.shapes.is_empty()
    }

    /// Clears the clipboard.
    pub fn clear(&mut self) {
        self.shapes.clear();
        self.layers.clear();
        self.laser.ops.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doc::Kind;

    fn doc_with_square() -> Doc {
        let mut d = Doc::default();
        let a = d.next_id();
        d.shapes.push(Shape::drawn(a, Kind::Rect, 10.0, 10.0, 20.0, 20.0));
        d.selected = vec![a];
        d
    }

    #[test]
    fn copy_then_paste_duplicates_with_fresh_ids() {
        let mut d = doc_with_square();
        let mut cb = Clipboard::default();
        cb.copy(&d).unwrap();
        assert!(cb.can_paste());
        cb.paste(&mut d).unwrap();
        assert_eq!(d.shapes.len(), 2);
        assert_ne!(d.shapes[0].id, d.shapes[1].id);
        assert_eq!(d.selected, vec![d.shapes[1].id], "the copy is selected");
        // same position: paste keeps the original's mat position
        assert_eq!(d.shapes[1].x, 10.0);
        assert_eq!(d.shapes[1].y, 10.0);
    }

    #[test]
    fn cut_removes_and_paste_restores() {
        let mut d = doc_with_square();
        let mut cb = Clipboard::default();
        cb.cut(&mut d).unwrap();
        assert!(d.shapes.is_empty());
        assert!(d.selected.is_empty());
        cb.paste(&mut d).unwrap();
        assert_eq!(d.shapes.len(), 1);
        assert_eq!(d.shapes[0].x, 10.0);
    }

    #[test]
    fn paste_in_front_offsets_by_the_nudge() {
        let mut d = doc_with_square();
        let mut cb = Clipboard::default();
        cb.copy(&d).unwrap();
        cb.paste_in_front(&mut d, None).unwrap();
        assert_eq!(d.shapes.len(), 2);
        let copy = &d.shapes[1];
        assert!((copy.x - 12.0).abs() < 1e-9, "nudged +2 mm in x");
        assert!((copy.y - 8.0).abs() < 1e-9, "nudged -2 mm in y");
        assert_eq!(d.shapes.last().unwrap().id, d.selected[0], "copy is on top and selected");
    }

    #[test]
    fn multiple_shapes_copy_and_paste_together() {
        let mut d = doc_with_square();
        let b = d.next_id();
        d.shapes.push(Shape::drawn(b, Kind::Rect, 40.0, 10.0, 10.0, 10.0));
        d.selected = vec![d.shapes[0].id, b];
        let mut cb = Clipboard::default();
        cb.copy(&d).unwrap();
        cb.cut(&mut d).unwrap();
        assert!(d.shapes.is_empty());
        cb.paste(&mut d).unwrap();
        assert_eq!(d.shapes.len(), 2);
        assert_eq!(d.selected.len(), 2);
    }

    #[test]
    fn pasting_twice_makes_two_copies() {
        let mut d = doc_with_square();
        let mut cb = Clipboard::default();
        cb.copy(&d).unwrap();
        cb.paste(&mut d).unwrap();
        cb.paste(&mut d).unwrap();
        assert_eq!(d.shapes.len(), 3);
        assert_eq!(d.selected.len(), 1);
    }

    #[test]
    fn laser_clipboard_keeps_only_selected_ids_and_never_binds_to_a_different_project() {
        use crate::laser_setup::example;
        use cameo_laser::Mode;
        let mut original = doc_with_square();
        original.shapes.push(Shape::drawn(2, Kind::Rect, 30., 10., 30., 30.));
        original.laser.ops = vec![example(1, Mode::Score, vec![2, 1]), example(2, Mode::Cut, vec![2])];
        let mut clipboard = Clipboard::default();
        clipboard.cut(&mut original).unwrap();
        assert_eq!(original.laser.ops[0].shapes, [2]);
        original.undo();
        assert_eq!(original.laser.ops[0].shapes, [2, 1]);

        let mut target = doc_with_square();
        target.laser.ops = vec![example(1, Mode::Fill, vec![1])];
        clipboard.paste(&mut target).unwrap();
        clipboard.paste(&mut target).unwrap();
        assert_eq!(target.laser.ops, vec![
            example(1, Mode::Fill, vec![1]), example(2, Mode::Score, vec![2]), example(3, Mode::Score, vec![3]),
        ]);
        target.undo();
        assert_eq!(target.laser.ops.len(), 2);
        target.laser.validate(&target.shapes).unwrap();
    }

    #[test]
    fn empty_clipboard_refuses_and_no_checkpoint() {
        let mut d = doc_with_square();
        let mut cb = Clipboard::default();
        assert!(cb.paste(&mut d).is_err());
        assert_eq!(d.shapes.len(), 1, "nothing changed");
    }

    #[test]
    fn undo_after_cut_restores_the_shape() {
        let mut d = doc_with_square();
        let mut cb = Clipboard::default();
        cb.cut(&mut d).unwrap();
        assert!(d.shapes.is_empty());
        d.undo();
        assert_eq!(d.shapes.len(), 1);
    }

    #[test]
    fn a_pasted_group_is_a_new_group() {
        let mut d = Doc::default();
        for x in [0.0, 20.0] {
            let id = d.next_id();
            d.shapes.push(Shape::drawn(id, crate::doc::Kind::Rect, x, 0.0, 10.0, 10.0));
        }
        d.select_all();
        assert!(d.group_selected());
        let old = d.shapes[0].group.clone();
        let mut c = Clipboard::default();
        c.copy(&d).unwrap();
        c.paste(&mut d).unwrap();
        c.paste(&mut d).unwrap();
        let groups: std::collections::HashSet<_> = d.shapes.iter().map(|s| s.group.clone()).collect();
        assert_eq!(groups.len(), 3, "original and two pastes are separate groups");
        assert!(d.shapes[4..].iter().all(|s| s.group != old && s.group == d.shapes[4].group));
    }

}

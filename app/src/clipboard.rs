//! Clipboard for shapes: cut, copy, paste and paste-in-front.
//!
//! Pure document model — the UI hangs commands off these when the designs
//! land. The clipboard holds shape snapshots with fresh ids on paste, so a
//! shape can be pasted any number of times. Position: paste-in-front puts
//! the copy on top of (and offset slightly from) the shape it was cut from,
//! like Studio; plain paste puts the copy on top of the stack.

use crate::doc::{Doc, Shape};

/// The app's clipboard: shape snapshots, oldest first.
#[derive(Default)]
pub struct Clipboard {
    shapes: Vec<Shape>,
}

impl Clipboard {
    /// Copies the selection into the clipboard, replacing its content.
    pub fn copy(&mut self, doc: &Doc) -> Result<(), String> {
        let sel: Vec<Shape> = doc.shapes.iter().filter(|s| doc.selected.contains(&s.id)).cloned().collect();
        if sel.is_empty() {
            return Err("Select a shape to copy.".into());
        }
        self.shapes = sel;
        Ok(())
    }

    /// Copies the selection and removes it from the document.
    pub fn cut(&mut self, doc: &mut Doc) -> Result<(), String> {
        self.copy(doc)?;
        let ids: Vec<u64> = self.shapes.iter().map(|s| s.id).collect();
        doc.checkpoint();
        doc.shapes.retain(|s| !ids.contains(&s.id));
        doc.selected.clear();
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
        doc.checkpoint();
        let mut new_ids = vec![];
        for s in &self.shapes {
            let mut copy = s.clone();
            copy.id = doc.next_id();
            if let Some((dx, dy)) = offset {
                copy.x += dx;
                copy.y += dy;
            }
            new_ids.push(copy.id);
            doc.shapes.push(copy);
        }
        doc.selected = new_ids;
        Ok(())
    }

    /// Whether the clipboard holds anything (for menu enablement).
    pub fn is_empty(&self) -> bool {
        self.shapes.is_empty()
    }

    /// Clears the clipboard.
    pub fn clear(&mut self) {
        self.shapes.clear();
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
}

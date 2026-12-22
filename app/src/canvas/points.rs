//! Vertex editing. A closing copy of the first point never gets its own handle.
use super::{Contour, Doc, Kind, Pt, Shape, closed, rotate};

pub(crate) fn editable(shape: &Shape, scope: &[u64]) -> bool {
    shape.group == scope && !matches!(shape.kind, Kind::Text(_) | Kind::Trace(_) | Kind::Picture(_))
}

fn single(doc: &Doc) -> Option<&Shape> {
    if doc.selected.len() != 1 {
        return None;
    }
    doc.selection().next().filter(|s| editable(s, &doc.scope) && !doc.hidden(s) && !doc.locked(s))
}

pub(super) fn count(c: &Contour) -> usize {
    c.len() - usize::from(closed(c))
}

type Vertex = (usize, usize);

#[derive(Default)]
pub(crate) struct Editor {
    // Undo, replacement, or a new selection invalidates indices into the outline.
    focus: Option<(u64, u64, Vertex)>,
}

impl Editor {
    pub(super) fn selected(&self, doc: &Doc) -> Option<Vertex> {
        let (id, revision, v) = self.focus?;
        (doc.revision == revision && single(doc)?.id == id).then_some(v)
    }

    pub(crate) fn details(&self, doc: &Doc) -> Option<(usize, usize, Pt)> {
        let (ci, i) = self.selected(doc)?;
        let world = single(doc)?.world();
        Some((i + 1, count(&world[ci]), world[ci][i]))
    }

    pub(crate) fn can_delete(&self, doc: &Doc) -> bool {
        let Some((ci, _)) = self.selected(doc) else { return false };
        let c = &single(doc).unwrap().base[ci];
        count(c) > if closed(c) { 3 } else { 2 }
    }

    /// Returns true when a drag may start on an existing vertex. Adding a
    /// point requires a click on a segment of the already selected shape.
    pub(super) fn pick(&mut self, doc: &mut Doc, p: Pt, radius: f64, tol: f64, click: bool) -> bool {
        self.focus = None;
        if let Some(s) = single(doc) {
            let mut world = s.world();
            let mut node = None;
            let mut best = radius;
            for (ci, c) in world.iter().enumerate() {
                for (i, &q) in c[..count(c)].iter().enumerate() {
                    let d = distance(q, p);
                    if d <= best {
                        best = d;
                        node = Some((ci, i));
                    }
                }
            }
            if let Some(v) = node {
                self.focus = Some((s.id, doc.revision, v));
                return true;
            }
            if click && let Some(((ci, i), q)) = closest_edge(&world, p, radius) {
                world[ci].insert(i, q);
                self.commit(doc, world, Some((ci, i)));
                return false;
            }
        }
        match doc.pick(p, tol) {
            Some(id) => doc.select_unit(id, false),
            None => doc.selected.clear(),
        }
        doc.touched();
        false
    }

    pub(crate) fn delete(&mut self, doc: &mut Doc) {
        if !self.can_delete(doc) {
            return;
        }
        let (ci, i) = self.selected(doc).unwrap();
        let mut world = single(doc).unwrap().world();
        let c = &mut world[ci];
        let ring = closed(c);
        c.remove(i);
        if ring {
            *c.last_mut().unwrap() = c[0];
        }
        if ring == closed(c) && c.windows(2).all(|w| distance(w[0], w[1]) >= 1e-9) {
            self.commit(doc, world, None);
        }
    }

    /// Use exactly the same outline for the temporary drag and its final edit.
    pub(super) fn moved(&self, doc: &Doc, p: Pt) -> Option<Vec<Contour>> {
        let (ci, i) = self.selected(doc)?;
        let mut world = single(doc)?.world();
        let c = &mut world[ci];
        if !(p.0.abs() <= 1e9 && p.1.abs() <= 1e9) || distance(p, c[i]) < 1e-9 {
            return None;
        }
        let ring = closed(c);
        c[i] = p;
        if ring && i == 0 {
            *c.last_mut()? = p;
        }
        if closed(c) != ring || c.windows(2).any(|w| distance(w[0], w[1]) < 1e-9) {
            return None;
        }
        Some(world)
    }

    pub(crate) fn move_to(&mut self, doc: &mut Doc, p: Pt) -> bool {
        let Some(world) = self.moved(doc, p) else { return false };
        self.commit(doc, world, self.selected(doc));
        true
    }

    fn commit(&mut self, doc: &mut Doc, mut world: Vec<Contour>, focus: Option<Vertex>) {
        let Some(s) = single(doc) else { return };
        // Undo rotation and mirrors about the old centre. Refit the local
        // box and project its new centre through the original transform, so
        // changing an extremum does not pull the other vertices along.
        let center = s.center();
        let mirror = |(x, y): Pt| {
            (
                if s.flip_x { 2. * center.0 - x } else { x },
                if s.flip_y { 2. * center.1 - y } else { y },
            )
        };
        for p in world.iter_mut().flatten() {
            *p = mirror(rotate(*p, center, -s.rot));
        }
        let name = match &s.kind {
            Kind::Path(name) | Kind::Imported(name) => name.clone(),
            _ => "Path".into(),
        };
        let Some(mut edited) = Shape::new(s.id, Kind::Path(name), world) else {
            return;
        };
        let (x, y) = s.turn(mirror(edited.center()));
        edited.x = x - edited.w / 2.;
        edited.y = y - edited.h / 2.;
        (edited.flip_x, edited.flip_y, edited.rot) = (s.flip_x, s.flip_y, s.rot);
        (edited.fill, edited.line, edited.output) = (s.fill, s.line, s.output);
        edited.group.clone_from(&s.group);
        doc.checkpoint();
        self.focus = focus.map(|v| (edited.id, doc.revision, v));
        *doc.selection_mut().next().unwrap() = edited;
    }
}

fn distance(a: Pt, b: Pt) -> f64 {
    (a.0 - b.0).hypot(a.1 - b.1)
}

fn closest_edge(world: &[Contour], p: Pt, mut best: f64) -> Option<(Vertex, Pt)> {
    let mut hit = None;
    for (ci, c) in world.iter().enumerate() {
        for (i, pair) in c.windows(2).enumerate() {
            let (a, b) = (pair[0], pair[1]);
            let (dx, dy) = (b.0 - a.0, b.1 - a.1);
            let t = ((p.0 - a.0) * dx + (p.1 - a.1) * dy) / (dx * dx + dy * dy);
            if !(t > 0. && t < 1.) {
                continue;
            }
            let q = (a.0 + t * dx, a.1 + t * dy);
            let d = distance(p, q);
            if d <= best {
                best = d;
                hit = Some(((ci, i + 1), q));
            }
        }
    }
    hit
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doc::Output;

    fn editing(s: Shape) -> Doc {
        let id = s.id;
        let mut d = Doc::from_shapes(vec![s]);
        d.select_unit(id, false);
        d
    }

    #[test]
    fn drag_changes_only_one_vertex_across_mirrors_rotation_and_a_hole() {
        let outer = vec![(1., 2.), (8., 2.), (8., 8.), (1., 8.), (1., 2.)];
        let hole = vec![(4., 4.), (6., 4.), (6., 6.), (4., 6.), (4., 4.)];
        let mut s = Shape::new(42, Kind::Imported("Badge".into()), vec![outer, hole]).unwrap();
        (s.w, s.h, s.rot, s.flip_x, s.flip_y) = (30., 48., 39., true, true);
        (s.output, s.fill, s.line) = (Output::Sketch, Some([10, 20, 30]), None);
        let mut doc = editing(s.clone());
        let mut edit = Editor::default();
        let mut expected = s.world();
        let p = expected[0][0];
        assert!(edit.pick(&mut doc, p, 0.5, 1., false));
        let next = (p.0 + 6., p.1 + 7.);
        assert!(edit.moved(&doc, next).is_some());
        assert!(!doc.can_undo());
        assert!(edit.move_to(&mut doc, next));
        assert_eq!(doc.undo_depth(), 1);
        expected[0][0] = next;
        expected[0][4] = next;
        let after = doc.shapes[0].clone();
        assert_eq!((after.output, after.fill, after.line), (s.output, s.fill, s.line));
        assert_eq!((after.id, after.rot, after.flip_x, after.flip_y), (42, 39., true, true));
        for (c, want) in after.world().iter().zip(&expected) {
            assert!(closed(c));
            assert_eq!(c.len(), want.len());
            assert!(c.iter().zip(want).all(|(&a, &b)| distance(a, b) < 1e-8));
        }
        doc.undo();
        assert_eq!(doc.shapes, [s]);
        edit.delete(&mut doc);
        assert!(doc.can_redo());
        doc.redo();
        assert_eq!(doc.shapes, [after]);
    }

    #[test]
    fn click_projects_to_the_closing_edge_and_delete_keeps_a_closed_triangle() {
        let mut doc = editing(Shape::drawn(10, Kind::Rect, 10., 10., 10., 10.));
        let mut edit = Editor::default();
        edit.pick(&mut doc, (10.1, 14.), 1., 2., true);
        assert_eq!(edit.details(&doc), Some((5, 5, (10., 14.))));
        assert_eq!(doc.cut_contours()[0][5], (10., 10.));
        edit.delete(&mut doc);
        assert_eq!(doc.cut_contours()[0].len(), 5);
        assert!(edit.pick(&mut doc, (10., 10.), 1., 2., true));
        edit.delete(&mut doc);
        let triangle = doc.cut_contours();
        assert!(closed(&triangle[0]));
        assert_eq!(triangle[0].len(), 4);
        assert!(edit.pick(&mut doc, (20., 10.), 1., 2., true));
        assert!(!edit.can_delete(&doc));
        edit.delete(&mut doc);
        assert_eq!(doc.cut_contours(), triangle);
    }

    #[test]
    fn open_path_remains_open_and_points_survive_project_round_trip() {
        let p = vec![(0., 0.), (10., 0.), (20., 0.)];
        let mut doc = editing(Shape::new(5, Kind::Path("Freehand".into()), vec![p]).unwrap());
        let mut edit = Editor::default();
        assert!(edit.pick(&mut doc, (0., 0.), 1., 2., true));
        assert!(!edit.move_to(&mut doc, (20., 0.)));
        assert!(!edit.move_to(&mut doc, (10., 0.)));
        assert!(!edit.move_to(&mut doc, (0., 0.)));
        assert!(!doc.can_undo());
        assert!(edit.move_to(&mut doc, (0., 4.)));
        assert!(edit.pick(&mut doc, (10., 0.), 1., 2., true));
        edit.delete(&mut doc);
        assert!(edit.pick(&mut doc, (0., 4.), 1., 2., true));
        assert!(!edit.can_delete(&doc));
        assert_eq!(doc.cut_contours(), [vec![(0., 4.), (20., 0.)]]);
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("Edited.cameo");
        crate::project::write(&file, &doc, Default::default(), Default::default(), false).unwrap();
        let (saved, ..) = crate::project::read(&file).unwrap();
        assert_eq!(doc.shapes, saved.shapes);
    }

    #[test]
    fn retained_sources_and_groups_are_never_flattened() {
        use crate::trace::{TraceMode, TraceSpec};
        let raster = craft::trace::Raster::from_fn(10, 10, |_, _| [0, 0, 0, 255]);
        let mut s = Shape::drawn(1, Kind::Polygon(6), 0., 0., 10., 10.);
        assert!(editable(&s, &[]));
        s.group.push(2);
        assert!(!editable(&s, &[]));
        assert!(editable(&s, &[2]));
        for kind in [
            Kind::Text(crate::text::TextSpec::new("Text")),
            Kind::Trace(TraceSpec::new("Trace".into(), &raster, TraceMode::Silhouettes)),
            Kind::Picture(crate::picture::PictureSpec::new("Image".into(), raster)),
        ] {
            let mut doc = editing(Shape::new(1, kind, Kind::Rect.outline()).unwrap());
            let mut edit = Editor::default();
            assert!(!edit.pick(&mut doc, (0., 0.), 0.1, 0.2, true));
            edit.delete(&mut doc);
            assert!(!doc.can_undo());
        }
    }
}

use super::*;
use crate::doc::{Contour, bounds};

/// A white square photo, 40 mm wide, with a 20 mm black square in the middle.
fn photo(s: &mut Studio, name: &str, x: f64, y: f64) -> u64 {
    let image = Raster::from_fn(200, 200, |x, y| {
        if (50..150).contains(&x) && (50..150).contains(&y) { [0, 0, 0, 255] } else { [255; 4] }
    });
    let spec = PictureSpec::new(name.into(), image);
    let id = s.doc.next_id();
    let mut shape = Shape::new(id, Kind::Picture(spec.clone()), spec.outline()).unwrap();
    (shape.x, shape.y, shape.w, shape.h) = (x, y, 40., 40.);
    s.doc.add(shape);
    id
}

fn near(cs: &[Contour], want: (Pt, Pt), tol: f64) {
    let got = bounds(cs).expect("paths");
    let gap = [(got.0.0, want.0.0), (got.0.1, want.0.1), (got.1.0, want.1.0), (got.1.1, want.1.1)];
    assert!(gap.iter().all(|(a, b)| (a - b).abs() < tol), "{got:?} is not {want:?}");
}

fn trace_all(s: &mut Studio, mode: TraceMode) -> u64 {
    s.run(Action::Trace);
    assert_eq!(s.trace_request, Some(TraceSource::Canvas));
    // It must never go looking for a file.
    assert!(s.ask.is_none());
    s.finish_trace_request(Some(mode));
    assert!(s.ask.is_none());
    s.trace_target().expect("a trace")
}

fn spec(s: &Studio, id: u64) -> &TraceSpec {
    let Kind::Trace(t) = &s.doc.shapes.iter().find(|x| x.id == id).unwrap().kind else { panic!("not a trace") };
    t
}

#[test]
fn the_whole_canvas_is_traced_where_it_lies() {
    let mut s = Studio::new();
    photo(&mut s, "a.jpg", 10., 10.);
    photo(&mut s, "b.jpg", 100., 150.);
    let id = s.doc.next_id();
    s.doc.add(Shape::drawn(id, Kind::Ellipse, 120., 20., 30., 30.));
    s.doc.selected.clear();
    let depth = s.doc.undo_depth();
    let id = trace_all(&mut s, TraceMode::Silhouettes);
    assert_eq!(s.doc.undo_depth(), depth + 1);
    assert_eq!(s.reveal, Some(Panel::Trace));
    let shape = s.doc.shapes.iter().find(|x| x.id == id).unwrap();
    let paths = shape.cut_paths().unwrap();
    // One outline each, around the ink and not the white boxes of the photos.
    assert_eq!(paths.len(), 3);
    assert!(!shape.has_artwork());
    let mut each: Vec<_> = paths.iter().map(|c| bounds(std::slice::from_ref(c)).unwrap()).collect();
    each.sort_by(|a, b| a.0.0.total_cmp(&b.0.0));
    for (path, want) in [((20., 20.), (40., 40.)), ((110., 160.), (130., 180.)), ((120., 20.), (150., 50.))].iter().enumerate() {
        let (lo, hi) = each[path];
        near(&[vec![lo, hi]], *want, 0.5);
    }
    s.doc.undo();
    assert_eq!(s.doc.shapes.len(), 3);
}

#[test]
fn image_lines_follow_the_holes_too() {
    let mut s = Studio::new();
    photo(&mut s, "a.jpg", 10., 10.);
    let id = s.doc.next_id();
    let mut ring = Shape::new(id, Kind::Path("ring".into()), vec![
        vec![(100., 100.), (140., 100.), (140., 140.), (100., 140.), (100., 100.)],
        vec![(110., 110.), (130., 110.), (130., 130.), (110., 130.), (110., 110.)],
    ]).unwrap();
    (ring.fill, ring.line) = (Some(INK), None);
    s.doc.add(ring);
    let id = trace_all(&mut s, TraceMode::Lines);
    assert_eq!(s.doc.shapes.iter().find(|x| x.id == id).unwrap().cut_paths().unwrap().len(), 3);
}

#[test]
fn white_art_on_transparency_and_hidden_objects() {
    let mut s = Studio::new();
    photo(&mut s, "a.jpg", 10., 10.);
    let hidden = photo(&mut s, "b.jpg", 150., 200.);
    s.doc.set_layer(hidden, crate::layers::Layer { hidden: true, ..Default::default() });
    let image = Raster::from_fn(100, 100, |x, _| if (25..75).contains(&x) { [255; 4] } else { [0; 4] });
    let art = PictureSpec::new("white.png".into(), image);
    let id = s.doc.next_id();
    let mut shape = Shape::new(id, Kind::Picture(art.clone()), art.outline()).unwrap();
    (shape.x, shape.y, shape.w, shape.h) = (100., 100., 40., 40.);
    s.doc.add(shape);
    let id = trace_all(&mut s, TraceMode::Silhouettes);
    let paths = s.doc.shapes.iter().find(|x| x.id == id).unwrap().cut_paths().unwrap();
    assert_eq!(paths.len(), 2);
    near(&paths, ((20., 20.), (130., 140.)), 0.5);
}

#[test]
fn a_single_picture_keeps_its_linked_cut_line() {
    let mut s = Studio::new();
    photo(&mut s, "a.jpg", 10., 10.);
    let cut = trace_all(&mut s, TraceMode::Silhouettes);
    assert_eq!(s.doc.selected.len(), 2);
    near(&s.doc.cut_contours(), ((20., 20.), (40., 40.)), 0.5);
    // Asking again leads back to the settings instead of a second cut line.
    s.doc.selected.clear();
    s.run(Action::Trace);
    assert!(s.trace_request.is_none());
    assert_eq!((s.doc.shapes.len(), s.trace_target()), (2, Some(cut)));
}

#[test]
fn tracing_again_follows_the_canvas_and_keeps_the_settings() {
    let mut s = Studio::new();
    photo(&mut s, "a.jpg", 10., 10.);
    let b = photo(&mut s, "b.jpg", 100., 10.);
    let id = trace_all(&mut s, TraceMode::Silhouettes);
    let shape = s.doc.shapes.iter_mut().find(|x| x.id == id).unwrap();
    shape.output = Output::Skip;
    let Kind::Trace(t) = &mut shape.kind else { panic!() };
    t.padding.mm = 2.;
    t.smooth = 10.;
    s.doc.shapes.iter_mut().find(|x| x.id == b).unwrap().y = 100.;
    s.run(Action::Trace);
    assert!(s.trace_request.is_none());
    assert_eq!(s.doc.shapes.len(), 3);
    assert_eq!((spec(&s, id).padding.mm, spec(&s, id).smooth), (2., 10.));
    let shape = s.doc.shapes.iter_mut().find(|x| x.id == id).unwrap();
    assert_eq!(shape.output, Output::Skip);
    shape.output = Output::Cut;
    near(&shape.cut_paths().unwrap(), ((18., 18.), (132., 132.)), 0.5);
}

#[test]
fn settings_stay_available_without_a_selection() {
    let mut s = Studio::new();
    photo(&mut s, "a.jpg", 10., 10.);
    photo(&mut s, "b.jpg", 100., 10.);
    let id = trace_all(&mut s, TraceMode::Silhouettes);
    s.run(Action::DeselectAll);
    assert_eq!(s.trace_target(), Some(id));
    // A project opened later has no last trace, nor does one in a larger group.
    s.trace_pick = None;
    assert_eq!(s.trace_target(), Some(id));
    s.doc.select_all();
    s.run(Action::Group);
    assert_eq!(s.trace_target(), Some(id));
    s.doc.set_layer(id, crate::layers::Layer { locked: true, ..Default::default() });
    assert_eq!(s.trace_target(), None);
}

#[test]
fn cancelling_or_an_empty_canvas_changes_nothing() {
    let mut s = Studio::new();
    s.run(Action::Trace);
    assert!(s.trace_request.is_none() && s.ask.is_none() && s.doc.shapes.is_empty());
    s.command_input();
    assert!(!s.command_states.get(&Action::Trace.into()).unwrap().is_enabled());
    photo(&mut s, "a.jpg", 10., 10.);
    s.command_input();
    assert!(s.command_states.get(&Action::Trace.into()).unwrap().is_enabled());
    let before = (s.doc.selected.clone(), s.doc.undo_depth(), s.doc.revision);
    s.run(Action::Trace);
    s.finish_trace_request(None);
    assert_eq!((s.doc.selected.clone(), s.doc.undo_depth(), s.doc.revision), before);
}

#[test]
fn a_canvas_trace_survives_saving() {
    let mut s = Studio::new();
    photo(&mut s, "a.jpg", 10., 10.);
    photo(&mut s, "b.jpg", 100., 10.);
    let id = trace_all(&mut s, TraceMode::Silhouettes);
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("Canvas.cameo");
    crate::project::write(&file, &s.doc, s.paper, s.marks, false).unwrap();
    s.doc = crate::project::read(&file).unwrap().0;
    s.trace_pick = None;
    assert_eq!(s.canvas_trace(), Some(id));
    assert_eq!(trace::outline(spec(&s, id)).unwrap().len(), 2);
}

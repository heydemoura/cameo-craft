use super::{MAX_BATCH, MAX_IMAGE_BASE64, MAX_PATH, PAGE, apply, list, prepare};
use crate::doc::{Doc, Kind};
use crate::paper::Paper;
use crate::trace::{self, TraceMode};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use craft::trace::Raster;
use serde_json::{Value, json};

fn call(doc: &mut Doc, tool: &str, args: Value) -> Value {
    apply(prepare(tool, args).unwrap(), doc, Paper::default().area()).unwrap()
}

fn rect() -> Value {
    json!({"type":"rect","x":10,"y":20,"width":30,"height":40,"line":"none","fill":"#0da9ff"})
}

#[test]
fn tools_only_read_and_add_artwork() {
    let names: Vec<_> = list().into_iter().map(|t| t["name"].clone()).collect();
    assert_eq!(names, ["get_document", "draw_shapes", "trace_image"]);
    assert!(prepare("send", json!({})).is_err());
    assert!(prepare("get_document", json!({"path":"/tmp/design"})).is_err());
    assert!(prepare("trace_image", json!({"url":"file:///tmp/art.png"})).is_err());
}

#[test]
fn shape_batch_is_one_edit_and_preserves_path_direction() {
    let mut doc = Doc::default();
    call(&mut doc, "draw_shapes", json!({"shapes":[rect()]}));
    let result = call(
        &mut doc,
        "draw_shapes",
        json!({"shapes":[
            {"type":"star","x":50,"y":80,"width":45,"height":45,"rotation":30},
            {"type":"ellipse","x":20,"y":20,"width":22,"height":24},
            {"type":"polygon","sides":7,"x":130,"y":12,"width":14,"height":15},
            {"type":"line","points":[[60,10],[20,10]]},
            {"type":"path","points":[[5,5],[8,10],[0,10]],"closed":true}
        ]}),
    );
    assert_eq!(result["object_count"], 6);
    assert_eq!(result["added"][0]["id"], 2);
    assert_eq!(doc.selected, [2, 3, 4, 5, 6]);
    assert_eq!(doc.undo_depth(), 2);
    assert_eq!(doc.shapes[0].line, None);
    assert_eq!(doc.shapes[0].fill, Some([0x0d, 0xa9, 0xff]));
    assert_eq!(doc.shapes[1].kind, Kind::Star(5));
    assert_eq!(doc.shapes[1].rot, 30.);
    assert_eq!(doc.shapes[2].kind, Kind::Ellipse);
    assert_eq!(doc.shapes[3].kind, Kind::Polygon(7));
    assert_eq!(doc.shapes[4].world()[0], [(60., 10.), (20., 10.)]);
    assert_eq!(
        doc.shapes[5].world()[0],
        [(5., 5.), (8., 10.), (0., 10.), (5., 5.)]
    );
    doc.undo();
    assert_eq!(doc.shapes.len(), 1);
    assert_eq!(doc.selected, [1]);
    doc.redo();
    assert_eq!(doc.selected, [2, 3, 4, 5, 6]);
}

#[test]
fn document_pages_are_read_only_and_bounded() {
    let mut doc = Doc::default();
    call(
        &mut doc,
        "draw_shapes",
        json!({"shapes":vec![rect(); PAGE+1]}),
    );
    let before = doc.revision;
    let first = call(&mut doc, "get_document", json!({}));
    assert_eq!(first["page_mm"], json!({"width":210.0,"height":297.0}));
    assert_eq!(first["objects"][0]["fill"], "#0DA9FF");
    assert_eq!(first["next_offset"], PAGE);
    let next = call(
        &mut doc,
        "get_document",
        json!({"offset":first["next_offset"]}),
    );
    assert_eq!(next["objects"][0]["id"], PAGE + 1);
    assert_eq!(next["objects"][0]["selected"], true);
    assert!(next["next_offset"].is_null());
    assert_eq!(doc.revision, before);
    assert_eq!(doc.undo_depth(), 1);
}

#[test]
fn invalid_batches_never_reach_the_document() {
    for shape in [
        json!({"type":"line","points":[[1,1],[1,1]]}),
        json!({"type":"path","closed":true,"points":[[1,1],[2,3]]}),
        json!({"type":"path","points":vec![[0,0];MAX_PATH+1]}),
        json!({"type":"line","points":[[0,0],[3,2]],"width":2}),
        json!({"type":"polygon","sides":2,"x":0,"y":0,"width":10,"height":10}),
        json!({"type":"rect","x":0,"y":0,"width":0,"height":4}),
        json!({"type":"ellipse","x":0,"y":1,"width":10,"height":4,"fill":"#00f"}),
        json!({"type":"rect","x":0,"y":0,"width":10,"height":4,"cut":true}),
    ] {
        assert!(prepare("draw_shapes", json!({"shapes":[rect(),shape]})).is_err());
    }
    assert!(prepare("draw_shapes", json!({"shapes":[]})).is_err());
    assert!(prepare("draw_shapes", json!({"shapes":vec![rect(); MAX_BATCH+1]})).is_err());
}

fn stencil() -> String {
    let image = Raster::from_fn(100, 100, |x, y| {
        let square = (20..80).contains(&x) && (20..80).contains(&y);
        let hole = (40..60).contains(&x) && (40..60).contains(&y);
        if square && !hole {
            [0, 0, 0, 255]
        } else {
            [255; 4]
        }
    });
    STANDARD.encode(image.encode_png())
}

#[test]
fn both_trace_modes_remain_editable_after_saving() {
    let mut doc = Doc::default();
    let source = stencil();
    let lines = call(
        &mut doc,
        "trace_image",
        json!({"image_base64":source,"width":45,"threshold":160}),
    );
    assert_eq!(lines["added"][0]["contours"], 2);
    let silhouette = call(
        &mut doc,
        "trace_image",
        json!({"image_base64":source,"mode":"silhouette","name":"Tile",
        "x":45,"y":120,"height":60,"fill":"#AACCFF","line":"none","min_contrast":40}),
    );
    assert_eq!(silhouette["added"][0]["contours"], 1);
    assert_eq!(doc.shapes[0].w, 45.);
    assert!((doc.shapes[0].h - 45.).abs() < 1.);
    assert_eq!(doc.shapes[1].h, 60.);
    assert_eq!(doc.shapes[1].fill, Some([0xaa, 0xcc, 0xff]));
    assert_eq!(doc.shapes[1].line, None);
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("vectors.cameo");
    crate::project::write(&path, &doc, Paper::default(), Default::default(), false).unwrap();
    let (restored, ..) = crate::project::read(&path).unwrap();
    let Kind::Trace(mut spec) = restored.shapes[1].kind.clone() else {
        panic!()
    };
    assert_eq!(spec.mode, TraceMode::Silhouettes);
    assert_eq!(spec.min_contrast, 40);
    spec.mode = TraceMode::Lines;
    assert_eq!(trace::outline(&spec).unwrap().len(), 2);
    doc.undo();
    assert_eq!(doc.shapes.len(), 1);
}

#[test]
fn rejects_bad_rasters_options_and_payload_sizes() {
    for args in [
        json!({"image_base64":"%%"}),
        json!({"image_base64":STANDARD.encode(b"wrong format")}),
        json!({"image_base64":STANDARD.encode(b"\x89PNG\r\n\x1a\n")}),
        json!({"image_base64":"A".repeat(MAX_IMAGE_BASE64+1)}),
        json!({"image_base64":stencil(),"threshold":0}),
        json!({"image_base64":stencil(),"smooth":101}),
        json!({"image_base64":stencil(),"mode":"silhouette","invert":true}),
        json!({"image_base64":STANDARD.encode(Raster::from_fn(32,32,|_,_|[255;4]).encode_png())}),
    ] {
        assert!(prepare("trace_image", args).is_err());
    }
}

fn placed_picture() -> crate::doc::Shape {
    let raster = Raster::from_fn(100, 100, |x, y| {
        if (10..30).contains(&x) && (10..50).contains(&y) {
            [0, 0, 0, 255]
        } else {
            [255; 4]
        }
    });
    let picture = crate::picture::PictureSpec::new("Sticker".into(), raster);
    let outline = picture.outline();
    let mut source = crate::doc::Shape::new(7, Kind::Picture(picture), outline).unwrap();
    (source.x, source.y, source.w, source.h) = (10., 20., 100., 50.);
    source.flip_x = true;
    source.rot = 90.;
    source.group.push(12);
    source
}

#[test]
fn placed_trace_stays_aligned_and_leaves_the_print_layer_alone() {
    let picture = placed_picture();
    let mut doc = Doc::from_shapes(vec![picture.clone()]);
    let request = super::prepare_picture(
        json!({"picture_id":7,"mode":"silhouette","min_contrast":48}),
        picture.clone(),
    )
    .unwrap();
    apply(request, &mut doc, Paper::default().area()).unwrap();
    assert_eq!(doc.shapes[0], picture);
    let outline = &doc.shapes[1];
    assert_eq!(outline.id, 13);
    assert!(outline.group.is_empty());
    assert!(outline.is_cut() && !outline.has_artwork());
    assert!(outline.flip_x && !outline.flip_y);
    assert_eq!(outline.rot, 90.);
    // The original centre (20%, 30%) moves to (80%, 30%) when flipped,
    // then rotates clockwise about the placed picture's centre (60,45).
    let (x, y) = outline.center();
    assert!((x - 70.).abs() < 1. && (y - 75.).abs() < 1.);
    assert!((outline.w - 20.).abs() < 1. && (outline.h - 20.).abs() < 1.);
    let Kind::Trace(spec) = &outline.kind else {
        panic!()
    };
    assert_eq!(spec.name, "Sticker");
    assert_eq!(spec.min_contrast, 48);
    doc.undo();
    assert_eq!(doc.shapes, [picture.clone()]);

    let request = super::prepare_picture(
        json!({"picture_id":7,"line":"#aabbcc","fill":"#001122"}),
        picture,
    )
    .unwrap();
    apply(request, &mut doc, Paper::default().area()).unwrap();
    assert_eq!(doc.shapes[1].line, Some([0xaa, 0xbb, 0xcc]));
    assert_eq!(doc.shapes[1].fill, Some([0, 0x11, 0x22]));
}

#[test]
fn placed_trace_rejects_stale_ids_and_conflicting_sources_or_transforms() {
    let picture = placed_picture();
    for args in [
        json!({}),
        json!({"picture_id":8}),
        json!({"picture_id":"7"}),
        json!({"picture_id":7,"image_base64":stencil()}),
        json!({"picture_id":7,"name":"Other"}),
        json!({"picture_id":7,"x":10}),
        json!({"picture_id":7,"height":40}),
        json!({"picture_id":7,"rotation":0}),
    ] {
        assert!(super::prepare_picture(args, picture.clone()).is_err());
    }
    let rect = crate::doc::Shape::drawn(7, Kind::Rect, 10., 20., 30., 40.);
    assert!(super::prepare_picture(json!({"picture_id":7}), rect).is_err());
}

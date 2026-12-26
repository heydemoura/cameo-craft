use super::*;
use std::f64::consts::PI;

/// Group codes and values as `code value` pairs separated by semicolons.
fn file(units: Option<u8>, layers: &str, blocks: &str, entities: &str) -> Vec<u8> {
    let units = units.map(|code| format!("9 $INSUNITS;70 {code};")).unwrap_or_default();
    let pairs = format!(
        "0 SECTION;2 HEADER;9 $ACADVER;1 AC1015;{units}0 ENDSEC;\
         0 SECTION;2 TABLES;0 TABLE;2 LAYER;{layers}0 ENDTAB;0 ENDSEC;\
         0 SECTION;2 BLOCKS;{blocks}0 ENDSEC;0 SECTION;2 ENTITIES;{entities}0 ENDSEC;0 EOF"
    );
    pairs.split(';').map(|pair| {
        let (code, value) = pair.trim().split_once(' ').unwrap();
        format!("{code}\n{value}\n")
    }).collect::<String>().into_bytes()
}

fn read(entities: &str) -> Import {
    inspect(&file(Some(4), "", "", entities), None).unwrap().import
}

fn area(contour: &Contour) -> f64 {
    contour.windows(2).map(|w| w[0].0 * w[1].1 - w[1].0 * w[0].1).sum::<f64>().abs() / 2.0
}

fn near(a: f64, b: f64) {
    assert!((a - b).abs() < 0.05, "{a} is not {b}");
}

/// Chords run inside the curve, so the area is a little small.
fn encloses(contour: &Contour, expected: f64) {
    let found = area(contour);
    assert!(found <= expected && found > expected * 0.995, "{found} is not {expected}");
}

const RED_SQUARE: &str = "0 LWPOLYLINE;8 0;62 1;90 4;70 1;10 0;20 0;10 20;20 0;10 20;20 20;10 0;20 20;";

#[test]
fn loose_lines_and_arcs_that_meet_become_one_closed_path() {
    // A 40 × 20 slot with round ends, out of order and with one line backwards.
    let import = read(
        "0 LINE;8 0;10 10;20 0;11 30;21 0;\
         0 LINE;8 0;10 10;20 20;11 30;21 20;\
         0 ARC;8 0;10 30;20 10;40 10;50 270;51 90;\
         0 ARC;8 0;10 10;20 10;40 10;50 90;51 270;\
         0 LINE;8 0;10 10;20 30;11 30;21 30;",
    );
    assert_eq!(import.objects.len(), 2);
    let slot = &import.objects[0].contours[0];
    assert_eq!(slot.first(), slot.last());
    encloses(slot, 400.0 + PI * 100.0);
    near(import.size_mm.0, 40.0);
    near(import.size_mm.1, 30.0);
    // Y points down on the page: the loose line drawn highest is at the top.
    assert_eq!(import.objects[1].contours[0].iter().map(|p| p.1).fold(0.0, f64::max), 0.0);
}

#[test]
fn a_corner_where_three_lines_meet_stays_split() {
    let import = read("0 LINE;8 0;10 0;20 0;11 5;21 5;0 LINE;8 0;10 5;20 5;11 9;21 5;0 LINE;8 0;10 5;20 5;11 5;21 9;");
    assert_eq!(import.objects.len(), 3);
}

#[test]
fn layers_become_groups_with_their_colours() {
    let layers = "0 LAYER;2 Cut;70 0;62 1;0 LAYER;2 Fold;70 0;62 5;0 LAYER;2 Notes;70 0;62 -3;0 LAYER;2 Ice;70 1;62 3;";
    let circle = |layer: &str, x: i32| format!("0 CIRCLE;8 {layer};10 {x};20 0;40 5;");
    let entities = [circle("Cut", 0), circle("Fold", 20), circle("cut", 40), circle("Notes", 90), circle("Ice", 90), circle("Defpoints", 90)].concat();
    let import = inspect(&file(Some(4), layers, "", &entities), None).unwrap().import;
    assert_eq!(import.groups, ["Cut", "Fold"]);
    let found: Vec<_> = import.objects.iter().map(|object| (object.stroke.unwrap(), object.groups[0])).collect();
    assert_eq!(found, [([255, 0, 0], 0), ([255, 0, 0], 0), ([0, 0, 255], 1)]);
    near(import.size_mm.0, 50.0);
    assert!(import.warnings.iter().any(|warning| warning.contains("Hidden layers")));
    encloses(&import.objects[0].contours[0], PI * 25.0);
}

#[test]
fn blocks_are_scaled_turned_repeated_and_take_the_colour_of_their_insert() {
    let layers = "0 LAYER;2 Holes;70 0;62 3;";
    // The base point is the lower left corner, away from the block's origin.
    let blocks = "0 BLOCK;8 0;2 Tab;70 0;10 1;20 1;\
        0 LWPOLYLINE;8 0;90 4;70 1;10 1;20 1;10 5;20 1;10 5;20 3;10 1;20 3;\
        0 CIRCLE;8 0;62 0;10 3;20 2;40 0.5;0 ENDBLK;8 0;";
    let entities = "0 INSERT;8 Holes;62 6;2 TAB;10 0;20 0;41 2;42 2;50 90;70 2;44 10;";
    let import = inspect(&file(Some(4), layers, blocks, entities), None).unwrap().import;
    assert_eq!(import.groups, ["Tab", "Tab"]);
    assert_eq!(import.objects.len(), 4);
    assert_eq!(import.objects[0].stroke, Some([0, 255, 0]));
    assert_eq!(import.objects[1].stroke, Some([255, 0, 255]));
    assert_eq!(import.objects.iter().map(|object| object.groups[0]).collect::<Vec<_>>(), [0, 0, 1, 1]);
    // 8 × 4 turned upright, and a copy 10 mm along the turned row.
    near(import.size_mm.0, 4.0);
    near(import.size_mm.1, 18.0);
}

#[test]
fn a_block_that_contains_itself_ends_with_an_error_or_a_warning() {
    let blocks = "0 BLOCK;8 0;2 Loop;70 0;10 0;20 0;0 INSERT;8 0;2 Loop;10 1;20 0;70 9;71 9;44 1;45 1;0 ENDBLK;8 0;";
    assert_eq!(inspect(&file(Some(4), "", blocks, "0 INSERT;8 0;2 Loop;10 0;20 0;"), None).err().as_deref(), Some(TOO_DETAILED));
    let once = blocks.replace("70 9;71 9;", "");
    let import = inspect(&file(Some(4), "", &once, "0 INSERT;8 0;2 Loop;10 0;20 0;"), None).unwrap().import;
    assert!(import.objects.is_empty() && import.warnings.contains(UNSUPPORTED));
}

#[test]
fn curves_follow_bulges_ellipses_splines_and_mirrored_planes() {
    // A bulge of 1 is a half circle, to the right of the segment.
    let bulge = read("0 LWPOLYLINE;8 0;90 2;70 1;10 0;20 0;42 1;10 10;20 0;42 1;");
    encloses(&bulge.objects[0].contours[0], PI * 25.0);
    let old = read("0 POLYLINE;8 0;66 1;70 1;0 VERTEX;8 0;10 0;20 0;42 1;0 VERTEX;8 0;10 10;20 0;42 1;0 SEQEND;8 0;");
    encloses(&old.objects[0].contours[0], PI * 25.0);

    let ellipse = read("0 ELLIPSE;8 0;10 0;20 0;11 10;21 0;40 0.5;41 0;42 6.283185307179586;");
    encloses(&ellipse.objects[0].contours[0], PI * 50.0);
    near(ellipse.size_mm.1, 10.0);

    // One Bézier span from (0,0) to (30,0) that peaks at 15.
    let spline = read("0 SPLINE;8 0;70 8;71 3;72 8;73 4;40 0;40 0;40 0;40 0;40 1;40 1;40 1;40 1;10 0;20 0;10 0;20 20;10 30;20 20;10 30;20 0;");
    near(spline.size_mm.0, 30.0);
    near(spline.size_mm.1, 15.0);
    let fit = read("0 SPLINE;8 0;70 8;71 3;74 3;11 0;21 0;11 10;21 5;11 20;21 0;");
    near(fit.size_mm.0, 20.0);

    // Extrusion −Z mirrors X, so this quarter runs from the left to the top.
    let mirrored = read("0 ARC;8 0;10 0;20 0;40 10;50 0;51 90;210 0;220 0;230 -1;0 LINE;8 0;62 1;10 0;20 0;11 10;21 0;");
    near(mirrored.size_mm.0, 20.0);
}

#[test]
fn a_solid_hatch_fills_its_outline_instead_of_cutting_it_twice() {
    let hatch = |solid: u8, points: &str| format!("0 HATCH;8 0;62 5;10 0;20 0;30 0;2 X;70 {solid};71 0;91 1;92 3;72 0;73 1;93 4;{points}97 0;75 1;76 1;98 0;");
    let square = "10 0;20 0;10 20;20 0;10 20;20 20;10 0;20 20;";
    let import = read(&format!("{}{RED_SQUARE}", hatch(1, square)));
    assert_eq!(import.objects.len(), 1);
    assert_eq!((import.objects[0].fill, import.objects[0].stroke), (Some([0, 0, 255]), Some([255, 0, 0])));
    assert_eq!(import.outlines.len(), 1);

    let pattern = read(&format!("{RED_SQUARE}{}", hatch(0, square)));
    assert_eq!((pattern.objects.len(), pattern.objects[0].fill), (1, None));
    assert!(pattern.warnings.iter().any(|warning| warning.contains("Hatch patterns")));

    let alone = read(&hatch(1, square));
    assert_eq!((alone.objects.len(), alone.objects[0].fill, alone.objects[0].stroke), (1, Some([0, 0, 255]), None));
}

#[test]
fn units_come_from_the_file_or_the_person() {
    for (code, side) in [(1, 508.0), (4, 20.0), (5, 200.0)] {
        let drawing = inspect(&file(Some(code), "", "", RED_SQUARE), Some(3.0)).unwrap();
        assert!(!drawing.unitless);
        near(drawing.import.size_mm.0, side);
    }
    for units in [None, Some(0)] {
        let bytes = file(units, "", "", RED_SQUARE);
        let drawing = inspect(&bytes, None).unwrap();
        assert!(drawing.unitless);
        near(drawing.import.size_mm.0, 20.0);
        near(inspect(&bytes, Some(25.4)).unwrap().import.size_mm.0, 508.0);
    }
}

#[test]
fn omissions_are_named_and_damaged_files_are_refused() {
    let import = read("0 TEXT;8 0;10 0;20 0;40 5;1 Label;0 LINE;8 0;67 1;10 0;20 0;11 5;21 5;0 3DSOLID;8 0;0 CIRCLE;8 0;10 0;20 0;40 0;");
    assert!(import.objects.is_empty() && import.outlines.is_empty());
    for issue in ["Text", "Paper layouts", "can’t be cut", "damaged"] {
        assert!(import.warnings.iter().any(|warning| warning.contains(issue)), "{issue}: {:?}", import.warnings);
    }
    assert!(inspect(b"not a drawing", None).is_err());
    assert!(inspect(b"", None).is_err());
}

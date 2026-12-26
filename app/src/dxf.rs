//! DXF drawings as editable outlines in millimetres.
//!
//! Craft's DXF reader, the one CADCraft uses, supplies the typed entities. This maps the plan view of
//! model space onto the same import the SVG dialog shows: layers and blocks become
//! groups, and segments drawn end to end become one path the cutter can follow.

use std::collections::{BTreeSet, HashMap};

use cameo5a::svg::{Import, Object};
use craft::dxf::model::{
    self, Block, Color, Document, Entity, EntityKind, EntityRecord, Hatch, HatchEdge, HatchPath, Insert, Layer, Spline, aci,
};

use crate::doc::{Contour, Pt, Rgb, bounds};

/// Longest distance between a curve and its chords.
const TOLERANCE: f64 = 0.01;
/// End points this close are one corner. Cutters resolve 0.05 mm.
const JOIN: f64 = 0.02;
const MAX_DEPTH: usize = 16;
const MAX_POINTS: usize = 2_000_000;
const MAX_ENTITIES: usize = 500_000;

const UNSUPPORTED: &str = "Some CAD objects can’t be cut and are omitted.";
const TEXT: &str = "Text, dimensions and leaders are omitted. Convert text to paths in the source editor first.";
const TOO_DETAILED: &str = "The drawing is too detailed to import. Export only the parts to cut.";

pub(crate) struct Drawing {
    pub import: Import,
    /// The file doesn't name its units, so `import` counts one unit as one millimetre.
    pub unitless: bool,
}

/// `unit` is the length of one drawing unit in mm, for files that don't name their units.
pub(crate) fn inspect(bytes: &[u8], unit: Option<f64>) -> Result<Drawing, String> {
    let tags = craft::dxf::parse(bytes).map_err(|error| error.to_string())?;
    let document = Document::read(&tags);
    let named = unit_mm(document.header.insunits());
    let scale = named.or(unit).unwrap_or(1.0);
    let mut reader = Reader {
        layers: document.layers().into_iter().map(|layer| (layer.name.to_lowercase(), layer)).collect(),
        blocks: document.blocks.iter().map(|block| (block.name.trim().to_lowercase(), block)).collect(),
        layer_groups: HashMap::new(),
        groups: Vec::new(),
        found: Vec::new(),
        hatches: Vec::new(),
        warnings: BTreeSet::new(),
        points: 0,
        entities: 0,
    };
    // CAD drawings point Y up. The page points it down.
    let plan = Affine([scale, 0.0, 0.0, -scale, 0.0, 0.0]);
    for record in &document.entities {
        if record.paper_space() {
            if record.kind != "VIEWPORT" {
                reader.warnings.insert("Paper layouts are omitted. Only the model is imported.");
            }
            continue;
        }
        reader.visit(record, plan, &Scope::default())?;
    }
    Ok(Drawing { import: reader.finish()?, unitless: named.is_none() })
}

/// `$INSUNITS` in millimetres.
fn unit_mm(code: i64) -> Option<f64> {
    const SURVEY_FOOT: f64 = 1_200_000.0 / 3937.0;
    Some(match code {
        1 => 25.4,
        2 => 304.8,
        3 => 1_609_344.0,
        4 => 1.0,
        5 => 10.0,
        6 => 1e3,
        7 => 1e6,
        8 => 25.4e-6,
        9 => 0.0254,
        10 => 914.4,
        11 => 1e-7,
        12 => 1e-6,
        13 => 1e-3,
        14 => 100.0,
        15 => 1e4,
        16 => 1e5,
        21 => SURVEY_FOOT,
        22 => SURVEY_FOOT / 12.0,
        23 => SURVEY_FOOT * 3.0,
        24 => SURVEY_FOOT * 5280.0,
        _ => return None,
    })
}

/// x' = a·x + c·y + e, y' = b·x + d·y + f.
#[derive(Clone, Copy)]
struct Affine([f64; 6]);

impl Affine {
    fn apply(self, (x, y): Pt) -> Pt {
        let [a, b, c, d, e, f] = self.0;
        (a * x + c * y + e, b * x + d * y + f)
    }

    /// `inner` first, then `self`.
    fn then(self, inner: Self) -> Self {
        let [a, b, c, d, ..] = self.0;
        let [ia, ib, ic, id, ie, jf] = inner.0;
        let (e, f) = self.apply((ie, jf));
        Self([a * ia + c * ib, b * ia + d * ib, a * ic + c * id, b * ic + d * id, e, f])
    }

    /// The plan of an entity's own coordinate system, at height `z` in it.
    fn object_plane(normal: model::Point, z: f64) -> Self {
        let [x, y, n] = model::ocs_axes(normal);
        Self([x[0], x[1], y[0], y[1], n[0] * z, n[1] * z])
    }

    /// An upper bound on how much a length grows.
    fn growth(self) -> f64 {
        let [a, b, c, d, ..] = self.0;
        (a * a + b * b + c * c + d * d).sqrt()
    }
}

/// What the parts of a block take from the insert that places them.
#[derive(Clone, Default)]
struct Scope {
    layer: Option<String>,
    colour: Option<Rgb>,
    groups: Vec<usize>,
    depth: usize,
}

struct Group {
    name: String,
    layer: bool,
}

struct Reader<'a> {
    layers: HashMap<String, Layer>,
    blocks: HashMap<String, &'a Block<'a>>,
    layer_groups: HashMap<String, usize>,
    groups: Vec<Group>,
    found: Vec<Object>,
    /// Fills wait until the outlines they cover are complete.
    hatches: Vec<Object>,
    warnings: BTreeSet<&'static str>,
    points: usize,
    entities: usize,
}

impl Reader<'_> {
    fn visit(&mut self, record: &EntityRecord<'_>, transform: Affine, scope: &Scope) -> Result<(), String> {
        self.entities += 1;
        if self.entities > MAX_ENTITIES {
            return Err(TOO_DETAILED.into());
        }
        let Entity { common, kind } = Entity::read(record);
        // Parts on layer 0 of a block belong to the layer of its insert.
        let layer_name = match &scope.layer {
            Some(name) if common.layer.trim() == "0" => name.clone(),
            _ => common.layer.trim().to_owned(),
        };
        let layer = self.layers.get(&layer_name.to_lowercase());
        let shown = layer.is_none_or(|layer| layer.on && !layer.frozen) && !layer_name.eq_ignore_ascii_case("Defpoints");
        // Turning off an insert's layer leaves the parts on other layers visible. Freezing it hides them all.
        let frozen = layer.is_some_and(|layer| layer.frozen);
        let hidden = if matches!(kind, EntityKind::Insert(_)) { frozen } else { !shown };
        if !common.visible || hidden {
            self.warnings.insert("Hidden layers and objects are omitted.");
            return Ok(());
        }
        let colour = match common.color {
            Color::ByLayer => layer.map_or([0; 3], |layer| rgb(layer.color).unwrap_or_default()),
            Color::ByBlock => scope.colour.unwrap_or_default(),
            own => rgb(own).unwrap_or_default(),
        };
        let mut groups = scope.groups.clone();
        if groups.is_empty() {
            let next = self.groups.len();
            let index = *self.layer_groups.entry(layer_name.to_lowercase()).or_insert(next);
            if index == next {
                self.groups.push(Group { name: layer_name.clone(), layer: true });
            }
            groups.push(index);
        }
        if let EntityKind::Insert(insert) = &kind {
            let scope = Scope { layer: Some(layer_name), colour: Some(colour), groups, depth: scope.depth };
            return self.insert(insert, transform.then(Affine::object_plane(common.extrusion, insert.insert[2])), scope);
        }
        let plane = |z: f64| transform.then(Affine::object_plane(common.extrusion, z));
        let mut contours = Vec::new();
        let mut fill = None;
        let name = match &kind {
            EntityKind::Line { start, end } => {
                contours.push(vec![flat(*start), flat(*end)].into_iter().map(|p| transform.apply(p)).collect());
                "Line"
            }
            EntityKind::Circle { center, radius } => {
                contours.push(arc(plane(center[2]), flat(*center), *radius, 0.0, std::f64::consts::TAU));
                "Circle"
            }
            EntityKind::Arc { center, radius, start_angle, end_angle } => {
                let start = start_angle.to_radians();
                contours.push(arc(plane(center[2]), flat(*center), *radius, start, sweep(start, end_angle.to_radians())));
                "Arc"
            }
            EntityKind::Ellipse { center, major, ratio, start, end } => {
                // The minor axis is a quarter turn from the major around the extrusion.
                let [_, _, n] = model::ocs_axes(common.extrusion);
                let minor = (n[1] * major[2] - n[2] * major[1], n[2] * major[0] - n[0] * major[2]);
                contours.push(ellipse(transform, flat(*center), flat(*major), (minor.0 * ratio, minor.1 * ratio), *start, sweep(*start, *end)));
                "Ellipse"
            }
            EntityKind::LwPolyline(line) => {
                contours.push(polyline(plane(line.elevation), line.vertices.iter().map(|v| ((v.x, v.y), v.bulge)), line.closed));
                "Polyline"
            }
            EntityKind::Polyline(line) if !line.is_mesh() && !line.is_polyface() => {
                let map = if line.is_3d() { transform } else { plane(line.elevation) };
                let vertices = line.vertices.iter().filter(|v| !v.is_face() && !v.is_spline_frame());
                contours.push(polyline(map, vertices.map(|v| (flat(v.location), v.bulge)), line.closed()));
                "Polyline"
            }
            EntityKind::Spline(curve) => {
                contours.extend(spline(transform, curve));
                "Curve"
            }
            EntityKind::Helix(helix) => {
                contours.extend(spline(transform, &helix.spline));
                "Curve"
            }
            EntityKind::Solid { corners } | EntityKind::Trace { corners } => {
                // The file stores these corners in a zigzag.
                let map = plane(corners[0][2]);
                contours.push([0, 1, 3, 2, 0].map(|i| map.apply(flat(corners[i]))).into());
                fill = Some(colour);
                "Solid"
            }
            EntityKind::Face3d { corners, .. } => {
                contours.push([0, 1, 2, 3, 0].map(|i| transform.apply(flat(corners[i]))).into());
                "Face"
            }
            EntityKind::Hatch(hatch) => {
                contours.extend(hatch_loops(plane(hatch.elevation), hatch));
                if hatch.solid {
                    fill = Some(colour);
                } else {
                    self.warnings.insert("Hatch patterns are omitted. Their boundaries stay.");
                }
                "Fill"
            }
            EntityKind::Text(_) | EntityKind::MText(_) | EntityKind::AttDef(_) | EntityKind::Dimension(_) | EntityKind::Leader(_)
            | EntityKind::MLeader(_) | EntityKind::Table(_) | EntityKind::Tolerance { .. } => {
                self.warnings.insert(TEXT);
                return Ok(());
            }
            EntityKind::Image(_) => {
                self.warnings.insert("Images are omitted.");
                return Ok(());
            }
            EntityKind::Viewport(_) | EntityKind::Point { .. } | EntityKind::Ray { .. } | EntityKind::XLine { .. } => return Ok(()),
            _ => {
                self.warnings.insert(UNSUPPORTED);
                return Ok(());
            }
        };
        let read = contours.len();
        contours.iter_mut().for_each(|contour| contour.dedup_by(|a, b| distance(*a, *b) < 1e-6));
        contours.retain(|c| c.len() > 1 && c.iter().all(|&(x, y)| x.abs() < 1e9 && y.abs() < 1e9));
        if contours.len() < read.max(1) {
            self.warnings.insert("Empty or damaged objects are omitted.");
        }
        self.points += contours.iter().map(Vec::len).sum::<usize>();
        if self.points > MAX_POINTS {
            return Err(TOO_DETAILED.into());
        }
        if contours.is_empty() {
            return Ok(());
        }
        let stroke = fill.is_none().then_some(colour);
        let object = Object { name: name.into(), contours, fill, stroke, groups };
        if matches!(kind, EntityKind::Hatch(_)) { self.hatches.push(object) } else { self.found.push(object) }
        Ok(())
    }

    fn insert(&mut self, insert: &Insert, plane: Affine, mut scope: Scope) -> Result<(), String> {
        let Some(&block) = self.blocks.get(&insert.block.trim().to_lowercase()).filter(|block| !block.is_xref()) else {
            self.warnings.insert("Blocks from other files are omitted.");
            return Ok(());
        };
        if scope.depth >= MAX_DEPTH {
            self.warnings.insert(UNSUPPORTED);
            return Ok(());
        }
        scope.depth += 1;
        if !insert.attribs.is_empty() {
            self.warnings.insert(TEXT);
        }
        // Generated names such as *U12 mean nothing to the reader.
        let name = if block.name.starts_with('*') { "Block" } else { block.name.trim() };
        let base = block.base();
        let [x, y, _] = insert.insert;
        let [sx, sy, _] = insert.scale;
        let (sin, cos) = insert.rotation.to_radians().sin_cos();
        let placed = plane.then(Affine([cos, sin, -sin, cos, x, y]));
        let outer = scope.groups.clone();
        for row in 0..insert.rows.max(1) {
            for column in 0..insert.columns.max(1) {
                self.entities += 1;
                if self.entities > MAX_ENTITIES {
                    return Err(TOO_DETAILED.into());
                }
                scope.groups = outer.clone();
                scope.groups.push(self.groups.len());
                self.groups.push(Group { name: name.into(), layer: false });
                let (dx, dy) = (column as f64 * insert.column_spacing, row as f64 * insert.row_spacing);
                let copy = placed.then(Affine([sx, 0.0, 0.0, sy, dx - base[0] * sx, dy - base[1] * sy]));
                for part in &block.entities {
                    self.visit(part, copy, &scope)?;
                }
            }
        }
        Ok(())
    }

    fn finish(mut self) -> Result<Import, String> {
        let mut objects = join(std::mem::take(&mut self.found));
        self.cover(&mut objects);
        // Keep each layer together. Files often alternate between them.
        objects.sort_by_key(|object| object.groups.first().copied());

        let mut members = vec![0; self.groups.len()];
        objects.iter().flat_map(|object| &object.groups).for_each(|&group| members[group] += 1);
        let layers = self.groups.iter().zip(&members).filter(|(group, members)| group.layer && **members > 0).count();
        let mut names = Vec::new();
        let kept: Vec<_> = self.groups.into_iter().zip(members).map(|(group, members)| {
            // One layer says nothing, nor does a group around a single object.
            let keep = members > 0 && if group.layer { layers > 1 } else { members > 1 };
            keep.then(|| {
                names.push(group.name);
                names.len() - 1
            })
        }).collect();
        for object in &mut objects {
            object.groups = object.groups.iter().filter_map(|&group| kept[group]).collect();
        }

        let mut outlines: Vec<_> = objects.iter().flat_map(|object| object.contours.iter().cloned()).collect();
        let mut size_mm = (0.0, 0.0);
        if let Some(((x0, y0), (x1, y1))) = bounds(&outlines) {
            size_mm = (x1 - x0, y1 - y0);
            // Drawings can sit anywhere in the CAD plane. Start this one at the corner.
            for point in objects.iter_mut().flat_map(|object| &mut object.contours).chain(&mut outlines).flatten() {
                *point = (point.0 - x0, point.1 - y0);
            }
        }
        Ok(Import { size_mm, outlines, objects, groups: names, warnings: self.warnings })
    }

    /// A hatch repeats the outline it fills, which would cut it twice. Merge the pair.
    fn cover(&mut self, objects: &mut Vec<Object>) {
        for mut hatch in std::mem::take(&mut self.hatches) {
            let covered: Vec<_> = (0..objects.len()).filter(|&i| {
                objects[i].fill.is_none() && matches!(&objects[i].contours[..], [outline] if closed(outline)
                    && hatch.contours.iter().any(|edge| same_outline(edge, outline)))
            }).collect();
            let Some(&first) = covered.first() else {
                if hatch.fill.is_none() {
                    hatch.name = "Hatch outline".into();
                }
                objects.push(hatch);
                continue;
            };
            if hatch.fill.is_none() {
                continue;
            }
            if covered.iter().any(|&i| objects[i].groups != objects[first].groups || objects[i].stroke != objects[first].stroke) {
                self.warnings.insert("Fills that span several layers or colours are omitted. Their outlines stay.");
                continue;
            }
            hatch.stroke = objects[first].stroke;
            hatch.groups = objects[first].groups.clone();
            hatch.name = objects[first].name.clone();
            objects[first] = hatch;
            for &i in covered[1..].iter().rev() {
                objects.remove(i);
            }
        }
    }
}

fn flat([x, y, _]: model::Point) -> Pt {
    (x, y)
}

fn distance(a: Pt, b: Pt) -> f64 {
    (a.0 - b.0).hypot(a.1 - b.1)
}

fn closed(contour: &Contour) -> bool {
    contour.len() > 3 && contour.first() == contour.last()
}

fn same_outline(a: &Contour, b: &Contour) -> bool {
    let near = |a: Pt, b: Pt| distance(a, b) < 0.1;
    let length = |c: &Contour| c.windows(2).map(|w| distance(w[0], w[1])).sum::<f64>();
    let area = |c: &Contour| c.windows(2).map(|w| w[0].0 * w[1].1 - w[1].0 * w[0].1).sum::<f64>().abs() / 2.0;
    let box_of = |c: &Contour| bounds(std::slice::from_ref(c));
    box_of(a).zip(box_of(b)).is_some_and(|((a0, a1), (b0, b1))| near(a0, b0) && near(a1, b1)) && {
        let (la, lb) = (length(a), length(b));
        (la - lb).abs() < 0.01 * la.max(lb) && (area(a) - area(b)).abs() < 0.1 * la.max(lb)
    }
}

/// Index 7 is white on a dark drawing area and black on paper.
fn rgb(colour: Color) -> Option<Rgb> {
    let colour = match colour {
        Color::Index(index) => aci::rgb(index),
        Color::Rgb(colour) => colour,
        Color::ByLayer | Color::ByBlock => return None,
    };
    Some(if colour == [255; 3] { [0; 3] } else { colour })
}

/// Counterclockwise from `start` to `end`. Equal ends mean the full turn.
fn sweep(start: f64, end: f64) -> f64 {
    let turn = (end - start).rem_euclid(std::f64::consts::TAU);
    if turn < 1e-9 { std::f64::consts::TAU } else { turn }
}

fn arc(map: Affine, centre: Pt, radius: f64, start: f64, sweep: f64) -> Contour {
    ellipse(map, centre, (radius, 0.0), (0.0, radius), start, sweep)
}

fn ellipse(map: Affine, centre: Pt, major: Pt, minor: Pt, start: f64, sweep: f64) -> Contour {
    let radius = major.0.hypot(major.1).max(minor.0.hypot(minor.1)) * map.growth();
    if !(radius.is_finite() && radius > 0.0 && start.is_finite() && sweep.is_finite()) {
        return Vec::new();
    }
    let step = 2.0 * (1.0 - (TOLERANCE / radius).min(0.3)).acos();
    let count = (sweep.abs() / step).ceil().clamp(2.0, 20_000.0) as usize;
    let mut out: Contour = (0..=count).map(|i| {
        let (sin, cos) = (start + sweep * i as f64 / count as f64).sin_cos();
        map.apply((centre.0 + major.0 * cos + minor.0 * sin, centre.1 + major.1 * cos + minor.1 * sin))
    }).collect();
    if (sweep.abs() - std::f64::consts::TAU).abs() < 1e-6 {
        out[count] = out[0];
    }
    out
}

/// Each vertex carries the bulge of the segment after it: the tangent of a quarter of its angle.
fn polyline(map: Affine, vertices: impl Iterator<Item = (Pt, f64)>, closed: bool) -> Contour {
    let mut vertices: Vec<_> = vertices.collect();
    if closed && vertices.len() > 1 {
        vertices.push((vertices[0].0, 0.0));
    }
    let mut out: Contour = vertices.first().map(|&(p, _)| map.apply(p)).into_iter().collect();
    for pair in vertices.windows(2) {
        let ((a, bulge), (b, _)) = (pair[0], pair[1]);
        let chord = (b.0 - a.0, b.1 - a.1);
        if bulge.is_finite() && bulge.abs() > 1e-9 && chord != (0.0, 0.0) {
            let k = (1.0 - bulge * bulge) / (4.0 * bulge);
            let centre = ((a.0 + b.0) / 2.0 - chord.1 * k, (a.1 + b.1) / 2.0 + chord.0 * k);
            let start = (a.1 - centre.1).atan2(a.0 - centre.0);
            let curve = arc(map, centre, distance(a, centre), start, 4.0 * bulge.atan());
            out.extend(curve.into_iter().skip(1));
            out.pop();
        }
        out.push(map.apply(b));
    }
    out
}

fn spline(map: Affine, curve: &Spline) -> Option<Contour> {
    let control: Vec<_> = curve.control.iter().copied().map(flat).collect();
    let mut out = usize::try_from(curve.degree).ok().and_then(|degree| nurbs(map, degree, &curve.knots, &control, &curve.weights))
        .or_else(|| through(map, &curve.fit.iter().copied().map(flat).collect::<Vec<_>>(), curve.flags & 1 != 0))?;
    if curve.flags & 1 != 0 && out.first() != out.last() {
        out.push(out[0]);
    }
    Some(out)
}

/// Chords for a span whose control points are `points`.
fn chords(map: Affine, points: &[Pt]) -> usize {
    let length: f64 = points.windows(2).map(|w| distance(map.apply(w[0]), map.apply(w[1]))).sum();
    (length / 0.4).ceil().clamp(4.0, 4096.0) as usize
}

fn nurbs(map: Affine, degree: usize, knots: &[f64], control: &[Pt], weights: &[f64]) -> Option<Contour> {
    let n = control.len();
    if !(1..=11).contains(&degree) || n <= degree || knots.len() != n + degree + 1
        || knots.windows(2).any(|w| !(w[0] <= w[1])) || !control.iter().all(|p| p.0.is_finite() && p.1.is_finite())
    {
        return None;
    }
    let weighted = weights.len() == n && weights.iter().all(|w| w.is_finite() && *w > 0.0);
    let point = |span: usize, t: f64| {
        let mut p: Vec<[f64; 3]> = (span - degree..=span).map(|i| {
            let w = if weighted { weights[i] } else { 1.0 };
            [control[i].0 * w, control[i].1 * w, w]
        }).collect();
        for level in 1..=degree {
            for j in (level..=degree).rev() {
                let (low, high) = (knots[span - degree + j], knots[span + 1 + j - level]);
                let k = if high > low { (t - low) / (high - low) } else { 0.0 };
                p[j] = std::array::from_fn(|axis| p[j - 1][axis] * (1.0 - k) + p[j][axis] * k);
            }
        }
        let [x, y, w] = p[degree];
        map.apply((x / w, y / w))
    };
    let mut out = Vec::new();
    for span in (degree..n).filter(|&span| knots[span + 1] > knots[span]) {
        if out.is_empty() {
            out.push(point(span, knots[span]));
        }
        let count = if degree == 1 { 1 } else { chords(map, &control[span - degree..=span]) };
        let (low, high) = (knots[span], knots[span + 1]);
        out.extend((1..=count).map(|i| point(span, low + (high - low) * i as f64 / count as f64)));
        if out.len() > MAX_POINTS {
            return None;
        }
    }
    (out.len() > 1).then_some(out)
}

/// A smooth curve through the points of a spline saved without control points.
fn through(map: Affine, points: &[Pt], closed: bool) -> Option<Contour> {
    let n = points.len() as isize;
    if n < 2 {
        return None;
    }
    let at = |i: isize| points[if closed { i.rem_euclid(n) } else { i.clamp(0, n - 1) } as usize];
    let mut out = vec![map.apply(points[0])];
    for i in 0..if closed { n } else { n - 1 } {
        let [p0, p1, p2, p3] = [at(i - 1), at(i), at(i + 1), at(i + 2)];
        let count = chords(map, &[p1, p2]);
        out.extend((1..=count).map(|step| {
            let t = step as f64 / count as f64;
            let axis = |a: f64, b: f64, c: f64, d: f64| {
                b + 0.5 * t * (c - a + t * (2.0 * a - 5.0 * b + 4.0 * c - d + t * (3.0 * (b - c) + d - a)))
            };
            map.apply((axis(p0.0, p1.0, p2.0, p3.0), axis(p0.1, p1.1, p2.1, p3.1)))
        }));
    }
    Some(out)
}

fn hatch_loops(map: Affine, hatch: &Hatch) -> Vec<Contour> {
    let mut loops = Vec::new();
    // Flag 8 marks the clearing around text.
    for edge_loop in hatch.loops.iter().filter(|edge_loop| edge_loop.flags & 8 == 0) {
        let mut contour = match &edge_loop.path {
            HatchPath::Polyline { vertices, .. } => polyline(map, vertices.iter().map(|&[x, y, bulge]| ((x, y), bulge)), true),
            HatchPath::Edges(edges) => {
                let mut out: Contour = Vec::new();
                for edge in edges {
                    let mut part = hatch_edge(map, edge);
                    // Some files store an edge backwards.
                    if let (Some(&end), Some(&first), Some(&last)) = (out.last(), part.first(), part.last())
                        && distance(end, last) < distance(end, first)
                    {
                        part.reverse();
                    }
                    out.extend(part);
                }
                out
            }
        };
        contour.dedup_by(|a, b| distance(*a, *b) < 1e-6);
        if contour.len() > 2 && contour.first() != contour.last() {
            if distance(contour[0], contour[contour.len() - 1]) < JOIN {
                contour.pop();
            }
            contour.push(contour[0]);
        }
        loops.push(contour);
    }
    loops
}

fn hatch_edge(map: Affine, edge: &HatchEdge) -> Contour {
    // Clockwise edges measure their angles clockwise.
    let turn = |start: f64, end: f64, ccw: bool| {
        let (start, sweep) = (start.to_radians(), sweep(start.to_radians(), end.to_radians()));
        if ccw { (start, sweep) } else { (-start, -sweep) }
    };
    match edge {
        HatchEdge::Line { start, end } => [*start, *end].map(|[x, y]| map.apply((x, y))).into(),
        HatchEdge::Arc { center: [x, y], radius, start_angle, end_angle, ccw } => {
            let (start, sweep) = turn(*start_angle, *end_angle, *ccw);
            arc(map, (*x, *y), *radius, start, sweep)
        }
        HatchEdge::Ellipse { center: [x, y], major: [mx, my], ratio, start_angle, end_angle, ccw } => {
            let (start, sweep) = turn(*start_angle, *end_angle, *ccw);
            ellipse(map, (*x, *y), (*mx, *my), (-my * ratio, mx * ratio), start, sweep)
        }
        HatchEdge::Spline { degree, knots, control, weights, fit, .. } => {
            let points = |list: &[[f64; 2]]| list.iter().map(|&[x, y]| (x, y)).collect::<Vec<_>>();
            usize::try_from(*degree).ok().and_then(|degree| nurbs(map, degree, knots, &points(control), weights))
                .or_else(|| through(map, &points(fit), false)).unwrap_or_default()
        }
    }
}

/// Joins open paths of one layer, block and colour that meet end to end. A corner where
/// three or more paths meet is ambiguous and stays split.
fn join(objects: Vec<Object>) -> Vec<Object> {
    let mut objects: Vec<Option<Object>> = objects.into_iter().map(Some).collect();
    let mut sets: HashMap<(Vec<usize>, Option<Rgb>), Vec<usize>> = HashMap::new();
    for (i, object) in objects.iter_mut().enumerate() {
        let Some(object) = object else { continue };
        let [contour] = &mut object.contours[..] else { continue };
        if contour.first() == contour.last() {
            continue;
        }
        if contour.len() > 3 && distance(contour[0], contour[contour.len() - 1]) <= JOIN {
            let last = contour.len() - 1;
            contour[last] = contour[0];
            continue;
        }
        sets.entry((object.groups.clone(), object.stroke)).or_default().push(i);
    }
    for set in sets.into_values() {
        let mut corners = Corners::default();
        let ends: Vec<[usize; 2]> = set.iter().map(|&i| {
            let contour = &objects[i].as_ref().unwrap().contours[0];
            [corners.at(contour[0]), corners.at(contour[contour.len() - 1])]
        }).collect();
        let mut meeting = vec![Vec::new(); corners.points.len()];
        for (path, corner) in ends.iter().enumerate().flat_map(|(path, ends)| ends.map(|corner| (path, corner))) {
            meeting[corner].push(path);
        }
        let mut used = vec![false; set.len()];
        // Chains start at a loose end. Only closed loops are left for the second round.
        for loops in [false, true] {
            for start in 0..set.len() {
                let Some(side) = [0, 1].into_iter().find(|&side| loops || meeting[ends[start][side]].len() != 2) else { continue };
                if std::mem::replace(&mut used[start], true) {
                    continue;
                }
                let mut path = objects[set[start]].take().unwrap();
                if side == 1 {
                    path.contours[0].reverse();
                }
                let first = ends[start][side];
                let mut corner = ends[start][1 - side];
                let mut joined = false;
                while let [a, b] = meeting[corner][..] {
                    let Some(next) = [a, b].into_iter().find(|&next| !used[next]) else { break };
                    used[next] = true;
                    let mut part = objects[set[next]].take().unwrap().contours.remove(0);
                    if ends[next][0] != corner {
                        part.reverse();
                    }
                    corner = if ends[next][0] == corner { ends[next][1] } else { ends[next][0] };
                    path.contours[0].extend(part.into_iter().skip(1));
                    joined = true;
                }
                if joined {
                    path.name = "Path".into();
                    let last = path.contours[0].len() - 1;
                    if corner == first && last > 2 {
                        path.contours[0][last] = path.contours[0][0];
                    }
                }
                objects[set[start]] = Some(path);
            }
        }
    }
    objects.into_iter().flatten().collect()
}

#[derive(Default)]
struct Corners {
    points: Vec<Pt>,
    cells: HashMap<(i64, i64), Vec<usize>>,
}

impl Corners {
    fn at(&mut self, point: Pt) -> usize {
        let cell = ((point.0 / JOIN).floor() as i64, (point.1 / JOIN).floor() as i64);
        for x in cell.0 - 1..=cell.0 + 1 {
            for y in cell.1 - 1..=cell.1 + 1 {
                let near = self.cells.get(&(x, y)).into_iter().flatten().find(|&&i| distance(self.points[i], point) <= JOIN);
                if let Some(&corner) = near {
                    return corner;
                }
            }
        }
        self.points.push(point);
        self.cells.entry(cell).or_default().push(self.points.len() - 1);
        self.points.len() - 1
    }
}

#[cfg(test)]
mod tests;

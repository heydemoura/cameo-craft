//! Additive design tools. The protocol worker checks every input and traces
//! raster data before the UI thread allocates IDs or changes the undo stack.

use base64::{Engine as _, engine::general_purpose::STANDARD};
use craft::trace::Raster;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};

use crate::doc::{Contour, Doc, Kind, Output, Pt, Rgb, Shape};
use crate::trace::{self, TraceMode, TraceSpec};

const MAX_BATCH: usize = 128;
const MAX_PATH: usize = 4096;
const MAX_IMAGE_BASE64: usize = (4 * 1024 * 1024usize).div_ceil(3) * 4;
const MAX_MM: f64 = 5080.;
const PAGE: usize = 100;

pub(crate) fn list() -> Vec<Value> {
    let coordinate = json!({"type":"number","minimum":-MAX_MM,"maximum":MAX_MM});
    let length = json!({"type":"number","exclusiveMinimum":0,"maximum":MAX_MM});
    let ink = json!({"type":"string","pattern":"^(#[a-fA-F0-9]{6}|none)$"});
    let common = json!({
        "x":coordinate, "y":coordinate, "width":length, "height":length,
        "rotation":{"type":"number","minimum":-360,"maximum":360,"description":"Clockwise degrees around the centre."},
        "fill":ink, "line":ink
    });
    let mut shape = common.clone();
    shape["type"] =
        json!({"type":"string","enum":["rect","ellipse","star","polygon","line","path"]});
    shape["sides"] = json!({"type":"integer","minimum":3,"maximum":100,"description":"Star points (default 5) or polygon sides (default 6)."});
    shape["points"] = json!({"type":"array","minItems":2,"maxItems":MAX_PATH,
        "items":{"type":"array","minItems":2,"maxItems":2,"items":coordinate},
        "description":"Absolute [x, y] pairs in mm. Use two for a line."});
    shape["closed"] =
        json!({"type":"boolean","description":"Join the last point of a path to the first."});

    let mut image = common;
    image["picture_id"] = json!({"type":"integer","minimum":1,
        "description":"ID of a placed picture from get_document. Keeps the picture's position, size, rotation and flips."});
    image["image_base64"] = json!({"type":"string","minLength":1,"maxLength":MAX_IMAGE_BASE64,
        "description":"Standard base64 of a PNG or JPEG up to 4 MiB. No data URL prefix."});
    image["name"] = json!({"type":"string","minLength":1,"maxLength":80});
    image["mode"] = json!({"type":"string","enum":["lines","silhouette"],"default":"lines"});
    image["threshold"] = json!({"type":"integer","minimum":1,"maximum":254,"description":"Darkness cutoff for lines. Default 128."});
    image["invert"] = json!({"type":"boolean","description":"Trace light parts in lines mode."});
    image["min_contrast"] = json!({"type":"integer","minimum":1,"maximum":254,"description":"Contrast against background in silhouette mode."});
    image["noise"] = json!({"type":"integer","minimum":0,"maximum":500,"description":"Ignore smaller specks in pixels. Default 25."});
    image["smooth"] = json!({"type":"number","minimum":0,"maximum":100,"default":50});

    vec![
        json!({
            "name":"get_document",
            "description":"Inspect page size, revision and editable objects in drawing order, 100 per call. All coordinates are mm from the page's top left, right and down. Boxes are before rotation.",
            "inputSchema":{"type":"object","properties":{"offset":{"type":"integer","minimum":0,"default":0}},"additionalProperties":false},
            "annotations":{"readOnlyHint":true,"openWorldHint":false}
        }),
        json!({
            "name":"draw_shapes",
            "description":"Add editable shapes in order as one undo step. Supply x, y, width and height in mm for each box shape, or absolute points for a line or path. Origin is top left. Fill and line accept #RRGGBB or none. Defaults to no fill and dark ink.",
            "inputSchema":{"type":"object","properties":{"shapes":{"type":"array","minItems":1,"maxItems":MAX_BATCH,
                "items":{"type":"object","properties":shape,"required":["type"],"additionalProperties":false}}},
                "required":["shapes"],"additionalProperties":false},
            "annotations":{"readOnlyHint":false,"destructiveHint":false,"idempotentHint":false,"openWorldHint":false}
        }),
        json!({
            "name":"trace_image",
            "description":"Create an editable trace from either image_base64 or picture_id. Lines include interior details. Silhouette follows outer edges. Placed pictures get an aligned outline with no ink by default. Only inline images accept name, position, size and rotation. Inline x and y default to 10 mm. Set one dimension to preserve proportions or omit both for a 100 mm long edge. Fill and line take #RRGGBB or none.",
            "inputSchema":{"type":"object","properties":image,"additionalProperties":false},
            "annotations":{"readOnlyHint":false,"destructiveHint":false,"idempotentHint":false,"openWorldHint":false}
        }),
    ]
}

pub(crate) enum Request {
    Document { offset: usize },
    Add(Vec<Shape>),
}

// Consume fields belonging to the chosen geometry or trace mode only. This
// catches typos and incompatible options instead of silently ignoring them.
struct Args(Map<String, Value>);

impl Args {
    fn new(value: Value) -> Result<Self, String> {
        match value {
            Value::Object(map) => Ok(Self(map)),
            _ => Err("Expected an object".into()),
        }
    }

    fn take<T: DeserializeOwned>(&mut self, key: &str) -> Result<Option<T>, String> {
        self.0
            .remove(key)
            .map(|v| serde_json::from_value(v).map_err(|_| format!("Invalid {key}")))
            .transpose()
    }

    fn require<T: DeserializeOwned>(&mut self, key: &str) -> Result<T, String> {
        self.take(key)?.ok_or_else(|| format!("Missing {key}"))
    }

    fn finish(self) -> Result<(), String> {
        if let Some(key) = self.0.keys().next() {
            return Err(format!("Unexpected argument {:.60}", key));
        }
        Ok(())
    }

    fn style(mut self, mut shape: Shape) -> Result<Shape, String> {
        shape.rot = self.take("rotation")?.unwrap_or(0.);
        if shape.rot.abs() > 360. {
            return Err("Rotation must be between -360 and 360 degrees".into());
        }
        self.paint(shape)
    }

    fn paint(mut self, mut shape: Shape) -> Result<Shape, String> {
        if let Some(fill) = self.take::<String>("fill")? {
            shape.fill = color(&fill)?;
        }
        if let Some(line) = self.take::<String>("line")? {
            shape.line = color(&line)?;
        }
        self.finish()?;
        Ok(shape)
    }
}

fn color(value: &str) -> Result<Option<Rgb>, String> {
    if value == "none" {
        return Ok(None);
    }
    if let Some(hex) = value.strip_prefix('#')
        && hex.len() == 6
        && hex.bytes().all(|b| b.is_ascii_hexdigit())
        && let Ok(rgb) = u32::from_str_radix(hex, 16)
    {
        let [_, r, g, b] = rgb.to_be_bytes();
        return Ok(Some([r, g, b]));
    }
    Err("Use #RRGGBB or none for fill and line".into())
}

fn check_box(x: f64, y: f64, w: f64, h: f64) -> Result<(), String> {
    if x.abs() > MAX_MM || y.abs() > MAX_MM || !(w > 0. && h > 0. && w <= MAX_MM && h <= MAX_MM) {
        return Err("Use coordinates within ±5080 mm and positive sizes up to 5080 mm".into());
    }
    Ok(())
}

fn draw(value: Value) -> Result<Shape, String> {
    let mut args = Args::new(value)?;
    let ty = args.require::<String>("type")?;
    let shape = if matches!(ty.as_str(), "line" | "path") {
        let line = ty == "line";
        let mut points: Vec<Pt> = args.require("points")?;
        if !(2..=MAX_PATH).contains(&points.len()) || (line && points.len() != 2) {
            return Err("Provide two points for a line or 2–4096 points for a path".into());
        }
        if points
            .iter()
            .any(|(x, y)| x.abs() > MAX_MM || y.abs() > MAX_MM)
        {
            return Err("Use points within ±5080 mm".into());
        }
        points.dedup();
        if points.len() < 2 {
            return Err("A path needs two distinct points".into());
        }
        if !line && args.take("closed")?.unwrap_or(false) && points.first() != points.last() {
            points.push(points[0]);
        }
        if points.first() == points.last() && points.len() < 4 {
            return Err("A closed path needs three distinct points".into());
        }
        let kind = if line {
            Kind::Line
        } else {
            Kind::Path("Path".into())
        };
        Shape::new(0, kind, vec![points]).ok_or("Missing outline")?
    } else {
        let kind = match ty.as_str() {
            "rect" => Kind::Rect,
            "ellipse" => Kind::Ellipse,
            "star" | "polygon" => {
                let star = ty == "star";
                let n = args.take("sides")?.unwrap_or(if star { 5 } else { 6 });
                if !(3..=100).contains(&n) {
                    return Err("Use 3–100 polygon sides or star points".into());
                }
                if star {
                    Kind::Star(n)
                } else {
                    Kind::Polygon(n)
                }
            }
            _ => return Err("Use rect, ellipse, star, polygon, line or path".into()),
        };
        let (x, y) = (args.require("x")?, args.require("y")?);
        let (w, h) = (args.require("width")?, args.require("height")?);
        check_box(x, y, w, h)?;
        Shape::drawn(0, kind, x, y, w, h)
    };
    args.style(shape)
}

fn trace_raster(
    args: &mut Args,
    name: String,
    raw: &Raster,
) -> Result<(TraceSpec, Vec<Contour>), String> {
    let mode = match args.take::<String>("mode")?.as_deref() {
        None | Some("lines") => TraceMode::Lines,
        Some("silhouette") => TraceMode::Silhouettes,
        _ => return Err("Use lines or silhouette".into()),
    };
    let mut spec = TraceSpec::new(name, raw, mode);
    match mode {
        TraceMode::Lines => {
            spec.threshold = args.take("threshold")?.unwrap_or(spec.threshold);
            spec.invert = args.take("invert")?.unwrap_or(spec.invert);
        }
        TraceMode::Silhouettes => {
            spec.min_contrast = args.take("min_contrast")?.unwrap_or(spec.min_contrast);
        }
    }
    spec.noise = args.take("noise")?.unwrap_or(spec.noise);
    spec.smooth = args.take("smooth")?.unwrap_or(spec.smooth);
    if !(1..=254).contains(&spec.threshold) || !(1..=254).contains(&spec.min_contrast) {
        return Err("Use a threshold or minimum contrast between 1 and 254".into());
    }
    if spec.noise > 500 || !(0.0..=100.).contains(&spec.smooth) {
        return Err("Use noise from 0 to 500 pixels and smooth from 0 to 100".into());
    }
    let contours = trace::outline(&spec).map_err(|e| e.to_string())?;
    Ok((spec, contours))
}

/// Trace a snapshot without disclosing pixels or altering the original print
/// layer. The UI checks the document revision before adding the result.
pub(crate) fn prepare_picture(args: Value, mut source: Shape) -> Result<Request, String> {
    let mut args = Args::new(args)?;
    let id: u64 = args.require("picture_id")?;
    if id == 0 || id != source.id {
        return Err("Use the ID of a placed picture from get_document".into());
    }
    if [
        "image_base64",
        "name",
        "x",
        "y",
        "width",
        "height",
        "rotation",
    ]
    .iter()
    .any(|key| args.0.contains_key(*key))
    {
        return Err("A picture_id trace uses the existing picture, name and placement".into());
    }
    let Kind::Picture(p) = &source.kind else {
        return Err("Only a placed picture can be traced by ID".into());
    };
    let (spec, contours) = trace_raster(&mut args, p.name.clone(), &p.picture.0)?;
    source.retrace(spec, contours);
    if source.w <= 0. || source.h <= 0. {
        return Err("The trace has no area".into());
    }
    source.id = 0;
    source.group.clear();
    source.output = Output::Cut;
    source.fill = None;
    source.line = None;
    Ok(Request::Add(vec![args.paint(source)?]))
}

fn trace_image(mut args: Args) -> Result<Shape, String> {
    let encoded: String = args.require("image_base64")?;
    if encoded.len() > MAX_IMAGE_BASE64 {
        return Err("Provide a PNG or JPEG up to 4 MiB".into());
    }
    let bytes = STANDARD
        .decode(encoded)
        .map_err(|_| "Invalid image_base64")?;
    if bytes.len() > 4 * 1024 * 1024
        || !(bytes.starts_with(b"\x89PNG\r\n\x1a\n") || bytes.starts_with(&[0xff, 0xd8, 0xff]))
    {
        return Err("Provide a PNG or JPEG up to 4 MiB".into());
    }
    let name = args.take("name")?.unwrap_or_else(|| "Image".to_owned());
    if name.trim().is_empty() || name.chars().count() > 80 || name.chars().any(char::is_control) {
        return Err("Use a name of 1–80 printable characters".into());
    }
    // Raster::decode enforces the trace library's pixel and allocation limits
    // before decompression. TraceSpec keeps a reduced copy for later edits.
    let raw = Raster::decode(&bytes).map_err(|e| e.to_string())?;
    let (spec, contours) = trace_raster(&mut args, name, &raw)?;
    let mut shape = Shape::new(0, Kind::Trace(spec), contours).ok_or("Empty trace")?;
    if shape.w <= 0. || shape.h <= 0. {
        return Err("The trace has no area".into());
    }
    let (w, h) = match (args.take::<f64>("width")?, args.take::<f64>("height")?) {
        (Some(w), Some(h)) => (w, h),
        (Some(w), None) => (w, w * shape.h / shape.w),
        (None, Some(h)) => (h * shape.w / shape.h, h),
        (None, None) => {
            let scale = 100. / shape.w.max(shape.h);
            (shape.w * scale, shape.h * scale)
        }
    };
    let x = args.take("x")?.unwrap_or(10.);
    let y = args.take("y")?.unwrap_or(10.);
    check_box(x, y, w, h)?;
    (shape.x, shape.y, shape.w, shape.h) = (x, y, w, h);
    args.style(shape)
}

pub(crate) fn prepare(name: &str, args: Value) -> Result<Request, String> {
    let mut args = Args::new(args)?;
    match name {
        "get_document" => {
            let offset = args.take("offset")?.unwrap_or(0);
            args.finish()?;
            Ok(Request::Document { offset })
        }
        "draw_shapes" => {
            let shapes: Vec<Value> = args.require("shapes")?;
            args.finish()?;
            if !(1..=MAX_BATCH).contains(&shapes.len()) {
                return Err(format!("Provide 1–{MAX_BATCH} shapes"));
            }
            let shapes = shapes
                .into_iter()
                .enumerate()
                .map(|(i, v)| draw(v).map_err(|e| format!("shapes[{i}]: {e}")))
                .collect::<Result<Vec<_>, _>>()?;
            Ok(Request::Add(shapes))
        }
        "trace_image" => Ok(Request::Add(vec![trace_image(args)?])),
        _ => Err("Unknown design tool".into()),
    }
}

fn summary(s: &Shape, selected: bool) -> Value {
    let ty = match s.kind {
        Kind::Rect => "rect",
        Kind::Ellipse => "ellipse",
        Kind::Line => "line",
        Kind::Polygon(_) => "polygon",
        Kind::Star(_) => "star",
        Kind::Path(_) => "path",
        Kind::Trace(_) => "trace",
        Kind::Imported(_) => "import",
        Kind::Text(_) => "text",
        Kind::Picture(_) => "picture",
    };
    let paint = |rgb: Option<Rgb>| {
        rgb.map_or_else(
            || "none".into(),
            |[r, g, b]| format!("#{r:02X}{g:02X}{b:02X}"),
        )
    };
    json!({
        "id":s.id,"type":ty,"name":s.name().chars().take(100).collect::<String>(),
        "x":s.x,"y":s.y,"width":s.w,"height":s.h,"rotation":s.rot,
        "fill":paint(s.fill),"line":paint(s.line),"contours":s.base.len(),"selected":selected
    })
}

pub(crate) fn apply(request: Request, doc: &mut Doc, page_mm: Pt) -> Result<Value, String> {
    match request {
        Request::Document { offset } => {
            let objects: Vec<_> = doc
                .shapes
                .iter()
                .skip(offset)
                .take(PAGE)
                .map(|s| summary(s, doc.is_selected(s.id)))
                .collect();
            let next = offset + objects.len();
            Ok(json!({"page_mm":{"width":page_mm.0,"height":page_mm.1},
                "revision":doc.revision,"object_count":doc.shapes.len(),"objects":objects,
                "next_offset":(next<doc.shapes.len()).then_some(next)}))
        }
        Request::Add(mut shapes) => {
            if shapes.is_empty() {
                return Err("No shapes to add".into());
            }
            for shape in &mut shapes {
                shape.id = doc.next_id();
            }
            let added: Vec<_> = shapes.iter().map(|s| summary(s, true)).collect();
            doc.checkpoint();
            doc.push_selected(shapes);
            Ok(json!({"added":added,"object_count":doc.shapes.len(),"revision":doc.revision}))
        }
    }
}

#[cfg(test)]
mod tests;

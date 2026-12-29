//! SVG geometry in physical millimetres for outline and editable imports.

use crate::job::Contour;
use anyhow::{Context, Result, ensure};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::io::Read;
use usvg::tiny_skia_path::{PathSegment, Point};

const PX_TO_MM: f64 = 25.4 / 96.0;

/// Only outlines are read. Without a resolver a drawing can't make the program open other files or network paths.
fn options() -> usvg::Options<'static> {
    usvg::Options {
        image_href_resolver: usvg::ImageHrefResolver {
            resolve_data: Box::new(|_, _, _| None),
            resolve_string: Box::new(|_, _| None),
        },
        ..Default::default()
    }
}

/// The most a gzipped drawing may unpack to: a few kilobytes can otherwise be made to fill the memory.
const MAX_SVG: u64 = 128 << 20;

/// The text of a drawing, plain or gzipped.
fn unpacked(data: Vec<u8>, max: u64) -> Result<Vec<u8>> {
    if !data.starts_with(&[0x1f, 0x8b]) {
        return Ok(data);
    }
    let mut text = Vec::new();
    flate2::read::GzDecoder::new(&data[..]).take(max + 1).read_to_end(&mut text).context("unpacking SVG")?;
    ensure!(text.len() as u64 <= max, "This drawing is too large");
    Ok(text)
}

pub fn load(path: &std::path::Path, tolerance_mm: f64, offset_mm: (f64, f64)) -> Result<Vec<Contour>> {
    let data = unpacked(std::fs::read(path).with_context(|| format!("reading {}", path.display()))?, MAX_SVG)?;
    let tree = usvg::Tree::from_data(&data, &options()).context("parsing SVG")?;
    let mut out = vec![];
    walk(tree.root(), tolerance_mm, offset_mm, &mut out);
    Ok(out)
}

fn walk(g: &usvg::Group, tol: f64, off: (f64, f64), out: &mut Vec<Contour>) {
    for node in g.children() {
        match node {
            usvg::Node::Group(g) => walk(g, tol, off, out),
            usvg::Node::Path(p) => flatten_path(p, tol, off, out),
            _ => {}
        }
    }
}

fn flatten_path(path: &usvg::Path, tol: f64, off: (f64, f64), out: &mut Vec<Contour>) {
    let transform = path.abs_transform();
    let map = |mut pt: Point| {
        transform.map_point(&mut pt);
        (pt.x as f64 * PX_TO_MM + off.0, pt.y as f64 * PX_TO_MM + off.1)
    };
    flatten(path.data(), tol, map, out);
}

type Rgb = [u8; 3];

#[derive(Debug)]
pub struct Object {
    pub name: String,
    pub contours: Vec<Contour>,
    pub fill: Option<Rgb>,
    pub stroke: Option<Rgb>,
    pub groups: Vec<usize>,
}

pub struct Import {
    pub size_mm: (f64, f64),
    pub outlines: Vec<Contour>,
    pub objects: Vec<Object>,
    pub groups: Vec<String>,
    pub warnings: BTreeSet<&'static str>,
}

pub fn inspect(path: &std::path::Path, tolerance_mm: f64) -> Result<Import> {
    let data = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
    inspect_data(data, tolerance_mm)
}

/// `inspect` for a drawing already in memory, plain or gzipped.
pub fn inspect_data(data: Vec<u8>, tolerance_mm: f64) -> Result<Import> {
    let data = unpacked(data, MAX_SVG)?;
    inspect_xml(std::str::from_utf8(&data).context("SVG text is not UTF-8")?, tolerance_mm)
}

fn inspect_xml(text: &str, tol: f64) -> Result<Import> {
    let xml = usvg::roxmltree::Document::parse_with_options(text, usvg::roxmltree::ParsingOptions {
        allow_dtd: true,
        ..Default::default()
    }).context("reading SVG elements")?;
    let tree = usvg::Tree::from_xmltree(&xml, &options()).context("parsing SVG paths")?;
    let mut import = Import {
        size_mm: (f64::from(tree.size().width()) * PX_TO_MM, f64::from(tree.size().height()) * PX_TO_MM),
        outlines: Vec::new(),
        objects: Vec::new(),
        groups: Vec::new(),
        warnings: BTreeSet::new(),
    };
    let elements: Vec<_> = xml.descendants().filter(|node| node.is_element()).collect();
    let ids: HashSet<_> = elements.iter().filter_map(|node| node.attribute("id")).collect();
    let mut titles = HashMap::new();
    for node in elements {
        let title = node.children().find(|child| child.has_tag_name("title"))
            .and_then(|child| child.text())
            // Inkscape names its layers here and gives them ids such as layer1.
            .or_else(|| node.attribute(("http://www.inkscape.org/namespaces/inkscape", "label")))
            .filter(|title| !title.trim().is_empty());
        if let (Some(id), Some(title)) = (node.attribute("id"), title) {
            titles.insert(id, title);
        }
        match node.tag_name().name() {
            "text" | "textPath" => { import.warnings.insert("Text is omitted. Convert it to paths in the source editor first."); }
            "image" | "foreignObject" => { import.warnings.insert("Images and embedded content are omitted."); }
            "use" if node.attribute("href").or_else(|| node.attribute(("http://www.w3.org/1999/xlink", "href")))
                .and_then(|href| href.strip_prefix('#')).is_none_or(|id| !ids.contains(id)) =>
            {
                import.warnings.insert("Some linked elements are external or missing and are omitted.");
            }
            _ => {}
        }
    }
    let root = viewport_contents(&tree, xml.root_element()).unwrap_or(tree.root());
    editable_tree(root, tol, &titles, &mut Vec::new(), &mut import);
    Ok(import)
}

/// usvg wraps a nonidentity viewBox transform in a group. Its geometry is
/// already mapped by abs_transform, so the wrapper is not an editable layer.
fn viewport_contents<'a>(tree: &'a usvg::Tree, svg: usvg::roxmltree::Node<'_, '_>) -> Option<&'a usvg::Group> {
    let [usvg::Node::Group(group)] = tree.root().children() else { return None };
    if !group.id().is_empty() || group.transform().is_identity() {
        return None;
    }
    let view: Vec<f32> = svg.attribute("viewBox")?.split(|ch: char| ch.is_ascii_whitespace() || ch == ',')
        .filter(|part| !part.is_empty()).map(str::parse).collect::<Result<_, _>>().ok()?;
    let [x, y, w, h] = view[..] else { return None };
    let mut aspect = svg.attribute("preserveAspectRatio").unwrap_or("").split_ascii_whitespace();
    let align = match aspect.next() {
        Some("defer") => aspect.next().unwrap_or("xMidYMid"),
        align => align.unwrap_or("xMidYMid"),
    };
    let size = tree.size();
    let (sx, sy) = (size.width() / w, size.height() / h);
    let (sx, sy) = if align == "none" { (sx, sy) } else {
        let scale = if aspect.next() == Some("slice") { sx.max(sy) } else { sx.min(sy) };
        (scale, scale)
    };
    let aligned = |space: f32, min: &str, max: &str| {
        if align == "none" || align.contains(min) { 0.0 } else if align.contains(max) { space } else { space / 2.0 }
    };
    let tx = -x * sx + aligned(size.width() - w * sx, "xMin", "xMax");
    let ty = -y * sy + aligned(size.height() - h * sy, "YMin", "YMax");
    let mapped = usvg::tiny_skia_path::Transform::from_row(sx, 0.0, 0.0, sy, tx, ty);
    (group.transform() == mapped).then_some(group)
}

fn editable_tree(
    group: &usvg::Group, tol: f64, titles: &HashMap<&str, &str>, groups: &mut Vec<usize>, import: &mut Import,
) {
    if group.clip_path().is_some() || group.mask().is_some() || !group.filters().is_empty()
        || group.opacity().get() < 1.0 || group.blend_mode() != usvg::BlendMode::Normal
    {
        import.warnings.insert("Clips, masks, filters and blending are omitted. Paths use their full outlines.");
    }
    for node in group.children() {
        match node {
            usvg::Node::Group(child) => {
                let index = import.groups.len();
                let name = titles.get(child.id()).copied().unwrap_or(child.id());
                import.groups.push(name.to_owned());
                groups.push(index);
                let before = import.objects.len();
                editable_tree(child, tol, titles, groups, import);
                groups.pop();
                if import.objects.len() == before {
                    import.groups.truncate(index);
                }
            }
            usvg::Node::Path(path) => {
                let mut contours = Vec::new();
                flatten_path(path, tol, (0.0, 0.0), &mut contours);
                import.outlines.extend(contours.iter().cloned());
                if !path.is_visible() {
                    import.warnings.insert("Hidden paths are omitted from editable artwork.");
                    continue;
                }
                if contours.is_empty() {
                    continue;
                }
                let solid = |paint: &usvg::Paint| match paint {
                    usvg::Paint::Color(c) => Some([c.red, c.green, c.blue]),
                    _ => None,
                };
                let fill = path.fill().and_then(|fill| solid(fill.paint()));
                let stroke = path.stroke().and_then(|stroke| solid(stroke.paint()));
                if (path.fill().is_some() && fill.is_none()) || (path.stroke().is_some() && stroke.is_none()) {
                    import.warnings.insert("Gradients and patterns become paths without those colours.");
                }
                if path.fill().is_some_and(|f| f.opacity().get() < 1.0)
                    || path.stroke().is_some_and(|s| s.opacity().get() < 1.0)
                {
                    import.warnings.insert("Partially transparent paints become opaque in editable artwork.");
                }
                if path.stroke().is_some() {
                    import.warnings.insert("Strokes keep solid colours and use Cameo Craft’s standard line width and style.");
                }
                if fill.is_some() && contours.iter().any(|c| c.first() != c.last()) {
                    import.warnings.insert("Open contours stay open. Only closed contours show a fill.");
                }
                if contours.len() > 1 && path.fill().is_some_and(|f| f.rule() == usvg::FillRule::NonZero) {
                    import.warnings.insert("Compound fills use even-odd rules. Overlapping sections may look different.");
                }
                let name = titles.get(path.id()).copied().unwrap_or(path.id());
                import.objects.push(Object { name: name.to_owned(), contours, fill, stroke, groups: groups.clone() });
            }
            _ => {}
        }
    }
}

fn flatten(path: &usvg::tiny_skia_path::Path, tol: f64, map: impl Fn(Point) -> (f64, f64), out: &mut Vec<Contour>) {
    let mut cur: Contour = vec![];
    let mut start = Point::zero();
    let mut last = Point::zero();
    let push = |cur: &mut Contour, out: &mut Vec<Contour>| {
        if cur.len() >= 2 {
            out.push(std::mem::take(cur));
        } else {
            cur.clear();
        }
    };
    for seg in path.segments() {
        match seg {
            PathSegment::MoveTo(p) => {
                push(&mut cur, out);
                cur.push(map(p));
                start = p;
                last = p;
            }
            PathSegment::LineTo(p) => {
                cur.push(map(p));
                last = p;
            }
            PathSegment::QuadTo(c, p) => {
                let n = steps(&[last, c, p].map(&map), tol);
                for i in 1..=n {
                    let t = i as f32 / n as f32;
                    let u = 1.0 - t;
                    cur.push(map(Point::from_xy(
                        u * u * last.x + 2.0 * u * t * c.x + t * t * p.x,
                        u * u * last.y + 2.0 * u * t * c.y + t * t * p.y,
                    )));
                }
                last = p;
            }
            PathSegment::CubicTo(c1, c2, p) => {
                let n = steps(&[last, c1, c2, p].map(&map), tol);
                for i in 1..=n {
                    let t = i as f32 / n as f32;
                    let u = 1.0 - t;
                    let (a, b, c, d) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
                    cur.push(map(Point::from_xy(
                        a * last.x + b * c1.x + c * c2.x + d * p.x,
                        a * last.y + b * c1.y + c * c2.y + d * p.y,
                    )));
                }
                last = p;
            }
            PathSegment::Close => {
                cur.push(map(start));
                last = start;
            }
        }
    }
    push(&mut cur, out);
}

/// Segment count from control-polygon length (conservative, cheap).
fn steps(pts: &[(f64, f64)], tol_mm: f64) -> usize {
    let len_mm: f64 = pts.windows(2).map(|w| (w[0].0 - w[1].0).hypot(w[0].1 - w[1].1)).sum();
    ((len_mm / (tol_mm * 8.0).max(0.05)).ceil() as usize).clamp(2, 512)
}

#[cfg(test)]
mod tests {
    #[test]
    fn square_in_mm() {
        let dir = std::env::temp_dir().join("cameo5a-test.svg");
        std::fs::write(&dir, r#"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="100mm" viewBox="0 0 100 100">
            <rect x="10" y="10" width="20" height="20" fill="none" stroke="black"/></svg>"#).unwrap();
        let cs = super::load(&dir, 0.1, (0.0, 0.0)).unwrap();
        assert_eq!(cs.len(), 1);
        let c = &cs[0];
        assert!((c[0].0 - 10.0).abs() < 0.01 && (c[0].1 - 10.0).abs() < 0.01, "{c:?}");
        assert!(c.iter().any(|p| (p.0 - 30.0).abs() < 0.01 && (p.1 - 30.0).abs() < 0.01));
    }

    #[test]
    fn inkscape_layers_keep_their_names() {
        let import = super::inspect_xml(r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:inkscape="http://www.inkscape.org/namespaces/inkscape"
            width="9mm" height="9mm" viewBox="0 0 9 9"><g id="layer1" inkscape:groupmode="layer" inkscape:label="Kiss cut"><path d="M1 1H5V5Z"/></g></svg>"#, 0.05).unwrap();
        assert_eq!(import.groups, ["Kiss cut"]);
    }

    #[test]
    fn a_gzipped_drawing_has_a_size_limit() {
        use std::io::Write;
        let text = br#"<svg xmlns="http://www.w3.org/2000/svg" width="9mm" height="9mm" viewBox="0 0 9 9"><path d="M1 1H5V5Z"/></svg>"#;
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        gz.write_all(text).unwrap();
        let gz = gz.finish().unwrap();
        assert_eq!(super::unpacked(gz.clone(), text.len() as u64).unwrap(), text);
        assert!(super::unpacked(gz, text.len() as u64 - 1).is_err());
        assert_eq!(super::unpacked(text.to_vec(), 1).unwrap(), text);
    }
}

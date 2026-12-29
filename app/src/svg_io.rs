//! The desktop SVG and DXF choices share one parsed import and keep its size in mm.

use std::collections::{BTreeSet, HashSet};
use std::fmt::Write as _;
use std::path::Path;

use cameo5a::svg::Import;
use craft::ui::dialog::{PromptChoice, StandardPrompt};
use craft::ui::sections::DialogRole;

use crate::doc::{Contour, Doc, Kind, Pt, Rgb, Shape};
use crate::layers::{Layer, MAX_NAME};
use crate::Studio;

/// Drawings that open as editable outlines.
pub(super) const DRAWINGS: [&str; 3] = ["svg", "svgz", "dxf"];

pub(super) struct PendingImport {
    name: String,
    format: &'static str,
    drawing: Import,
    /// A DXF that doesn't name its units, waiting for a choice.
    unitless: Option<Vec<u8>>,
}

impl PendingImport {
    pub(super) fn open(path: &Path) -> Result<Self, String> {
        let dxf = path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("dxf"));
        let format = if dxf { "DXF" } else { "SVG" };
        let name = path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_else(|| format.into());
        if !dxf {
            let drawing = crate::sys::fs::read(path).map_err(anyhow::Error::from)
                .and_then(|data| cameo5a::svg::inspect_data(data, 0.05))
                .map_err(|err| format!("Couldn’t open the SVG. {err:#}"))?;
            return Ok(Self { name, format, drawing, unitless: None });
        }
        let read = || {
            let bytes = crate::sys::fs::read(path).map_err(|err| err.to_string())?;
            crate::dxf::inspect(&bytes, None).map(|drawing| (drawing, bytes))
        };
        let (drawing, bytes) = read().map_err(|err| format!("Couldn’t open the DXF. {err}"))?;
        let ask = drawing.unitless && !drawing.import.outlines.is_empty();
        Ok(Self { name, format, drawing: drawing.import, unitless: ask.then_some(bytes) })
    }

    pub(super) fn prompt(&self, page: Pt) -> StandardPrompt {
        let Import { size_mm: (w, h), objects, groups, warnings, outlines } = &self.drawing;
        let title = format!("Import {}", self.format);
        if self.unitless.is_some() {
            return StandardPrompt::custom(self.name.clone()).title(title)
                .paragraph("This drawing doesn’t say which units it uses. Which size is right?")
                .paragraph(format!("Millimetres · {w:.2} × {h:.2} mm"))
                .paragraph(format!("Inches · {w:.2} × {h:.2} in ({:.2} × {:.2} mm)", w * 25.4, h * 25.4))
                .button(PromptChoice::Cancel, "Cancel").button(PromptChoice::Alternate, "Inches")
                .alternate_role(DialogRole::Alternative).button(PromptChoice::Proceed, "Millimetres");
        }
        if outlines.is_empty() {
            let mut prompt = StandardPrompt::custom(self.name.clone()).title(title)
                .paragraph(format!("This {} has no paths to import.", self.format));
            if !warnings.is_empty() {
                prompt = prompt.paragraph(warnings.iter().copied().collect::<Vec<_>>().join(" "));
            }
            return prompt.button(PromptChoice::Cancel, "Close");
        }
        let mut prompt = StandardPrompt::custom(self.name.clone()).title(title)
            .paragraph(format!("{w:.2} × {h:.2} mm · {} editable objects · {} groups", objects.len(), groups.len()));
        let named: Vec<_> = groups.iter().filter(|name| !name.is_empty()).map(|name| clean_name(name, 24)).collect();
        if !named.is_empty() {
            prompt = prompt.paragraph(format!("Groups · {}", preview_list(named)));
        }
        if *w > page.0 || *h > page.1 {
            prompt = prompt.paragraph("Larger than the page. Resize it after importing.");
        }
        prompt = prompt
            .paragraph(format!("Solid fills · {}   Solid strokes · {}",
                palette(objects.iter().filter_map(|item| item.fill)),
                palette(objects.iter().filter_map(|item| item.stroke)),
            ))
            .paragraph(if self.format == "DXF" {
                format!("{}. Layers and blocks become groups. Lines and arcs that meet become one path.", crate::experimental::DXF.title())
            } else {
                format!("{}. Supported groups and colours stay editable.", crate::experimental::SVG.title())
            })
            .paragraph("Outlines only places all paths in one object.");
        if !warnings.is_empty() {
            prompt = prompt.paragraph(warnings.iter().copied().collect::<Vec<_>>().join(" "));
        }
        prompt = prompt.button(PromptChoice::Cancel, "Cancel").button(PromptChoice::Alternate, "Outlines only")
            .alternate_role(DialogRole::Alternative);
        if !objects.is_empty() {
            prompt = prompt.button(PromptChoice::Proceed, "Import editable");
        }
        prompt
    }

    /// Returns the import when it still has something to ask.
    pub(super) fn place(mut self, studio: &mut Studio, choice: PromptChoice) -> Option<Self> {
        if let Some(bytes) = self.unitless.take() {
            let unit = match choice {
                PromptChoice::Proceed => return Some(self),
                PromptChoice::Alternate => 25.4,
                _ => return None,
            };
            match crate::dxf::inspect(&bytes, Some(unit)) {
                Ok(drawing) => self.drawing = drawing.import,
                Err(err) => {
                    studio.note = format!("Couldn’t open the DXF. {err}");
                    return None;
                }
            }
            return Some(self);
        }
        match choice {
            PromptChoice::Proceed if !self.drawing.objects.is_empty() => {
                let (x, y) = self.placement_offset(studio);
                let count = self.drawing.objects.len();
                studio.doc.checkpoint();
                let group_ids: Vec<_> = self.drawing.groups.iter().map(|name| {
                    let id = studio.doc.next_id();
                    let name = clean_name(name, MAX_NAME);
                    if !name.is_empty() {
                        studio.doc.layers.insert(id, Layer { name: Some(name), ..Layer::default() });
                    }
                    id
                }).collect();
                let shapes = self.drawing.objects.into_iter().filter_map(|item| {
                    let name = clean_name(&item.name, MAX_NAME);
                    let name = if name.is_empty() {
                        item.groups.iter().rev().map(|&index| clean_name(&self.drawing.groups[index], MAX_NAME))
                            .find(|name| !name.is_empty()).unwrap_or_else(|| self.name.clone())
                    } else {
                        name
                    };
                    let mut shape = Shape::new(studio.doc.next_id(), Kind::Imported(name), item.contours)?;
                    shape.x += x;
                    shape.y += y;
                    shape.fill = item.fill;
                    shape.line = item.stroke;
                    shape.group = item.groups.into_iter().map(|index| group_ids[index]).collect();
                    Some(shape)
                }).collect();
                studio.doc.push_selected(shapes);
                studio.choose_tool(crate::Tool::Select);
                studio.note = format!("Imported {count} editable objects from {}", self.name);
            }
            PromptChoice::Alternate if !self.drawing.outlines.is_empty() => {
                let kind = Kind::Imported(self.name.clone());
                let id = studio.doc.next_id();
                if let Some(mut shape) = Shape::new(id, kind, self.drawing.outlines) {
                    (shape.x, shape.y) = studio.placement_area((shape.w, shape.h)).0;
                    studio.doc.add(shape);
                    studio.choose_tool(crate::Tool::Select);
                    studio.note = format!("Imported outlines from {}", self.name);
                }
            }
            _ => {}
        }
        None
    }

    fn placement_offset(&self, studio: &Studio) -> Pt {
        let mut points = self.drawing.objects.iter().flat_map(|item| item.contours.iter().flatten()).copied();
        let Some(first) = points.next() else { return (0., 0.) };
        let ((x0, y0), (x1, y1)) = points.fold((first, first), |((x0, y0), (x1, y1)), (x, y)| {
            ((x0.min(x), y0.min(y)), (x1.max(x), y1.max(y)))
        });
        let (left, top) = if studio.page_guides().is_some() {
            studio.placement_area((x1 - x0, y1 - y0)).0
        } else {
            // Leave the blade room for its overlap commands at the mat origin.
            let margin = if studio.machine().setup.overlap { 1.0 } else { 0.0 };
            (margin, margin)
        };
        ((left - x0).max(0.0), (top - y0).max(0.0))
    }
}

fn clean_name(name: &str, limit: usize) -> String {
    name.trim().chars().filter(|ch| !ch.is_control()).take(limit).collect()
}

fn preview_list(mut labels: Vec<String>) -> String {
    let extra = labels.len().saturating_sub(4);
    labels.truncate(4);
    if extra > 0 {
        labels.push(format!("+{extra} more"));
    }
    labels.join(", ")
}

fn palette(colours: impl Iterator<Item = Rgb>) -> String {
    let labels: Vec<_> = colours.collect::<BTreeSet<_>>().into_iter().map(hex).collect();
    if labels.is_empty() { "None".into() } else { preview_list(labels) }
}

fn hex([r, g, b]: Rgb) -> String {
    format!("#{r:02X}{g:02X}{b:02X}")
}

fn xml_text(text: &str) -> String {
    text.chars().filter(|ch| !ch.is_control() && !matches!(*ch, '\u{fffe}' | '\u{ffff}'))
        .map(|ch| match ch {
            '&' => "&amp;".into(),
            '<' => "&lt;".into(),
            '>' => "&gt;".into(),
            ch => ch.to_string(),
        }).collect()
}

pub(super) fn can_export(doc: &Doc) -> bool {
    doc.shapes.iter().any(|shape| !matches!(shape.kind, Kind::Picture(_)))
}

fn export(doc: &Doc, (width, height): Pt) -> Result<(String, Vec<&'static str>), String> {
    let mut svg = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{width}mm\" height=\"{height}mm\" viewBox=\"0 0 {width} {height}\">\n"
    );
    let mut groups = Vec::new();
    let mut emitted = HashSet::new();
    let mut group_count = 0;
    let mut changes = BTreeSet::new();
    for shape in &doc.shapes {
        if matches!(shape.kind, Kind::Picture(_)) {
            changes.insert("Images omitted");
            continue;
        }
        let shared = groups.iter().zip(&shape.group).take_while(|(a, b)| a == b).count();
        for _ in groups.drain(shared..) {
            svg.push_str("</g>\n");
        }
        for &group in &shape.group[shared..] {
            group_count += 1;
            if !emitted.insert(group) {
                changes.insert("Interleaved groups split to preserve stacking");
            }
            writeln!(svg, "<g id=\"group-{group_count}\">").unwrap();
            if let Some(name) = doc.layer_name(group) {
                writeln!(svg, "<title>{}</title>", xml_text(name)).unwrap();
            }
            groups.push(group);
        }
        if matches!(shape.kind, Kind::Text(_)) {
            changes.insert("Text converted to paths");
        }
        if matches!(shape.kind, Kind::Trace(_)) {
            changes.insert("Traces exported as paths without their cut offset");
        }
        let contours = shape.world();
        let name = doc.object_name(shape);
        if contours.iter().flatten().any(|&(x, y)| !x.is_finite() || !y.is_finite()) {
            return Err(format!("{name} contains an invalid path."));
        }
        let id = format!("object-{}", shape.id);
        let (closed, open): (Vec<_>, Vec<_>) = contours.iter().partition(|c| c.first() == c.last());
        if let Some(fill) = shape.fill.filter(|_| !closed.is_empty() && !open.is_empty()) {
            // SVG fills open subpaths by closing them for paint. The studio fills only closed contours.
            write_path(&mut svg, &id, &name, closed.into_iter(), Some(fill), shape.line);
            write_path(&mut svg, &format!("{id}-open"), &name, open.into_iter(), None, svg_stroke(None, shape.line, &mut changes));
            changes.insert("Open and closed contours on filled objects exported separately");
        } else {
            let fill = shape.fill.filter(|_| !closed.is_empty());
            write_path(&mut svg, &id, &name, contours.iter(), fill, svg_stroke(fill, shape.line, &mut changes));
        }
    }
    for _ in groups {
        svg.push_str("</g>\n");
    }
    svg.push_str("</svg>\n");
    Ok((svg, changes.into_iter().collect()))
}

fn svg_stroke(fill: Option<Rgb>, stroke: Option<Rgb>, changes: &mut BTreeSet<&'static str>) -> Option<Rgb> {
    if fill.is_none() && stroke.is_none() {
        changes.insert("Black line added to colourless paths");
        Some([0, 0, 0])
    } else {
        stroke
    }
}

fn write_path<'a>(
    svg: &mut String, id: &str, name: &str, contours: impl Iterator<Item = &'a Contour>,
    fill: Option<Rgb>, stroke: Option<Rgb>,
) {
    let fill = fill.map_or_else(|| "none".into(), hex);
    let stroke = stroke.map_or_else(|| "none".into(), hex);
    write!(svg, "<path id=\"{id}\" fill=\"{fill}\" fill-rule=\"evenodd\" stroke=\"{stroke}\" stroke-width=\"0.2645833\" d=\"").unwrap();
    for contour in contours {
        let Some((&(x, y), rest)) = contour.split_first() else { continue };
        let closed = !rest.is_empty() && contour.first() == contour.last();
        write!(svg, "M{x:.6} {y:.6}").unwrap();
        for &(x, y) in &rest[..rest.len() - usize::from(closed)] {
            write!(svg, "L{x:.6} {y:.6}").unwrap();
        }
        if closed {
            svg.push('Z');
        }
    }
    writeln!(svg, "\"><title>{}</title></path>", xml_text(name)).unwrap();
}

impl Studio {
    pub(super) fn save_svg(&mut self, path: std::path::PathBuf) {
        let result = export(&self.doc, self.paper.area()).and_then(|(svg, changes)| {
            crate::sys::atomic::atomic_write(&path, svg.as_bytes()).map_err(|error| error.to_string())?;
            Ok(changes)
        });
        self.note = match result {
            Ok(changes) if changes.is_empty() => "SVG saved. Cameo Craft’s cut settings stay in the project.".into(),
            Ok(changes) => format!("SVG saved. {}. Cut settings stay in the project.", changes.join(" · ")),
            Err(error) => format!("Couldn’t export SVG. {error}"),
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doc::{Channel, CutFilter, bounds};

    const TWO_COLOURS: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="60mm" height="20mm" viewBox="0 0 60 20">
       <g id="Coral" fill="#E84112"><path id="square" d="M0 0H20V20H0Z"/></g>
       <g id="Ocean" fill="#07759A" stroke="#015C61"><path d="M40 0H60V20H40Z"/></g>
    </svg>"##;

    #[test]
    fn opens_two_separate_colour_groups_at_actual_size_and_round_trips() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("Two colours.svg");
        std::fs::write(&path, TWO_COLOURS).unwrap();
        let mut studio = Studio::new();
        studio.open_drawing(path.clone());
        assert!(studio.prompt_pending() && studio.doc.shapes.is_empty());
        studio.svg_import.take().unwrap().place(&mut studio, PromptChoice::Proceed);
        assert_eq!(studio.doc.shapes.len(), 2);
        let [coral, ocean] = studio.doc.shapes.as_slice() else { panic!() };
        assert_ne!(coral.group, ocean.group);
        assert_eq!(studio.doc.layer_name(coral.group[0]), Some("Coral"));
        assert_eq!(studio.doc.layer_name(ocean.group[0]), Some("Ocean"));
        assert_eq!(ocean.line, Some([1, 92, 97]));
        assert_eq!(coral.line, None);
        let path_sets = [[232, 65, 18], [7, 117, 154]].map(|colour| {
            let paths = CutFilter::One(Channel::Fill, Some(colour)).try_paths(&studio.doc).unwrap();
            assert_eq!(paths.len(), 1);
            paths
        });
        let (lo, hi) = bounds(&studio.doc.cut_contours()).unwrap();
        assert!((hi.0 - lo.0 - 60.).abs() < 0.01);
        assert!(!crate::review::outside_mat(&studio.doc.cut_contours(), studio.mat_area(), studio.machine().setup.overlap));
        assert!((ocean.x - coral.x - coral.w - 20.).abs() < 0.01);
        assert!((coral.w - 20.).abs() < 0.01 && (ocean.w - 20.).abs() < 0.01);

        studio.save_svg(temp.path().join("Copy.svg"));
        let mut reopened = Studio::new();
        reopened.open_drawing(temp.path().join("Copy.svg"));
        reopened.svg_import.take().unwrap().place(&mut reopened, PromptChoice::Proceed);
        assert_eq!(reopened.doc.shapes.len(), 2);
        for (shape, (original, paths)) in reopened.doc.shapes.iter().zip(studio.doc.shapes.iter().zip(path_sets)) {
            assert_eq!((shape.fill, shape.line), (original.fill, original.line));
            assert_eq!(reopened.doc.layer_name(shape.group[0]), studio.doc.layer_name(original.group[0]));
            let world = shape.world();
            assert_eq!(world[0].len(), paths[0].len());
            for ((x, y), (ox, oy)) in world[0].iter().zip(&paths[0]) {
                assert!((x - ox).hypot(y - oy) < 0.1);
            }
        }
        studio.doc.undo();
        assert!(studio.doc.shapes.is_empty() && studio.doc.live_layers().is_empty());
        studio.open_drawing(path);
        studio.svg_import.take().unwrap().place(&mut studio, PromptChoice::Alternate);
        assert_eq!(studio.doc.shapes.len(), 1);
        assert_eq!(studio.doc.cut_contours().len(), 2);
    }

    #[test]
    fn reports_missing_content_before_mutating_the_design() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("Effects.svg");
        std::fs::write(&path, r##"<svg xmlns="http://www.w3.org/2000/svg" width="60mm" height="20mm" viewBox="0 0 60 20">
            <defs><linearGradient id="colour"><stop stop-color="#c00"/><stop offset="1" stop-color="#00c"/></linearGradient></defs>
            <g opacity=".4"><rect width="20" height="20" fill="url(#colour)"/></g>
            <image href="picture.png" width="10" height="10"/><text x="10" y="10">Label</text><use href="#missing"/>
        </svg>"##).unwrap();
        let pending = PendingImport::open(&path).unwrap();
        for issue in ["Text", "Images", "Gradients", "Clips", "linked elements"] {
            assert!(pending.drawing.warnings.iter().any(|warning| warning.contains(issue)), "{issue}");
        }
        let mut studio = Studio::new();
        pending.place(&mut studio, PromptChoice::Cancel);
        assert!(studio.doc.shapes.is_empty() && !studio.doc.can_undo());
    }

    #[test]
    fn a_dxf_without_units_asks_for_them_and_places_its_layers_as_groups() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("Tag.DXF");
        let text = "0 SECTION 2 ENTITIES 0 CIRCLE 8 Cut 62 1 10 0 20 0 40 1 0 CIRCLE 8 Fold 62 5 10 3 20 0 40 1 0 ENDSEC 0 EOF";
        std::fs::write(&path, text.replace(' ', "\n")).unwrap();
        let mut studio = Studio::new();
        for (choice, width) in [(PromptChoice::Proceed, 5.0), (PromptChoice::Alternate, 127.0)] {
            studio.open_any(path.clone());
            let import = studio.svg_import.take().unwrap().place(&mut studio, choice).unwrap();
            assert!(studio.doc.shapes.is_empty() && (import.drawing.size_mm.0 - width).abs() < 0.05);
            assert!(import.place(&mut studio, PromptChoice::Proceed).is_none());
            let [cut, fold] = studio.doc.shapes.as_slice() else { panic!() };
            assert_eq!((cut.line, fold.line), (Some([255, 0, 0]), Some([0, 0, 255])));
            assert_eq!(studio.doc.layer_name(cut.group[0]), Some("Cut"));
            assert_eq!(studio.doc.layer_name(fold.group[0]), Some("Fold"));
            studio.doc.undo();
            assert!(studio.doc.shapes.is_empty());
        }
        studio.open_any(path);
        assert!(studio.svg_import.take().unwrap().place(&mut studio, PromptChoice::Cancel).is_none());
        assert!(studio.doc.shapes.is_empty());
    }

    #[test]
    fn a_compressed_svg_opens_like_a_plain_one() {
        use std::io::Write as _;
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("Two colours.svgz");
        let mut packed = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        packed.write_all(TWO_COLOURS.as_bytes()).unwrap();
        std::fs::write(&path, packed.finish().unwrap()).unwrap();
        let mut studio = Studio::new();
        studio.open_any(path);
        assert_eq!(studio.svg_import.unwrap().drawing.objects.len(), 2);
    }
}

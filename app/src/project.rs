//! Editable Cameo Craft projects. After the signature and version, one gzip
//! stream holds a length-prefixed postcard manifest followed by the pixels.
//! Each shared raster is stored once. The gzip trailer checks both sections.
//! The v1 records are positional, so changes to their fields or enum order
//! require a version bump and a reader for the previous layout.
//! v2 appends CurvedText to Source. Other projects still use v1.
//! v3 appends layer metadata to the manifest, leaving the object layout intact.
//! v4 adds a picture source with print bleed and retains the v3 layer section.
//! v5 adds editable text on a path, with its guide and saved placement.
//! v6 appends metadata for a locked mat-photo reference after the layer section.
//! v7 follows layers with an optional mat photo and ordered laser operations.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::sync::Arc;

use anyhow::{Context, Result, ensure};
use craft::platform::watch::FileStamp;
use craft::trace::Raster;
use flate2::{Compression, bufread::GzDecoder, write::GzEncoder};
use serde::{Deserialize, Serialize};

use crate::doc::{Contour, Doc, Kind, Output, Pt, Rgb, Shape};
use crate::laser_setup::LaserSetup;
use crate::layers::{Layer, Layers, MAX_NAME};
use crate::paper::Paper;
use crate::picture::PictureSpec;
use crate::regmarks::RegMarks;
use crate::text::TextSpec;
use crate::trace::{Padding, Picture, TraceMode, TraceSpec};

pub const EXT: &str = "cameo";
const MAGIC: &[u8; 6] = b"CAMEO\0";
const VERSION: u8 = 7;
const MAX_MANIFEST: usize = 64 << 20;
const MAX_IMAGE_BYTES: u64 = 2 << 30;

#[derive(Serialize, Deserialize)]
struct Project {
    paper: String,
    size_mm: Pt,
    inches: bool,
    marks: RegMarks,
    print_cut_lines: bool,
    shapes: Vec<Object>,
    images: Vec<Image>,
}

#[derive(Serialize, Deserialize)]
struct Object {
    id: u64,
    kind: Source,
    base: Vec<Contour>,
    position: Pt,
    size: Pt,
    rotation: f64,
    flip_x: bool,
    flip_y: bool,
    output: Output,
    fill: Option<Rgb>,
    line: Option<Rgb>,
    group: Vec<u64>,
}

#[derive(Serialize, Deserialize)]
enum Source {
    Rect,
    Ellipse,
    Line,
    Polygon(u32),
    Star(u32),
    Imported(String),
    Path(String),
    Text(TextSpec),
    Picture { name: String, image: usize },
    Trace {
        name: String, image: usize, mode: TraceMode, padding_mm: f64, min_contrast: u8,
        threshold: u8, noise: u32, smooth: f64, invert: bool,
    },
    CurvedText { spec: TextSpec, curve: f64 },
    PictureWithBleed { name: String, image: usize, mm: f64 },
    TextOnPath { spec: TextSpec, fit: crate::text_path::Fit },
}

#[derive(Serialize, Deserialize)]
struct MatPhoto {
    name: String,
    image: usize,
    calibration: Option<crate::mat_photo::Calibration>,
}

#[derive(Serialize, Deserialize)]
struct Image {
    width: u32,
    height: u32,
    // Traces retain separation from the original alpha channel, which
    // cannot be recovered from the white-paper composite used for lines.
    has_contrast: bool,
}

struct Pixels {
    picture: Picture,
    contrast: Option<Arc<[u8]>>,
}

impl Object {
    fn capture(s: &Shape, images: &mut Vec<Pixels>) -> Self {
        let mut index = |picture: &Picture, contrast: Option<&Arc<[u8]>>| {
            if let Some(i) = images.iter().position(|p| p.picture == *picture && p.contrast.is_some() == contrast.is_some()) {
                return i;
            }
            images.push(Pixels { picture: picture.clone(), contrast: contrast.cloned() });
            images.len() - 1
        };
        let kind = match &s.kind {
            Kind::Rect => Source::Rect,
            Kind::Ellipse => Source::Ellipse,
            Kind::Line => Source::Line,
            Kind::Polygon(n) => Source::Polygon(*n),
            Kind::Star(n) => Source::Star(*n),
            Kind::Imported(name) => Source::Imported(name.clone()),
            Kind::Path(name) => Source::Path(name.clone()),
            Kind::Text(spec) if let Some(fit) = &spec.path => {
                Source::TextOnPath { spec: spec.clone(), fit: fit.clone() }
            }
            Kind::Text(t) if t.curve != 0.0 => Source::CurvedText { spec: t.clone(), curve: t.curve },
            Kind::Text(t) => Source::Text(t.clone()),
            Kind::Picture(p) if p.bleed.mm != 0.0 => Source::PictureWithBleed {
                name: p.name.clone(), image: index(&p.picture, None), mm: p.bleed.mm,
            },
            Kind::Picture(p) => Source::Picture { name: p.name.clone(), image: index(&p.picture, None) },
            Kind::Trace(t) => Source::Trace {
                name: t.name.clone(), image: index(&t.picture, Some(&t.contrast)), mode: t.mode,
                padding_mm: t.padding.mm, min_contrast: t.min_contrast, threshold: t.threshold,
                noise: t.noise, smooth: t.smooth, invert: t.invert,
            },
        };
        Self {
            id: s.id, kind, base: s.base.clone(), position: (s.x, s.y), size: (s.w, s.h), rotation: s.rot,
            flip_x: s.flip_x, flip_y: s.flip_y, output: s.output, fill: s.fill, line: s.line, group: s.group.clone(),
        }
    }

    fn restore(self, images: &[Pixels]) -> Result<Shape> {
        let kind = match self.kind {
            Source::Rect => Kind::Rect,
            Source::Ellipse => Kind::Ellipse,
            Source::Line => Kind::Line,
            Source::Polygon(n) => Kind::Polygon(n),
            Source::Star(n) => Kind::Star(n),
            Source::Imported(name) => Kind::Imported(name),
            Source::Path(name) => Kind::Path(name),
            Source::Text(t) => Kind::Text(t),
            Source::TextOnPath { spec, fit } => Kind::Text(TextSpec { path: Some(fit), ..spec }),
            Source::CurvedText { spec, curve } => Kind::Text(TextSpec { curve, ..spec }),
            Source::Picture { name, image } => {
                let p = images.get(image).context("Missing picture")?;
                Kind::Picture(PictureSpec { name, picture: p.picture.clone(), bleed: Default::default() })
            }
            Source::PictureWithBleed { name, image, mm } => {
                let p = images.get(image).context("Missing picture")?;
                Kind::Picture(PictureSpec { name, picture: p.picture.clone(), bleed: crate::bleed::Bleed::with_mm(mm) })
            }
            Source::Trace { name, image, mode, padding_mm, min_contrast, threshold, noise, smooth, invert } => {
                let p = images.get(image).context("Missing trace image")?;
                let contrast = p.contrast.clone().context("Missing trace contrast")?;
                let mut padding = Padding::default();
                padding.mm = padding_mm;
                Kind::Trace(TraceSpec {
                    name, picture: p.picture.clone(), mode, padding, contrast, min_contrast, threshold, noise, smooth, invert,
                })
            }
        };
        // Recalculate local bounds from the stored outline. Opening a project
        // must not require its original image files or installed fonts.
        let mut shape = Shape::new(self.id, kind, self.base).context("Missing outline")?;
        (shape.x, shape.y) = self.position;
        (shape.w, shape.h) = self.size;
        shape.rot = self.rotation;
        shape.flip_x = self.flip_x;
        shape.flip_y = self.flip_y;
        shape.output = self.output;
        shape.fill = self.fill;
        shape.line = self.line;
        shape.group = self.group;
        Ok(shape)
    }
}

impl Project {
    fn version(&self) -> u8 {
        self.shapes.iter().map(|shape| match shape.kind {
            Source::TextOnPath { .. } => 5,
            Source::PictureWithBleed { .. } => 4,
            Source::CurvedText { .. } => 2,
            _ => 1,
        }).max().unwrap_or(1)
    }

    // Check before allocating pixel buffers and before replacing a previous
    // save. An unfinished print layout may be saved even if marks don't fit.
    fn validate(&self) -> Result<Paper> {
        let paper = Paper::restore(&self.paper, self.size_mm, self.inches).context("Invalid paper size")?;
        let m = self.marks;
        ensure!([m.length_mm, m.inset_mm, m.thickness_mm].iter().all(|v| v.is_finite() && *v > 0.), "Invalid registration marks");
        let mut bytes = 0;
        for image in &self.images {
            let pixels = image.width as u64 * image.height as u64;
            ensure!((1..=craft::trace::MAX_PIXELS).contains(&pixels), "Invalid image dimensions");
            bytes += pixels * if image.has_contrast { 5 } else { 4 };
            ensure!(bytes <= MAX_IMAGE_BYTES, "Project has more than 2 GiB of image data");
        }
        let mut ids = HashSet::new();
        let mut parents = HashMap::new();
        let id_ok = |id: u64| id > 0 && id <= i64::MAX as u64;
        let point_ok = |&(x, y): &Pt| x.abs() <= 1e9 && y.abs() <= 1e9;
        for s in &self.shapes {
            ensure!(id_ok(s.id) && ids.insert(s.id), "Invalid or repeated object ID");
            let mut parent = None;
            for &g in &s.group {
                ensure!(id_ok(g) && *parents.entry(g).or_insert(parent) == parent, "Invalid group");
                parent = Some(g);
            }
            ensure!(point_ok(&s.position) && point_ok(&s.size) && s.size.0 >= 0. && s.size.1 >= 0. && s.rotation.is_finite(), "Invalid object placement");
            ensure!(!s.base.is_empty() && s.base.iter().all(|c| c.len() >= 2 && c.iter().all(point_ok)), "Invalid object outline");
            match &s.kind {
                Source::Star(n) | Source::Polygon(n) => ensure!((3..=10000).contains(n), "Invalid shape"),
                Source::Text(t) | Source::CurvedText { spec: t, .. } | Source::TextOnPath { spec: t, .. } => {
                    ensure!(t.size_mm > 0. && t.size_mm.is_finite() && t.line.is_finite() && t.spacing_mm.is_finite(), "Invalid text settings");
                    if let Source::TextOnPath { fit, .. } = &s.kind {
                        ensure!(fit.guide != Some(s.id) && fit.valid() && !t.text.contains(['\r', '\n']), "Invalid text guide");
                    }
                    if let Source::CurvedText { curve, .. } = &s.kind {
                        ensure!(curve.abs() <= 360. && !t.text.contains(['\n', '\r']), "Invalid text curve");
                    }
                }
                Source::Trace { image, padding_mm, smooth, .. } => {
                    ensure!(self.images.get(*image).is_some_and(|i| i.has_contrast), "Invalid trace source");
                    ensure!((0.0..=10.0).contains(padding_mm) && (0.0..=100.0).contains(smooth), "Invalid trace settings");
                    let (lo, hi) = crate::doc::bounds(&s.base).context("Missing trace outline")?;
                    ensure!(lo.0 < hi.0 && lo.1 < hi.1, "Invalid trace bounds");
                }
                Source::Picture { image, .. } => ensure!(*image < self.images.len(), "Invalid picture source"),
                Source::PictureWithBleed { image, mm, .. } => {
                    ensure!(*image < self.images.len(), "Invalid picture source");
                    ensure!((0.0..=crate::bleed::MAX_MM).contains(mm), "Invalid print bleed");
                }
                _ => {}
            }
        }
        ensure!(parents.keys().all(|g| !ids.contains(g)), "An object and group share an ID");
        Ok(paper)
    }
}

#[cfg(test)]
pub fn write(path: &Path, doc: &Doc, paper: Paper, marks: RegMarks, print_cut_lines: bool) -> Result<(), String> {
    write_checked(path, doc, paper, marks, print_cut_lines, None).map(|_| ())
}

pub fn write_checked(
    path: &Path, doc: &Doc, paper: Paper, marks: RegMarks, print_cut_lines: bool, expected: Option<FileStamp>,
) -> Result<FileStamp, String> {
    let mut pixels = vec![];
    let shapes = doc.shapes.iter().map(|s| Object::capture(s, &mut pixels)).collect();
    let photo = doc.mat_photo.as_ref().map(|photo| {
        let image = pixels.len();
        pixels.push(Pixels { picture: photo.picture.clone(), contrast: None });
        MatPhoto { name: photo.name.clone(), image, calibration: photo.calibration }
    });
    let project = Project {
        paper: paper.label(), size_mm: paper.area(), inches: paper.inches(), marks, print_cut_lines,
        shapes,
        images: pixels.iter().map(|p| Image {
            width: p.picture.0.width, height: p.picture.0.height, has_contrast: p.contrast.is_some(),
        }).collect(),
    };
    project.validate().map_err(|e| e.to_string())?;
    doc.laser.validate(&doc.shapes)?;
    let mut manifest = postcard::to_allocvec(&project).map_err(|e| e.to_string())?;
    let layers = doc.live_layers();
    let version = if !doc.laser.ops.is_empty() {
        7
    } else if photo.is_some() {
        6
    } else {
        project.version().max(if layers.is_empty() { 1 } else { 3 })
    };
    if version >= 3 {
        let entries: Vec<_> = layers.iter().collect();
        manifest = postcard::to_extend(&entries, manifest).map_err(|e| e.to_string())?;
    }
    if version == 7 {
        manifest = postcard::to_extend(&(&photo, &doc.laser), manifest).map_err(|e| e.to_string())?;
    } else if let Some(photo) = &photo {
        manifest = postcard::to_extend(photo, manifest).map_err(|e| e.to_string())?;
    }
    if manifest.len() > MAX_MANIFEST {
        return Err("The project has too many paths to save.".into());
    }
    // Recheck immediately before replacement too. Another window may have
    // saved the same project while this one was compressing its images.
    craft::atomic::atomic_write_checked(path, |file| {
        file.write_all(MAGIC)?;
        file.write_all(&[version])?;
        let mut stream = GzEncoder::new(file, Compression::fast());
        stream.write_all(&(manifest.len() as u32).to_le_bytes())?;
        stream.write_all(&manifest)?;
        for p in pixels {
            stream.write_all(&p.picture.0.rgba)?;
            if let Some(contrast) = p.contrast {
                stream.write_all(&contrast)?;
            }
        }
        stream.finish()?;
        Ok(())
    }, |target| {
        if let Some(previous) = expected
            && FileStamp::at(target).is_none_or(|now| now != previous && !previous.metadata_only_change(now))
        {
            return Err(std::io::Error::other("The project changed or was removed. Use Save As to keep your edits in a different file."));
        }
        Ok(())
    }).map_err(|e| e.to_string())?;
    FileStamp::at(path).ok_or_else(|| "Couldn’t verify the saved project.".into())
}

type Contents = (Doc, Paper, RegMarks, bool);

pub fn read_stamped(path: &Path) -> Result<(Contents, FileStamp), String> {
    // Never associate a replacement file's stamp with the design we just read.
    let before = FileStamp::at(path);
    let data = read(path)?;
    let stamp = before.filter(|s| FileStamp::at(path) == Some(*s)).ok_or("The project changed while opening. Try again.")?;
    Ok((data, stamp))
}

pub fn read(path: &Path) -> Result<Contents, String> {
    decode(File::open(path).map_err(|e| e.to_string())?).map_err(|e| format!("{e:#}"))
}

fn decode(input: impl Read) -> Result<Contents> {
    let mut file = BufReader::new(input);
    let mut magic = [0; MAGIC.len()];
    file.read_exact(&mut magic)?;
    ensure!(&magic == MAGIC, "This is not a Cameo Craft project.");
    let mut version = [0];
    file.read_exact(&mut version)?;
    ensure!((1..=VERSION).contains(&version[0]), "Unsupported Cameo Craft project version {}", version[0]);

    let mut stream = GzDecoder::new(file);
    let mut len = [0; 4];
    stream.read_exact(&mut len)?;
    let len = u32::from_le_bytes(len) as usize;
    ensure!(len <= MAX_MANIFEST, "Project manifest is too large");
    let mut manifest = vec![0; len];
    stream.read_exact(&mut manifest)?;
    let (project, rest) = postcard::take_from_bytes::<Project>(&manifest).map_err(|_| anyhow::anyhow!("Invalid project manifest"))?;
    ensure!(version[0] >= project.version(), "Unsupported content in project version {}", version[0]);
    let paper = project.validate()?;
    let (layers, rest) = if version[0] >= 3 {
        read_layers(&project, rest)?
    } else {
        (Layers::new(), rest)
    };
    let (photo, laser, tail) = match version[0] {
        7 => {
            let ((photo, laser), tail): ((Option<MatPhoto>, LaserSetup), _) =
                postcard::take_from_bytes(rest).context("Invalid laser project data")?;
            ensure!(!laser.ops.is_empty(), "Missing laser operations");
            laser.validate_sources(project.shapes.iter().map(|s| {
                (s.id, matches!(s.kind, Source::Picture { .. } | Source::PictureWithBleed { .. }))
            })).map_err(anyhow::Error::msg)?;
            (photo, laser, tail)
        }
        6 => {
            let (photo, tail) = postcard::take_from_bytes(rest).context("Invalid mat photo reference")?;
            (Some(photo), LaserSetup::default(), tail)
        }
        _ => (None, LaserSetup::default(), rest),
    };
    ensure!(tail.is_empty(), "Unexpected data in project manifest");
    if let Some(photo) = &photo {
        let image = project.images.get(photo.image).context("Missing mat photo pixels")?;
        ensure!(!image.has_contrast, "Invalid mat photo image");
        if let Some(calibration) = photo.calibration {
            calibration.fit((image.width.into(), image.height.into())).map_err(anyhow::Error::msg)?;
        }
    }
    let mut images = vec![];
    for image in project.images {
        let pixels = image.width as usize * image.height as usize;
        let mut rgba = vec![0; pixels * 4];
        stream.read_exact(&mut rgba)?;
        let picture = Picture(Arc::new(Raster::new(image.width, image.height, rgba).map_err(|e| anyhow::anyhow!("{e}"))?));
        let contrast = if image.has_contrast {
            let mut values = vec![0; pixels];
            stream.read_exact(&mut values)?;
            Some(values.into())
        } else {
            None
        };
        images.push(Pixels { picture, contrast });
    }
    // Reading through EOF verifies the gzip checksum before the UI replaces the document.
    ensure!(stream.read(&mut [0])? == 0 && stream.into_inner().fill_buf()?.is_empty(), "Unexpected trailing project data");
    let shapes = project.shapes.into_iter().map(|s| s.restore(&images)).collect::<Result<Vec<_>>>()?;
    let mut doc = Doc::from_shapes(shapes);
    doc.layers = layers;
    doc.laser = laser;
    doc.mat_photo = photo.map(|photo| crate::mat_photo::Reference {
        name: photo.name, picture: images[photo.image].picture.clone(), calibration: photo.calibration,
    });
    Ok((doc, paper, project.marks, project.print_cut_lines))
}

fn read_layers<'a>(project: &Project, bytes: &'a [u8]) -> Result<(Layers, &'a [u8])> {
    let (entries, rest) = postcard::take_from_bytes::<Vec<(u64, Layer)>>(bytes).context("Invalid layer metadata")?;
    let ids: HashSet<_> = project.shapes.iter().flat_map(|shape| std::iter::once(shape.id).chain(shape.group.iter().copied())).collect();
    let mut layers = Layers::new();
    for (id, layer) in entries {
        ensure!(ids.contains(&id), "Layer metadata refers to a missing object or group");
        ensure!(layer.name.as_ref().is_none_or(|name| !name.trim().is_empty()
            && name.chars().take(MAX_NAME + 1).count() <= MAX_NAME && !name.chars().any(char::is_control)), "Invalid layer name");
        ensure!(layers.insert(id, layer).is_none(), "Repeated layer metadata");
    }
    layers.retain(|_, layer| *layer != Layer::default());
    Ok((layers, rest))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::trace;

    #[test]
    fn editable_artwork_page_and_groups_round_trip_without_history() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("Stickers.cameo");
        let mut d = Doc::default();
        let mut star = Shape::drawn(d.next_id(), Kind::Star(7), 10.5, 30., 36., 20.);
        star.rot = 48.3;
        star.flip_y = true;
        star.fill = Some([10, 50, 123]);
        star.line = None;
        star.output = Output::Sketch;
        d.add(star);
        let spec = TextSpec {
            text: "Málaga".into(), family: "Missing font".into(), style: "Italic".into(),
            size_mm: 16., spacing_mm: 0.8, line: 1.2, curve: 0., path: None,
        };
        let text = Shape::new(d.next_id(), Kind::Text(spec), Kind::Ellipse.outline()).unwrap();
        d.add(text);
        d.selected = vec![1, 2];
        assert!(d.group_selected());
        let paper = Paper::restore("US Letter", (279.4, 215.9), true).unwrap();
        let marks = RegMarks { enabled: true, length_mm: 13.5, ..Default::default() };
        write(&file, &d, paper, marks, true).unwrap();
        assert_eq!(std::fs::read(&file).unwrap()[MAGIC.len()], 1);
        let (mut loaded, sheet, corners, lines) = read(&file).unwrap();
        assert_eq!((sheet, corners, lines), (paper, marks, true));
        assert_eq!(loaded.shapes, d.shapes);
        assert_eq!(loaded.shapes[0].world(), d.shapes[0].world());
        assert!(loaded.selected.is_empty() && !loaded.can_undo() && !loaded.can_redo());
        assert_eq!(loaded.next_id(), 4, "the group used ID 3");
        loaded.select_unit(1, false);
        assert_eq!(loaded.selected, [1, 2]);
    }

    #[test]
    fn curved_text_round_trips_in_v2_without_reshaping_or_losing_its_angle() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("Curve.cameo");
        let spec = TextSpec {
            text: "Half moon".into(), family: "Missing".into(), style: "Book".into(),
            size_mm: 14., spacing_mm: 0.5, line: 1.2, curve: -135., path: None,
        };
        let shape = Shape::new(1, Kind::Text(spec), Kind::Star(5).outline()).unwrap();
        let mut doc = Doc::from_shapes(vec![shape]);
        write(&file, &doc, Paper::default(), RegMarks::default(), false).unwrap();
        let mut bytes = std::fs::read(&file).unwrap();
        assert_eq!(bytes[MAGIC.len()], 2);
        let loaded = read(&file).unwrap().0;
        assert_eq!(loaded.shapes, doc.shapes);
        assert_eq!(loaded.cut_contours(), doc.shapes[0].world());
        bytes[MAGIC.len()] = 1;
        assert!(decode(&bytes[..]).is_err());
        let Kind::Text(t) = &mut doc.shapes[0].kind else { panic!() };
        t.curve = f64::NAN;
        assert!(write(&file, &doc, Paper::default(), RegMarks::default(), false).is_err());
    }

    #[test]
    fn v3_layers_round_trip_and_leave_legacy_saves_and_output_unchanged() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("Layers.cameo");
        let save = |doc: &Doc| write(&file, doc, Paper::default(), RegMarks::default(), false).unwrap();
        let mut label = Shape::drawn(1, Kind::Rect, 5., 8., 22., 12.);
        label.fill = Some([230, 141, 27]);
        label.group = vec![8, 9];
        let mut second = Shape::drawn(2, Kind::Ellipse, 50., 28., 15., 12.);
        second.group = vec![8];
        second.output = Output::Skip;
        let mut doc = Doc::from_shapes(vec![label, second]);
        save(&doc);
        let legacy = std::fs::read(&file).unwrap();
        doc = read(&file).unwrap().0;
        let contours = doc.cut_contours();
        let print = |doc: &Doc| crate::print_sheet::sheet_pdf(doc, &Default::default(), 210., 297., false);
        let pdf = print(&doc);
        doc.set_layer(8, Layer { name: Some("Sticker sheet".into()), ..Default::default() });
        doc.set_layer(9, Layer { locked: true, ..Default::default() });
        doc.set_layer(1, Layer { name: Some("Warm amber".into()), hidden: true, ..Default::default() });
        assert_eq!(doc.cut_contours(), contours);
        assert_eq!(print(&doc), pdf);
        save(&doc);
        assert_eq!(std::fs::read(&file).unwrap()[MAGIC.len()], 3);
        let loaded = read(&file).unwrap().0;
        assert_eq!(loaded.layers, doc.layers);
        assert_eq!(loaded.shapes, doc.shapes);
        assert!(loaded.hidden(&loaded.shapes[0]) && loaded.locked(&loaded.shapes[0]));
        assert!(!loaded.hidden(&loaded.shapes[1]) && !loaded.locked(&loaded.shapes[1]));
        doc.undo();
        doc.undo();
        doc.undo();
        save(&doc);
        assert_eq!(std::fs::read(&file).unwrap(), legacy);
    }

    #[test]
    fn transparent_pictures_and_trace_sources_remain_editable() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("Picture.cameo");
        let raster = Raster::from_fn(50, 50, |x, y| [255, 255, 255, if x.abs_diff(25) < 12 && y.abs_diff(25) < 12 { 160 } else { 0 }]);
        let mut t = TraceSpec::new("White".into(), &raster, TraceMode::Silhouettes);
        t.padding.mm = 2.4;
        t.min_contrast = 80;
        t.smooth = 22.;
        t.noise = 1;
        let outlines = trace::outline(&t).unwrap();
        let pic = PictureSpec::new("Picture".into(), raster.clone());
        let p = Shape::new(1, Kind::Picture(pic.clone()), pic.outline()).unwrap();
        let mut copy = p.clone();
        copy.id = 2;
        copy.x += 55.;
        let mut traced = Shape::new(3, Kind::Trace(t), outlines.clone()).unwrap();
        traced.flip_x = true;
        let doc = Doc::from_shapes(vec![p, copy, traced]);
        let paper = Paper::restore("Custom", (121.5, 77.0), false).unwrap();
        write(&file, &doc, paper, RegMarks::default(), false).unwrap();
        let (loaded, page, _, _) = read(&file).unwrap();
        assert_eq!(page, paper);
        let Kind::Picture(a) = &loaded.shapes[0].kind else { panic!() };
        let Kind::Picture(b) = &loaded.shapes[1].kind else { panic!() };
        assert!(Arc::ptr_eq(&a.picture.0, &b.picture.0));
        assert_eq!(*a.picture.0, raster);
        let Kind::Trace(t) = &loaded.shapes[2].kind else { panic!() };
        assert_eq!(trace::outline(t).unwrap(), outlines);
        assert_eq!(t.padding.mm, 2.4);
        assert_eq!(loaded.shapes[2].cut_paths(), doc.shapes[2].cut_paths());
    }

    #[test]
    fn picture_bleed_round_trips_with_existing_layers_and_keeps_legacy_saves() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("Bleed.cameo");
        let save = |doc: &Doc| write(&file, doc, Paper::default(), RegMarks::default(), false).unwrap();
        let picture = PictureSpec::new("Label".into(), Raster::from_fn(12, 12, |_, _| [93, 14, 175, 255]));
        let mut doc = Doc::from_shapes(vec![Shape::new(1, Kind::Picture(picture.clone()), picture.outline()).unwrap()]);
        doc.set_layer(1, Layer { name: Some("Purple label".into()), ..Layer::default() });
        save(&doc);
        let legacy = std::fs::read(&file).unwrap();
        assert_eq!(legacy[MAGIC.len()], 3);
        doc.checkpoint();
        let Kind::Picture(p) = &mut doc.shapes[0].kind else { panic!() };
        p.bleed.mm = 1.25;
        save(&doc);
        assert_eq!(std::fs::read(&file).unwrap()[MAGIC.len()], 4);
        let reopened = read(&file).unwrap().0;
        let Kind::Picture(p) = &reopened.shapes[0].kind else { panic!() };
        assert_eq!(p.bleed.mm, 1.25);
        assert_eq!(p.picture.0.as_ref(), picture.picture.0.as_ref());
        assert_eq!(reopened.shapes[0].world(), doc.shapes[0].world());
        assert_eq!(reopened.layers, doc.layers);
        doc.undo();
        save(&doc);
        assert_eq!(std::fs::read(&file).unwrap(), legacy);
    }

    #[test]
    fn v7_laser_operations_round_trip_with_and_without_mat_photo() {
        use crate::laser_setup::example;
        use cameo_laser::Mode;
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("Laser.cameo");
        let save = |doc: &Doc| write(&file, doc, Paper::default(), RegMarks::default(), false);
        let picture = PictureSpec::new("Logo".into(), Raster::from_fn(12, 12, |_, _| [90, 23, 15, 255]));
        let mut doc = Doc::from_shapes(vec![
            Shape::drawn(1, Kind::Rect, 5., 5., 30., 40.),
            Shape::new(2, Kind::Picture(picture.clone()), picture.outline()).unwrap(),
        ]);
        doc.set_layer(1, Layer { name: Some("Outline".into()), hidden: true, locked: true });
        let blade = doc.cut_contours();
        doc.laser.ops = vec![example(8, Mode::Image, vec![2]), example(4, Mode::Cut, vec![1])];
        doc.laser.ops[1].enabled = false;
        let photo = crate::mat_photo::Reference {
            name: "Mat".into(), picture: picture.picture, calibration: None,
        };
        for reference in [None, Some(photo)] {
            doc.mat_photo = reference;
            save(&doc).unwrap();
            let bytes = std::fs::read(&file).unwrap();
            assert_eq!(bytes[MAGIC.len()], 7);
            let loaded = read(&file).unwrap().0;
            assert_eq!(loaded.laser, doc.laser);
            assert_eq!(loaded.layers, doc.layers);
            assert_eq!(loaded.cut_contours(), blade);
            assert_eq!(loaded.mat_photo.as_ref().map(|r| &r.name), doc.mat_photo.as_ref().map(|r| &r.name));
            assert!(!loaded.can_undo() && loaded.selected.is_empty());

            let mut invalid = doc.scratch();
            invalid.laser.ops[0].shapes = vec![99];
            assert!(save(&invalid).is_err());
            assert_eq!(std::fs::read(&file).unwrap(), bytes);
            let mut earlier = loaded;
            earlier.laser.ops.clear();
            save(&earlier).unwrap();
            assert_eq!(std::fs::read(&file).unwrap()[MAGIC.len()], if earlier.mat_photo.is_some() { 6 } else { 3 });
            assert!(read(&file).unwrap().0.laser.ops.is_empty());
        }
    }

    #[test]
    fn v7_reader_rejects_dangling_laser_ids_and_unexpected_tail() {
        use crate::laser_setup::example;
        use cameo_laser::Mode;
        let encode = |id, extra| {
            let project = Project {
                paper: Paper::default().label(), size_mm: Paper::default().area(),
                inches: false, marks: RegMarks::default(), print_cut_lines: false,
                shapes: vec![Object::capture(&Shape::drawn(1, Kind::Rect, 1., 2., 3., 4.), &mut vec![])],
                images: vec![],
            };
            let laser = LaserSetup { ops: vec![example(1, Mode::Cut, vec![id])] };
            let layers: Vec<(u64, Layer)> = vec![];
            let mut manifest = postcard::to_allocvec(&(project, layers, None::<MatPhoto>, laser)).unwrap();
            if extra { manifest.push(0); }
            let mut bytes = MAGIC.to_vec();
            bytes.push(7);
            let mut stream = GzEncoder::new(bytes, Compression::fast());
            stream.write_all(&(manifest.len() as u32).to_le_bytes()).unwrap();
            stream.write_all(&manifest).unwrap();
            stream.finish().unwrap()
        };
        assert!(decode(&encode(1, false)[..]).is_ok());
        assert!(decode(&encode(2, false)[..]).is_err());
        assert!(decode(&encode(1, true)[..]).is_err());
    }

    #[test]
    fn an_invalid_update_leaves_the_previous_save_intact() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("Design.cameo");
        let save = |d: &Doc| write(&file, d, Paper::default(), RegMarks::default(), false);
        save(&Doc::default()).unwrap();
        let mut d = Doc::from_shapes(vec![Shape::drawn(5, Kind::Line, 0., 3., 0., 4.)]);
        save(&d).unwrap();
        d.shapes[0].x = f64::NAN;
        assert!(save(&d).is_err());
        d.shapes[0].x = 0.;
        d.shapes.push(d.shapes[0].clone());
        assert!(save(&d).is_err());
        assert_eq!(read(&file).unwrap().0.shapes, d.shapes[..1]);
        let mut bytes = std::fs::read(file).unwrap();
        assert!(decode(&bytes[..bytes.len() - 1]).is_err());
        let crc = bytes.len() - 8;
        bytes[crc] ^= 1;
        assert!(decode(&bytes[..]).is_err());
        bytes[MAGIC.len()] = VERSION + 1;
        assert!(decode(&bytes[..]).is_err());
        assert!(decode(&b"not a design"[..]).is_err());
    }
}

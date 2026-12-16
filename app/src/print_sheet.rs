//! Print sheet output: the design, registration marks and mat geometry
//! rendered to a PDF file, for the system print dialog (or direct
//! print-to-PDF for testing).
//!
//! The PDF is written by hand (PDF 1.4, no dependencies): a single page at
//! the mat's size in points, vector paths for the marks and cut shapes.
//! Pictures would be embedded images (later; the reg-marks goal ships
//! vector-only output).

use crate::doc::{Doc, Kind};
use crate::regmarks::{self, RegMarks};

/// Points per millimetre.
const PT_PER_MM: f64 = 72.0 / 25.4;

/// A picture to embed: RGB pixels (row-major, top row first) and the frame
/// on the mat, mm.
pub struct SheetImage {
    pub rgb: Vec<u8>,
    pub width: u32,
    pub height: u32,
    /// The frame's three corners on the mat, mm (top-left, top-right,
    /// bottom-left), with the shape's rotation and flips applied.
    pub tl: (f64, f64),
    pub tr: (f64, f64),
    pub bl: (f64, f64),
    /// Whether the image has any transparent pixels (drives the SMask).
    pub has_alpha: bool,
    /// The alpha channel when `has_alpha` (width×height bytes).
    pub alpha: Vec<u8>,
}

/// Collects the print images of a document's Picture shapes. Pictures print
/// at their mat position and size; rotation is ignored for now (the canvas
/// places pictures upright).
pub fn images_of(doc: &Doc) -> Result<Vec<SheetImage>, String> {
    let mut out = vec![];
    for s in &doc.shapes {
        let Kind::Picture(p) = &s.kind else { continue };
        let raster = &p.picture.0;
        // Store RGB and the optional grayscale mask as separate PDF streams.
        let mut rgb = Vec::with_capacity((raster.width * raster.height * 3) as usize);
        for px in raster.rgba.as_chunks::<4>().0 {
            rgb.extend_from_slice(&px[..3]);
        }
        let has_alpha = raster.rgba.as_chunks::<4>().0.iter().any(|px| px[3] != 255);
        let alpha: Vec<u8> = if has_alpha {
            raster.rgba.as_chunks::<4>().0.iter().map(|px| px[3]).collect()
        } else {
            vec![]
        };
        // the frame's turned corners on the mat, flips applied by mirroring
        // the corners' order: flip_x swaps left/right, flip_y swaps top/bottom
        let corners = s.corners(); // TL, TR, BR, BL in mat mm (turn applied)
        let [mut tl, mut tr, mut br, mut bl] = corners;
        if s.flip_x {
            std::mem::swap(&mut tl, &mut tr);
            std::mem::swap(&mut bl, &mut br);
        }
        if s.flip_y {
            std::mem::swap(&mut tl, &mut bl);
            std::mem::swap(&mut tr, &mut br);
        }
        let _ = br;
        out.push(SheetImage {
            rgb,
            width: raster.width,
            height: raster.height,
            tl,
            tr,
            bl,
            has_alpha,
            alpha,
        });
    }
    Ok(out)
}

/// Builds the PDF for one sheet: `w` × `h` mm, the shapes at their mat
/// positions (y flipped, PDF grows upward), pictures as embedded images,
/// reg marks on top when enabled.
pub fn sheet_pdf(doc: &Doc, marks: &RegMarks, w_mm: f64, h_mm: f64, print_cut_lines: bool) -> Vec<u8> {
    let images = images_of(doc).unwrap_or_default();
    sheet_pdf_with(doc, marks, w_mm, h_mm, &images, print_cut_lines)
}

/// [`sheet_pdf`] with explicit print images (for tests and callers that
/// hold their own picture pixels).
pub fn sheet_pdf_with(doc: &Doc, marks: &RegMarks, w_mm: f64, h_mm: f64, images: &[SheetImage], print_cut_lines: bool) -> Vec<u8> {
    let w = w_mm * PT_PER_MM;
    let h = h_mm * PT_PER_MM;
    let to_pt = |(x, y): (f64, f64)| (x * PT_PER_MM, h - y * PT_PER_MM); // flip y

    let mut content = String::new();
    // walk the shapes in document order: pictures and vectors interleave,
    // so stacking is preserved (a picture between two vectors stays put)
    let mut pic_i = 0usize;
    for s in doc.shapes.iter() {
        if matches!(s.kind, crate::doc::Kind::Picture(_)) {
            if let Some(img) = images.get(pic_i) {
                draw_picture(&mut content, img, pic_i, h);
                pic_i += 1;
            }
            continue;
        }
        draw_shape_artwork(&mut content, s, h);
    }
    // cut lines: printed only when the sheet asks for them (the
    // print-and-cut default prints the artwork; the cutter does the lines)
    if print_cut_lines {
        content.push_str("0 G 0 g\n");
        for s in doc.shapes.iter() {
            if !matches!(s.output, crate::doc::Output::Cut) || matches!(s.kind, crate::doc::Kind::Picture(_)) {
                continue;
            }
            for c in s.world() {
                let pts: Vec<(f64, f64)> = c.iter().map(|&p| to_pt(p)).collect();
                content.push_str(&fmt_path(&pts, c.len() > 2 && c.first() == c.last()));
                content.push_str("S\n");
            }
        }
    }

    if marks.enabled {
        content.push_str("0 G 0 g\n"); // marks are always black
        for (square, parts) in regmarks::all_marks(marks, w_mm, h_mm) {
            match marks.style {
                crate::regmarks::RegStyle::Type1 => {
                    // solid black square, then the white crosshair clipped to
                    // the square (white outside would be invisible on paper)
                    let pts: Vec<(f64, f64)> = square.iter().map(|&p| to_pt(p)).collect();
                    content.push_str(&fmt_path(&pts, true));
                    content.push_str("f\n");
                    content.push_str("1 g\n"); // white fill
                    for cross_part in &parts {
                        let pts: Vec<(f64, f64)> = cross_part.iter().map(|&p| to_pt(p)).collect();
                        content.push_str(&fmt_path(&pts, true));
                        content.push_str("f\n");
                    }
                    content.push_str("0 g\n"); // back to black
                }
                crate::regmarks::RegStyle::Type2 => {
                    // thick square ring (outer + inner as one even-odd fill)
                    // plus stroked diagonals
                    let outer: Vec<(f64, f64)> = square.iter().map(|&p| to_pt(p)).collect();
                    let t = marks.thickness_mm * 2.0;
                    let half = marks.length_mm / 2.0;
                    let (cx, cy) = (cx_of(&outer), cy_of(&outer));
                    let inner: Vec<(f64, f64)> = [
                        (cx - half + t, cy - half + t),
                        (cx + half - t, cy - half + t),
                        (cx + half - t, cy + half - t),
                        (cx - half + t, cy + half - t),
                        (cx - half + t, cy - half + t),
                    ].iter().map(|&(x, y)| to_pt((x, y))).collect();
                    content.push_str(&fmt_path(&outer, true));
                    content.push_str(&fmt_path(&inner, true));
                    content.push_str("f*\n"); // even-odd: the ring, not the middle
                    content.push_str("1.5 w\n");
                    // the last two parts are the diagonals
                    for part in parts.iter().skip(2) {
                        let pts: Vec<(f64, f64)> = part.iter().map(|&p| to_pt(p)).collect();
                        content.push_str(&fmt_path(&pts, false));
                        content.push_str("S\n");
                    }
                    content.push_str("1 w\n");
                }
            }
        }
    }

    let content_bytes = content.into_bytes();
    let mut objects: Vec<Vec<u8>> = vec![];
    // 1: catalog, 2: pages, 3: page, 4: content stream, 5+: one image per Picture
    let first_image_obj = 5usize;
    objects.push(b"<< /Type /Catalog /Pages 2 0 R >>".to_vec());
    objects.push(b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec());
    let xobjects = if images.is_empty() {
        String::new()
    } else {
        let list: Vec<String> = (0..images.len()).map(|i| format!("/Im{i} {} 0 R", first_image_obj + i)).collect();
        format!(" /XObject << {} >>", list.join(" "))
    };
    objects.push(format!(
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {w:.2} {h:.2}] /Contents 4 0 R /Resources <<{xobjects} >> >>",
        w = w,
        h = h
    ).into_bytes());
    objects.push(format!("<< /Length {} >>\nstream\n", content_bytes.len()).into_bytes());
    // SMask object numbers: one per image that has transparency, after all
    // the images. Images without a mask have no SMask object.
    let mut next_smask = first_image_obj + images.len();
    let mut smask_objects: Vec<Option<u32>> = vec![];
    for img in images {
        if img.has_alpha {
            smask_objects.push(Some(next_smask as u32));
            next_smask += 1;
        } else {
            smask_objects.push(None);
        }
    }
    // image XObjects: uncompressed RGB streams, with SMask when transparent
    for (i, img) in images.iter().enumerate() {
        let smask_ref = if img.has_alpha {
            match smask_objects[i] {
                Some(n) => format!(" /SMask {} 0 R", n),
                None => String::new(),
            }
        } else {
            String::new()
        };
        objects.push(format!(
            "<< /Type /XObject /Subtype /Image /Width {} /Height {} /ColorSpace /DeviceRGB /BitsPerComponent 8{smask_ref} /Length {} >>\nstream\n",
            img.width, img.height, img.rgb.len()
        ).into_bytes());
    }
    // Keep the mask dictionaries and their stream bytes in the same order.
    let masks: Vec<_> = images.iter().filter(|img| img.has_alpha).collect();
    for img in &masks {
        objects.push(format!(
            "<< /Type /XObject /Subtype /Image /Width {} /Height {} /ColorSpace /DeviceGray /BitsPerComponent 8 /Length {} >>\nstream\n",
            img.width, img.height, img.alpha.len()
        ).into_bytes());
    }
    // stream data is appended to object 4's body below (see write loop)

    let mut out = Vec::new();
    out.extend_from_slice(b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n");
    let mut offsets = Vec::with_capacity(objects.len() + 1);
    for (i, obj) in objects.iter().enumerate() {
        offsets.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n", i + 1).as_bytes());
        out.extend_from_slice(obj);
        if i == 3 {
            // the content stream object: data goes right after "stream\n"
            out.extend_from_slice(&content_bytes);
            out.extend_from_slice(b"\nendstream\n");
        } else if i >= 4 {
            // objects 0..3 are catalog/pages/page/content; 4+ are the images
            // and their SMasks (object number = index + 1)
            let image_at = i - 4;
            if image_at < images.len() {
                out.extend_from_slice(&images[image_at].rgb);
            } else {
                // SMask objects follow the images
                let smask_at = image_at - images.len();
                out.extend_from_slice(&masks[smask_at].alpha);
            }
            out.extend_from_slice(b"\nendstream\n");
        }
        out.extend_from_slice(b"endobj\n");
    }
    offsets.push(out.len());
    let xref_at = out.len();
    out.extend_from_slice(format!("xref\n0 {}\n", objects.len() + 1).as_bytes());
    out.extend_from_slice(b"0000000000 65535 f \n");
    for off in &offsets[..objects.len()] {
        out.extend_from_slice(format!("{:010} 00000 n \n", off).as_bytes());
    }
    out.extend_from_slice(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{}\n%%EOF\n",
            objects.len() + 1,
            xref_at
        )
        .as_bytes(),
    );
    out
}

/// The mean x of a contour's points (the square's centre in this use).
fn cx_of(pts: &[(f64, f64)]) -> f64 {
    pts.iter().map(|p| p.0).sum::<f64>() / pts.len() as f64
}
/// The mean y of a contour's points.
fn cy_of(pts: &[(f64, f64)]) -> f64 {
    pts.iter().map(|p| p.1).sum::<f64>() / pts.len() as f64
}

/// Formats a closed path as `m`/`l` operators.
fn fmt_path(pts: &[(f64, f64)], closed: bool) -> String {
    let mut s = String::new();
    if let Some((x0, y0)) = pts.first() {
        s.push_str(&format!("{x0:.2} {y0:.2} m\n"));
        for (x, y) in pts.iter().skip(1) {
            s.push_str(&format!("{x:.2} {y:.2} l\n"));
        }
        if closed {
            s.push_str("h\n");
        }
    }
    s
}

/// Writes the sheet to `path` — the print-to-PDF test path.
pub fn write_pdf(doc: &Doc, marks: &RegMarks, w_mm: f64, h_mm: f64, path: &std::path::Path) -> Result<(), String> {
    write_pdf_opts(doc, marks, w_mm, h_mm, path, false)
}

/// Artwork (any shape's frame) overlapping the marks or the sheet edge.
pub fn artwork_overlaps_marks(doc: &Doc, marks: &RegMarks, w_mm: f64, h_mm: f64) -> Vec<String> {
    if !marks.enabled {
        return vec![];
    }
    let ((ax0, ay0), (ax1, ay1)) = marks.cut_area(w_mm, h_mm);
    let mut names = vec![];
    for s in &doc.shapes {
        let (a, b) = s.world_bounds();
        if a.0 < ax0 || a.1 < ay0 || b.0 > ax1 || b.1 > ay1 {
            names.push(s.name());
        }
    }
    names
}

/// [`write_pdf`] with the cut lines drawn too.
pub fn write_pdf_opts(doc: &Doc, marks: &RegMarks, w_mm: f64, h_mm: f64, path: &std::path::Path, print_cut_lines: bool) -> Result<(), String> {
    if marks.enabled {
        marks.validate(w_mm, h_mm)?;
    }
    let overlaps = artwork_overlaps_marks(doc, marks, w_mm, h_mm);
    if !overlaps.is_empty() {
        return Err(format!(
            "These shapes overlap the registration marks — move them inside the marked area: {}",
            overlaps.join(", ")
        ));
    }
    let bytes = sheet_pdf(doc, marks, w_mm, h_mm, print_cut_lines);
    std::fs::write(path, bytes).map_err(|e| format!("writing {}: {e}", path.display()))
}

/// Prints the sheet through the system's printing path. `title` names the
/// job. On macOS the print dialog itself is the sheet of the default
/// printer: the PDF is handed to `lp`, which routes to CUPS. Without any
/// printer configured the error says so, and the caller can fall back to
/// [`write_pdf`] (print-to-PDF).
pub fn print(doc: &Doc, marks: &RegMarks, w_mm: f64, h_mm: f64, title: &str) -> Result<(), String> {
    print_opts(doc, marks, w_mm, h_mm, title, false)
}

/// [`print`] with the cut lines drawn too.
pub fn print_opts(doc: &Doc, marks: &RegMarks, w_mm: f64, h_mm: f64, title: &str, print_cut_lines: bool) -> Result<(), String> {
    // any configured queue? `lpstat -e` lists them
    let printers = std::process::Command::new("lpstat")
        .arg("-e")
        .output()
        .map_err(|e| format!("running lpstat: {e}"))?;
    if !printers.status.success() || printers.stdout.is_empty() {
        return Err("No printer configured — save the print sheet as a PDF instead.".into());
    }
    let bytes = sheet_pdf(doc, marks, w_mm, h_mm, print_cut_lines);
    let tmp = std::env::temp_dir().join(format!("cameo-craft-print-{title}.pdf"));
    std::fs::write(&tmp, &bytes).map_err(|e| format!("writing {}: {e}", tmp.display()))?;
    let status = std::process::Command::new("lp")
        .arg("-t")
        .arg(title)
        .arg(&tmp)
        .status()
        .map_err(|e| format!("running lp: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("lp exited with {status}"))
    }
}

#[allow(unused)]
fn kind_note(k: &Kind) {}

/// Mat height in PDF points (for the y-flip closure).
fn to_pt_f(p: (f64, f64), h_pt: f64) -> (f64, f64) {
    (p.0 * PT_PER_MM, h_pt - p.1 * PT_PER_MM)
}

/// Draws one picture at its mat frame.
fn draw_picture(content: &mut String, img: &SheetImage, i: usize, h_pt: f64) {
    let (tl, tr, bl) = (to_pt_f(img.tl, h_pt), to_pt_f(img.tr, h_pt), to_pt_f(img.bl, h_pt));
    // The cm maps the unit image square (0..1) onto the frame: origin at the
    // frame's bottom-left, u toward the top-right, v toward the top-left.
    // PDF image space has its first row at v=1, so the picture's top row
    // lands on the frame's top edge.
    let (ux, uy) = (tr.0 - tl.0, tr.1 - tl.1);
    let (vx, vy) = (tl.0 - bl.0, tl.1 - bl.1);
    let (a, b) = (ux, uy);
    let (c, d) = (vx, vy);
    content.push_str(&format!(
        "q {a:.6} {b:.6} {c:.6} {d:.6} {:.2} {:.2} cm /Im{i} Do Q\n",
        bl.0, bl.1
    ));
}

/// Draws one non-picture shape's artwork: its fill (even-odd with holes)
/// and its line stroke, in the shape's Style colours.
fn draw_shape_artwork(content: &mut String, s: &crate::doc::Shape, h_pt: f64) {
    if s.fill.is_none() && s.line.is_none() {
        return;
    }
    let world = s.world();
    // fill: even-odd across all contours so holes stay open. A single
    // closed contour fills with plain f (f* on one subpath also works,
    // but f is the honest operator for it).
    if let Some(fill) = s.fill {
        content.push_str(&format!("{} {} {} rg\n", fill[0] as f64 / 255.0, fill[1] as f64 / 255.0, fill[2] as f64 / 255.0));
        let mut any_closed = false;
        for c in &world {
let is_closed = c.len() > 2 && c.first() == c.last();
any_closed |= is_closed;
let pts: Vec<(f64, f64)> = c.iter().map(|&p| to_pt_f(p, h_pt)).collect();
content.push_str(&fmt_path(&pts, is_closed));
        }
        if any_closed {
content.push_str(if world.len() > 1 { "f*\n" } else { "f\n" });
        }
    }
    // line
    if let Some(line) = s.line {
        content.push_str(&format!("{} {} {} RG\n", line[0] as f64 / 255.0, line[1] as f64 / 255.0, line[2] as f64 / 255.0));
        content.push_str("0.75 w\n");
        for c in &world {
let pts: Vec<(f64, f64)> = c.iter().map(|&p| to_pt_f(p, h_pt)).collect();
content.push_str(&fmt_path(&pts, c.len() > 2 && c.first() == c.last()));
content.push_str("S\n");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doc::{Kind, Output, Shape};
    use crate::regmarks::RegMarks;

    fn doc_with_square() -> Doc {
        let mut d = Doc::default();
        let a = d.next_id();
        d.shapes.push(Shape::drawn(a, Kind::Rect, 30.0, 30.0, 20.0, 20.0));
        d.selected = vec![a];
        d
    }

    #[test]
    fn pdf_starts_with_header_and_ends_with_eof() {
        let d = doc_with_square();
        let pdf = sheet_pdf(&d, &RegMarks::default(), 210.0, 297.0, false);
        assert!(pdf.starts_with(b"%PDF-1.4"));
        assert!(pdf.ends_with(b"%%EOF\n"));
        assert!(pdf.windows(5).any(|w| w == b"xref\n"), "has xref");
        assert!(pdf.windows(8).any(|w| w == b"trailer\n"), "has trailer");
    }

    #[test]
    fn page_is_the_mat_size_in_points() {
        let d = doc_with_square();
        let pdf = sheet_pdf(&d, &RegMarks::default(), 210.0, 297.0, false);
        let text = String::from_utf8_lossy(&pdf);
        // 210mm = 595.28pt, 297mm = 841.89pt
        assert!(text.contains("/MediaBox [0 0 595.28 841.89]"), "MediaBox for A4");
    }

    #[test]
    fn marks_appear_at_the_four_inset_corners() {
        let d = Doc::default();
        let marks = RegMarks { enabled: true, ..RegMarks::default() };
        let pdf = sheet_pdf(&d, &marks, 210.0, 297.0, false);
        let text = String::from_utf8_lossy(&pdf);
        // top-left mark centre (10,10)mm → in pt: x=28.35, y flipped = 841.89-28.35=813.54
        assert!(text.contains("14.17 827.72 m"), "top-left square starts at 14.17 827.72; got: {}", {
            let sample: String = text.lines().skip(4).take(14).collect::<Vec<_>>().join(" | ");
            sample
        });
        // count the four square starts
        let n = text.matches(" m\n").count();
        assert!(n >= 8, "at least 4 squares + arms, got {n} m ops");
    }

    #[test]
    fn skip_shapes_are_not_printed() {
        let mut d = doc_with_square();
        d.shapes[0].output = Output::Skip;
        let pdf = sheet_pdf(&d, &RegMarks::default(), 210.0, 297.0, false);
        let text = String::from_utf8_lossy(&pdf);
        // the square at 10..30mm → 28.35..85.04pt; with marks off only shape strokes appear
        let with_skip = text.matches(" l\n").count();
        let marks = RegMarks { enabled: false, ..RegMarks::default() };
        let empty = sheet_pdf(&Doc::default(), &marks, 210.0, 297.0, false);
        assert_eq!(with_skip, String::from_utf8_lossy(&empty).matches(" l\n").count(), "Skip shape contributes nothing");
    }

    #[test]
    fn mixed_images_keep_valid_mask_references() {
        let mut d = Doc::default();
        let op = craft::trace::Raster::new(2, 2, vec![255u8, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 0, 255]).unwrap();
        let outline = vec![vec![(0.0, 0.0), (20.0, 0.0), (20.0, 20.0), (0.0, 20.0), (0.0, 0.0)]];
        let mut s1 = Shape::new(d.next_id(), Kind::Picture(crate::picture::PictureSpec::new("opaque".into(), op)), outline.clone()).unwrap();
        s1.x = 30.0; s1.y = 30.0; s1.output = Output::Skip;
        d.shapes.push(s1);
        let mut rgba2 = vec![];
        for i in 0..16 {
            rgba2.extend_from_slice(&[0, 0, 255, if i % 2 == 0 { 255 } else { 0 }]);
        }
        let tr = craft::trace::Raster::new(4, 4, rgba2).unwrap();
        let mut s2 = Shape::new(d.next_id(), Kind::Picture(crate::picture::PictureSpec::new("trans".into(), tr)), outline).unwrap();
        s2.x = 60.0; s2.y = 30.0; s2.output = Output::Skip;
        d.shapes.push(s2);
        let marks = RegMarks { enabled: true, ..RegMarks::default() };
        let pdf = sheet_pdf(&d, &marks, 210.0, 297.0, false);
        let text = String::from_utf8_lossy(&pdf);
        assert!(text.contains("/Im0 5 0 R"), "image 0 ref");
        assert!(text.contains("/Im1 6 0 R"), "image 1 ref");
        assert!(text.contains("/SMask 7 0 R"), "smask ref on image 2 → object 7");
        let mask = [255u8, 0].repeat(8);
        let stream = [b"\nstream\n".as_slice(), &mask, b"\nendstream\n"].concat();
        assert!(pdf.windows(stream.len()).any(|s| s == stream), "missing striped alpha data");
    }

    #[test]
    fn pictures_retain_partial_opacity_above_half() {
        let rgba = [128, 192, 254, 255].into_iter().flat_map(|a| [255, 0, 0, a]).collect();
        let raster = craft::trace::Raster::new(4, 1, rgba).unwrap();
        let pic = crate::picture::PictureSpec::new("alpha".into(), raster);
        let outline = pic.outline();
        let mut d = Doc::default();
        let id = d.next_id();
        d.shapes.push(Shape::new(id, Kind::Picture(pic), outline).unwrap());
        let images = images_of(&d).unwrap();
        assert_eq!(images[0].alpha, [128, 192, 254, 255]);
    }

    #[test]
    fn pictures_are_embedded_as_image_xobjects() {
        let mut d = Doc::default();
        let a = d.next_id();
        // a 2×2 red image placed at (10,10) at 20×20 mm
        let px = craft::trace::Raster::new(2, 2, vec![255u8, 0, 0, 255, 255u8, 0, 0, 255, 255u8, 0, 0, 255, 255u8, 0, 0, 255]).unwrap();
        let outline = vec![vec![(0.0, 0.0), (20.0, 0.0), (20.0, 20.0), (0.0, 20.0), (0.0, 0.0)]];
        let mut sh = Shape::new(a, Kind::Picture(crate::picture::PictureSpec::new("pic".into(), px)), outline).unwrap();
        sh.x = 10.0;
        sh.y = 10.0;
        sh.output = Output::Skip;
        d.shapes.push(sh);
        let pdf = sheet_pdf(&d, &RegMarks::default(), 210.0, 297.0, false);
        let text = String::from_utf8_lossy(&pdf);
        assert!(text.contains("/Subtype /Image"), "image XObject present");
        assert!(text.contains("/Width 2"), "image width");
        assert!(text.contains("/Im0 5 0 R"), "page references the image");
        assert!(text.contains("/Im0 Do"), "content draws the image");
    }

    #[test]
    fn write_pdf_produces_a_file() {
        let d = doc_with_square();
        let path = std::env::temp_dir().join("cameo-test-sheet.pdf");
        write_pdf(&d, &RegMarks::default(), 210.0, 297.0, &path).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        assert!(bytes.starts_with(b"%PDF-1.4"));
        let _ = std::fs::remove_file(&path);
    }

    /// Generates /tmp/cameo-sample.pdf with marks + a square for eyeballing
    /// in Preview. Run with: cargo test -p cameo-craft print_sheet::tests::sample -- --nocapture --ignored
    #[test]
    #[ignore]
    fn sample() {
        let mut d = Doc::default();
        let a = d.next_id();
        d.shapes.push(Shape::drawn(a, Kind::Rect, 40.0, 40.0, 80.0, 80.0));
        let m = RegMarks { enabled: true, ..RegMarks::default() };
        let path = std::env::temp_dir().join("cameo-sample.pdf");
        write_pdf(&d, &m, 210.0, 297.0, &path).unwrap();
        println!("wrote {}", path.display());
    }

    /// Sample matching the UI: marks on + cut lines on + a picture and a
    /// cut shape — what the Save command writes with both switches on.
    #[test]
    #[ignore]
    fn sample_full() {
        let mut d = Doc::default();
        let a = d.next_id();
        d.shapes.push(Shape::drawn(a, Kind::Rect, 40.0, 40.0, 80.0, 80.0));
        let mut rgba = vec![];
        for y in 0..4 {
            for x in 0..4 {
                let on = (x + y) % 2 == 0;
                rgba.extend_from_slice(if on { &[30, 30, 30, 255] } else { &[240, 240, 240, 255] });
            }
        }
        let px = craft::trace::Raster::new(4, 4, rgba).unwrap();
        let outline = vec![vec![(0.0, 0.0), (100.0, 0.0), (100.0, 70.0), (0.0, 70.0), (0.0, 0.0)]];
        let mut sh = Shape::new(d.next_id(), Kind::Picture(crate::picture::PictureSpec::new("checker".into(), px)), outline).unwrap();
        sh.x = 30.0;
        sh.y = 30.0;
        sh.output = Output::Skip;
        d.shapes.push(sh);
        let m = RegMarks { enabled: true, ..RegMarks::default() };
        let path = std::env::temp_dir().join("cameo-full.pdf");
        write_pdf_opts(&d, &m, 210.0, 297.0, &path, true).unwrap();
        println!("wrote {}", path.display());
    }

    #[test]
    fn single_contour_fill_and_marks() {
        let mut d = Doc::default();
        let a = d.next_id();
        let mut sh = Shape::drawn(a, Kind::Rect, 30.0, 30.0, 30.0, 30.0);
        sh.fill = Some([200, 30, 30]);
        sh.line = Some([0, 0, 0]);
        d.shapes.push(sh);
        let marks = RegMarks { enabled: true, ..RegMarks::default() };
        let pdf = sheet_pdf(&d, &marks, 210.0, 297.0, false);
        let text = String::from_utf8_lossy(&pdf);
        // the fill colour appears exactly once
        assert_eq!(text.matches(" rg\n").count(), 1, "one fill; content: {}", {
            let i = text.find(" rg\n").map(|i| &text[i-80..i+160]).unwrap_or("none");
            i.to_string()
        });
        // the marks are black: 4 squares filled with 0 g
        assert!(text.matches("0 g\n").count() >= 4, "black marks");
        assert!(text.contains("f\n") || text.contains("f*\n"), "the square fills");
    }

    /// Sample with a picture + marks: /tmp/cameo-picture.pdf
    #[test]
    #[ignore]
    fn sample_picture() {
        let mut d = Doc::default();
        let a = d.next_id();
        // a 4×4 checker, placed at 30,30 at 100×70 mm
        let mut rgba = vec![];
        for y in 0..4 {
            for x in 0..4 {
                let on = (x + y) % 2 == 0;
                rgba.extend_from_slice(if on { &[30, 30, 30, 255] } else { &[240, 240, 240, 255] });
            }
        }
        let px = craft::trace::Raster::new(4, 4, rgba).unwrap();
        let outline = vec![vec![(0.0, 0.0), (100.0, 0.0), (100.0, 70.0), (0.0, 70.0), (0.0, 0.0)]];
        let mut sh = Shape::new(a, Kind::Picture(crate::picture::PictureSpec::new("checker".into(), px)), outline).unwrap();
        sh.x = 30.0;
        sh.y = 30.0;
        sh.output = Output::Skip;
        d.shapes.push(sh);
        let m = RegMarks { enabled: true, ..RegMarks::default() };
        let path = std::env::temp_dir().join("cameo-picture.pdf");
        write_pdf(&d, &m, 210.0, 297.0, &path).unwrap();
        println!("wrote {}", path.display());
    }
}
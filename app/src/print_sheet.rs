//! PDF print sheets in document order. Only artwork, optional cut lines and
//! the four black registration strokes print. The hatch and border are UI guides.

use crate::doc::{Doc, Kind, Pt, Shape};
use crate::regmarks::{Guides, RegMarks};
use crate::bleed::{blank, image_corners};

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

/// Embed placed pictures in document order with their page transforms.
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
        let [tl, tr, bl] = image_corners(s);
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
    let mut bleeds = vec![];
    for s in doc.shapes.iter() {
        if let Kind::Picture(p) = &s.kind {
            if let Some(img) = images.get(pic_i) {
                draw_picture(&mut content, img, pic_i, h);
                pic_i += 1;
                if let Some(ink) = p.bleed.ink(&p.picture, (s.w, s.h)) {
                    let [tl, tr, bl] = ink.frame(s);
                    let overlay = SheetImage {
                        rgb: ink.rgba.iter().flat_map(|px| px[..3].iter().copied()).collect(),
                        alpha: ink.rgba.iter().map(|px| px[3]).collect(),
                        width: ink.width as u32,
                        height: ink.height as u32,
                        tl, tr, bl,
                        has_alpha: true,
                    };
                    draw_picture(&mut content, &overlay, images.len() + bleeds.len(), h);
                    bleeds.push(overlay);
                }
            }
            continue;
        }
        draw_shape_artwork(&mut content, s, h);
    }
    // cut lines: printed only when the sheet asks for them (the
    // print-and-cut default prints the artwork; the cutter does the lines)
    if print_cut_lines {
        content.push_str("0 G 0 g\n");
        for c in doc.cut_contours() {
            let pts: Vec<(f64, f64)> = c.iter().map(|&p| to_pt(p)).collect();
            content.push_str(&fmt_path(&pts, c.len() > 2 && c.first() == c.last()));
            content.push_str("S\n");
        }
    }

    if let Some(guides) = marks.guides((w_mm, h_mm)) {
        // Isolate the black stroke from artwork colours and cut-line weights.
        // Butt caps end at the configured length. The elbow has a square join.
        content.push_str(&format!("q 0 G 0 J 0 j {:.5} w\n", guides.thickness() * PT_PER_MM));
        for corner in guides.corners() {
            content.push_str(&fmt_path(&corner.map(to_pt), false));
            content.push_str("S\n");
        }
        content.push_str("Q\n");
    }

    let images: Vec<_> = images.iter().chain(&bleeds).collect();
    pdf(w, h, content.as_bytes(), &images, false)
}

fn pdf(w: f64, h: f64, content_bytes: &[u8], images: &[&SheetImage], scale_labels: bool) -> Vec<u8> {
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
    let font = if scale_labels { " /Font << /F1 << /Type /Font /Subtype /Type1 /BaseFont /Helvetica >> >>" } else { "" };
    objects.push(format!(
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {w:.2} {h:.2}] /Contents 4 0 R /Resources <<{xobjects}{font} >> >>",
    ).into_bytes());
    objects.push(format!("<< /Length {} >>\nstream\n", content_bytes.len()).into_bytes());
    // SMask object numbers: one per image that has transparency, after all
    // the images. Images without a mask have no SMask object.
    let mut next_smask = first_image_obj + images.len();
    let mut smask_objects: Vec<Option<u32>> = vec![];
    for &img in images {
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
            out.extend_from_slice(content_bytes);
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

/// Formats an open or closed path as `m`/`l` operators.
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

/// A full-page PNG or PDF can have blank margins over the registration
/// guides. Check the footprint of each run of ink, including the full area
/// of the first and last pixels. Gaps can cross a corner after rotation.
fn fits_guides(shape: &Shape, guides: Guides) -> bool {
    if shape.world().iter().all(|c| guides.allows(c)) {
        return true;
    }
    let Kind::Picture(p) = &shape.kind else { return false };
    let image = &p.picture.0;
    if image.width == 0 || image.height == 0 {
        return false;
    }
    let [a, b, c] = image_corners(shape);
    let point = |x: usize, y: usize| {
        let u = x as f64 / image.width as f64;
        let v = y as f64 / image.height as f64;
        (a.0 + u * (b.0 - a.0) + v * (c.0 - a.0), a.1 + u * (b.1 - a.1) + v * (c.1 - a.1))
    };
    for (y, row) in image.rgba.as_chunks::<4>().0.chunks_exact(image.width as usize).enumerate() {
        let mut x = 0;
        while x < row.len() {
            if blank(&row[x]) {
                x += 1;
                continue;
            }
            let start = x;
            while x < row.len() && !blank(&row[x]) {
                x += 1;
            }
            let tl = point(start, y);
            if !guides.allows(&[tl, point(x, y), point(x, y + 1), point(start, y + 1), tl]) {
                return false;
            }
        }
    }
    true
}

fn bleed_fits_guides(shape: &Shape, guides: Guides) -> bool {
    let Kind::Picture(p) = &shape.kind else { return true };
    let Some(ink) = p.bleed.ink(&p.picture, (shape.w, shape.h)) else { return true };
    let point = ink.point_map(shape);
    let clear = |start, end, y, bottom| {
        let tl = point(start, y);
        guides.allows(&[tl, point(end, y), point(end, bottom), point(start, bottom), tl])
    };
    if clear(0, ink.width, 0, ink.height) {
        return true;
    }
    // Check actual ink, including the full area of pixels in each run.
    for (y, row) in ink.rgba.chunks_exact(ink.width).enumerate() {
        let mut x = 0;
        while x < row.len() {
            if blank(&row[x]) {
                x += 1;
                continue;
            }
            let start = x;
            while x < row.len() && !blank(&row[x]) {
                x += 1;
            }
            if !clear(start, x, y, y + 1) {
                return false;
            }
        }
    }
    true
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum SheetIssue {
    Marks(String),
    Padding { id: u64, reason: String },
    RegistrationZone { id: u64, name: String },
    BleedRegistration { id: u64, name: String },
}

/// Keep issue IDs for locating objects in Design. Report each object at most
/// once per issue even when several of its contours cross the same boundary.
pub(super) fn sheet_issues(doc: &Doc, marks: &RegMarks, size: Pt, print_cut_lines: bool) -> Vec<SheetIssue> {
    let guides = marks.guides(size);
    if guides.is_some() && let Err(reason) = marks.validate(size.0, size.1) {
        return vec![SheetIssue::Marks(reason)];
    }

    let mut issues = vec![];
    for shape in &doc.shapes {
        let mut cuts_clear = true;
        if shape.padded() && (guides.is_some() || print_cut_lines) {
            match shape.cut_paths() {
                Ok(paths) => {
                    cuts_clear = guides.is_none_or(|guides| paths.iter().all(|path| guides.allows(path)));
                }
                Err(reason) => issues.push(SheetIssue::Padding { id: shape.id, reason }),
            }
        }
        if let Some(guides) = guides {
            if !fits_guides(shape, guides) || !cuts_clear {
                issues.push(SheetIssue::RegistrationZone { id: shape.id, name: doc.object_name(shape) });
            } else if !bleed_fits_guides(shape, guides) {
                issues.push(SheetIssue::BleedRegistration { id: shape.id, name: doc.object_name(shape) });
            }
        }
    }
    issues
}

/// Print and PDF export use the same issue list as the sheet review.
pub fn check_artwork(doc: &Doc, marks: &RegMarks, w: f64, h: f64, print_cut_lines: bool) -> Result<(), String> {
    let issues = sheet_issues(doc, marks, (w, h), print_cut_lines);
    let mut names = vec![];
    let mut bleed = vec![];
    for issue in issues {
        match issue {
            SheetIssue::Marks(reason) | SheetIssue::Padding { reason, .. } => return Err(reason),
            SheetIssue::RegistrationZone { name, .. } => names.push(name),
            SheetIssue::BleedRegistration { name, .. } => bleed.push(name),
        }
    }
    let mut messages = vec![];
    if !names.is_empty() {
        messages.push(format!("Move {} inside the red border and clear of the hatched corners.", names.join(", ")));
    }
    if !bleed.is_empty() {
        messages.push(format!("Reduce Print bleed or move {} clear of the reserved registration areas.", bleed.join(", ")));
    }
    if messages.is_empty() { Ok(()) } else { Err(messages.join(" ")) }
}

/// The PDF and the readout must agree, even on small custom paper.
pub(super) fn scale_span((w, h): Pt) -> Result<f64, String> {
    if !w.is_finite() || !h.is_finite() || w.min(h) < 70.0 {
        return Err("Choose paper at least 70 mm wide and tall for the scale check.".into());
    }
    Ok(if w.min(h) >= 120.0 { 100.0 } else { 50.0 })
}

/// Printable scale target with two orthogonal sides measured between
/// the centres of their end ticks. Registration and artwork are absent.
pub(super) fn scale_check(size: Pt) -> Result<Vec<u8>, String> {
    use std::fmt::Write as _;
    let (w, h) = size;
    let span = scale_span(size)?;
    let start = ((w - span) / 2.0, (h - span) / 2.0 + 3.0);
    let point = |(x, y)| to_pt_f((x, y), h * PT_PER_MM);
    let (x, y) = start;
    let mut stream = String::from("0 G 0 g 0 J 0.6 w\n");
    let mut line = |a, b| {
        let (ax, ay) = point(a);
        let (bx, by) = point(b);
        writeln!(stream, "{ax:.5} {ay:.5} m {bx:.5} {by:.5} l S").unwrap();
    };
    line((x, y), (x + span, y));
    line((x, y), (x, y + span));
    for delta in [0.0, span] {
        line((x + delta, y - 2.0), (x + delta, y + 2.0));
        line((x - 2.0, y + delta), (x + 2.0, y + delta));
    }
    let mut label = |xy, text: &str| {
        let (tx, ty) = point(xy);
        writeln!(stream, "BT /F1 9 Tf {tx:.5} {ty:.5} Td ({text}) Tj ET").unwrap();
    };
    label((x, y - 6.0), r"Print at actual size \(100%\)");
    label((x + 6.0, y + 8.0), &format!("Each side measures {span:.0} mm."));
    label((x + 6.0, y + 14.0), "Measure between tick centres.");
    Ok(pdf(w * PT_PER_MM, h * PT_PER_MM, stream.as_bytes(), &[], true))
}

/// A separate A4 target for measuring optical scale and physical placement.
pub(super) fn photo_grid() -> Vec<u8> {
    use std::fmt::Write as _;
    let (w, h) = (210.0, 297.0);
    let target = crate::mat_photo::Target::default();
    let (x, y) = target.origin;
    let (width, height) = target.span;
    let point = |p| to_pt_f(p, h * PT_PER_MM);
    let mut stream = String::from("0.75 G 0 J 0.35 w\n");
    let line = |a, b| {
        let (ax, ay) = point(a);
        let (bx, by) = point(b);
        format!("{ax:.5} {ay:.5} m {bx:.5} {by:.5} l S\n")
    };
    for i in 0..=6 {
        let u = x + i as f64 * width / 6.0;
        let v = y + i as f64 * height / 6.0;
        stream.push_str(&line((u, y), (u, y + height)));
        stream.push_str(&line((x, v), (x + width, v)));
    }
    stream.push_str("0 G 0 g 0.85 w\n");
    for (x, y) in target.points() {
        stream.push_str(&line((x - 3.0, y), (x + 3.0, y)));
        stream.push_str(&line((x, y - 3.0), (x, y + 3.0)));
    }
    let mut label = |xy, text: &str| {
        let (tx, ty) = point(xy);
        writeln!(stream, "BT /F1 10 Tf {tx:.5} {ty:.5} Td ({text}) Tj ET").unwrap();
    };
    for ((x, y), name) in target.points().into_iter().zip(["TL", "TR", "BR", "BL", "C"]) {
        label((x + 4.0, y - 3.0), name);
    }
    label((x, y + height + 12.0), "Cameo Craft mat photo calibration grid");
    label((x, y + height + 19.0), r"Print at actual size \(100%\).");
    label((x, y + height + 26.0), &format!("Measure both sides between cross centres. Nominal span: {width:.0} mm."));
    label((x, y + height + 33.0), "Pick the four corner cross centres clockwise from top left, then the centre.");
    pdf(w * PT_PER_MM, h * PT_PER_MM, stream.as_bytes(), &[], true)
}

/// [`write_pdf`] with the cut lines drawn too.
pub fn write_pdf_opts(doc: &Doc, marks: &RegMarks, w_mm: f64, h_mm: f64, path: &std::path::Path, print_cut_lines: bool) -> Result<(), String> {
    check_artwork(doc, marks, w_mm, h_mm, print_cut_lines)?;
    let bytes = sheet_pdf(doc, marks, w_mm, h_mm, print_cut_lines);
    crate::sys::fs::write(path, bytes).map_err(|e| format!("writing {}: {e}", crate::sys::shown(path)))
}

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
        // A PDF path survives graphics-state changes until it is painted
        // or discarded. An open contour here would inherit the next stroke.
        let mut closed = 0;
        for c in &world {
            if c.len() > 2 && c.first() == c.last() {
                let pts: Vec<_> = c.iter().map(|&p| to_pt_f(p, h_pt)).collect();
                content.push_str(&fmt_path(&pts, true));
                closed += 1;
            }
        }
        if closed > 0 {
            content.push_str(if closed > 1 { "f*\n" } else { "f\n" });
        }
    }
    // line
    if let Some(line) = s.line {
        content.push_str(&format!("{} {} {} RG\n", line[0] as f64 / 255.0, line[1] as f64 / 255.0, line[2] as f64 / 255.0));
        content.push_str("0.75 w\n");
        for c in &world {
            let pts: Vec<_> = c.iter().map(|&p| to_pt_f(p, h_pt)).collect();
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
        // An empty sheet prints only four open paths. No fills, guide outline or hatch.
        assert_eq!(text.matches(" m\n").count(), 4);
        assert_eq!(text.matches(" l\n").count(), 8);
        assert_eq!(text.matches("\nS\n").count(), 4);
        assert!(!text.contains("\nh\n"));
        assert!(text.contains("q 0 G 0 J 0 j 1.41732 w\n"));
        assert!(text.contains("101.69 796.89 m\n45.00 796.89 l\n45.00 740.20 l\nS"));
    }

    #[test]
    fn fill_only_open_paths_do_not_inherit_registration_ink() {
        let mut d = Doc::default();
        let mut line = Shape::drawn(d.next_id(), Kind::Line, 50.0, 50.0, 20.0, 10.0);
        line.fill = Some([255, 0, 0]);
        line.line = None;
        d.shapes.push(line);
        let marks = RegMarks { enabled: true, ..RegMarks::default() };
        let pdf = sheet_pdf(&d, &marks, 210.0, 297.0, false);
        let text = String::from_utf8_lossy(&pdf);
        assert_eq!(text.matches(" m\n").count(), 4);
        assert_eq!(text.matches(" l\n").count(), 8);
    }

    #[test]
    fn export_uses_the_corner_zones_only_while_marks_are_on() {
        let mut d = doc_with_square();
        let mut marks = RegMarks { enabled: true, ..RegMarks::default() };
        d.shapes[0].x = 20.0;
        d.shapes[0].y = 20.0;
        assert!(check_artwork(&d, &marks, 210.0, 297.0, false).unwrap_err().contains("Rectangle"));
        d.shapes[0].x = 50.0;
        assert!(check_artwork(&d, &marks, 210.0, 297.0, false).is_ok());
        marks.length_mm = marks.thickness_mm;
        assert!(check_artwork(&d, &marks, 210.0, 297.0, false).is_err());
        marks.enabled = false;
        d.shapes[0].x = 0.0;
        assert!(check_artwork(&d, &marks, 210.0, 297.0, false).is_ok());
    }

    #[test]
    fn sheet_issue_ids_survive_multiple_intersections_and_clear_after_a_move() {
        let mut d = doc_with_square();
        let marks = RegMarks { enabled: true, ..Default::default() };
        d.shapes[0].x = 20.;
        d.shapes[0].y = 20.;
        let first = d.shapes[0].id;
        let second = d.next_id();
        let mut star = Shape::drawn(second, Kind::Star(5), 170., 20., 30., 40.);
        star.output = Output::Skip;
        d.add(star);

        let ids = |d: &Doc| {
            sheet_issues(d, &marks, (210., 297.), false).into_iter().map(|issue| match issue {
                SheetIssue::RegistrationZone { id, .. } => id,
                other => panic!("unexpected issue: {other:?}"),
            }).collect::<Vec<_>>()
        };
        assert_eq!(ids(&d), [first, second]);
        assert!(check_artwork(&d, &marks, 210., 297., false).is_err());
        d.shapes[0].y += 35.;
        assert_eq!(ids(&d), [second]);
        d.shapes[1].x -= 30.;
        d.shapes[1].y += 35.;
        assert!(ids(&d).is_empty());
        assert!(check_artwork(&d, &marks, 210., 297., false).is_ok());
    }

    fn picture_doc(image: craft::trace::Raster) -> Doc {
        let pic = crate::picture::PictureSpec::new("stickers.png".into(), image);
        let frame = pic.outline();
        let mut d = Doc::default();
        let id = d.next_id();
        d.shapes.push(Shape::new(id, Kind::Picture(pic), frame).unwrap());
        d
    }

    #[test]
    fn bleed_adds_edge_colour_to_pdf_without_affecting_the_blade_outline() {
        let raster = craft::trace::Raster::from_fn(40, 40, |x, y| {
            if !(8..32).contains(&x) || !(8..32).contains(&y) { [0; 4] }
            else if x < 20 { [220, 31, 18, 255] } else { [27, 76, 153, 255] }
        });
        let trace = crate::trace::TraceSpec::new("stickers.png".into(), &raster, crate::trace::TraceMode::Silhouettes);
        let mut d = picture_doc(raster);
        (d.shapes[0].x, d.shapes[0].y, d.shapes[0].w, d.shapes[0].h) = (50., 60., 20., 20.);
        d.shapes.push(Shape::new(2, Kind::Trace(trace), vec![vec![
            (54., 64.), (66., 64.), (66., 76.), (54., 76.), (54., 64.),
        ]]).unwrap());
        let contours = d.cut_contours();
        let pdf = |doc: &Doc| sheet_pdf(doc, &RegMarks::default(), 100., 100., false);
        let before = pdf(&d);
        let Kind::Picture(picture) = &mut d.shapes[0].kind else { panic!() };
        picture.bleed.mm = 1.5;
        let after = pdf(&d);
        assert_eq!(d.cut_contours(), contours);

        let folder = tempfile::tempdir().unwrap();
        let sample = |name: &str, bytes: &[u8]| {
            let path = folder.path().join(name);
            std::fs::write(&path, bytes).unwrap();
            let (raster, size) = {
                let mut pages = crate::picture::load_pdf(&path).unwrap();
                let page = pages.remove(0);
                (page.raster, page.size_mm)
            };
            let x = (53.25 / size.0 * f64::from(raster.width)) as usize;
            let y = (70.0 / size.1 * f64::from(raster.height)) as usize;
            raster.rgba.as_chunks::<4>().0[y * raster.width as usize + x]
        };
        assert_eq!(sample("without-bleed.pdf", &before), [255; 4]);
        let [r, g, b, _] = sample("with-bleed.pdf", &after);
        assert!(r > 200 && g < 50 && b < 40, "expected the red edge colour, got {r}/{g}/{b}");

        let Kind::Trace(trace) = &mut d.shapes[1].kind else { panic!() };
        trace.padding.mm = 1.;
        assert_ne!(d.cut_contours(), contours);
        assert_eq!(pdf(&d), after);
    }

    #[test]
    fn bleed_only_violations_are_reported_at_each_reserved_corner() {
        let marks = RegMarks { enabled: true, ..Default::default() };
        let size = (210., 297.);
        for (i, ((left, top), (right, bottom))) in marks.guides(size).unwrap().hatched().into_iter().skip(2).enumerate() {
            let mut doc = picture_doc(craft::trace::Raster::from_fn(48, 48, |_, _| [26, 102, 150, 255]));
            let shape = &mut doc.shapes[0];
            shape.x = if left < size.0 / 2.0 { right + 1.0 } else { left - 7.0 };
            shape.y = top.max(marks.inset_mm).midpoint(bottom.min(size.1 - marks.inset_mm)) - 3.0;
            (shape.w, shape.h) = (6.0, 6.0);
            check_artwork(&doc, &marks, size.0, size.1, false).unwrap();
            let Kind::Picture(pic) = &mut doc.shapes[0].kind else { panic!() };
            pic.bleed.mm = 2.0;
            assert!(matches!(sheet_issues(&doc, &marks, size, false).as_slice(),
                [SheetIssue::BleedRegistration { id: 1, .. }]), "corner {i}");
            assert!(check_artwork(&doc, &marks, size.0, size.1, false).unwrap_err().contains("Reduce Print bleed"));
        }
    }

    #[test]
    fn scale_check_draws_two_exactly_measurable_axes() {
        for (size, mm) in [((210., 297.), 100.), ((105., 148.), 50.)] {
            let bytes = scale_check(size).unwrap();
            let text = std::str::from_utf8(&bytes[15..]).unwrap();
            let lines = text.split("stream\n").nth(1).unwrap().lines().skip(1).take(2);
            for line in lines {
                let terms: Vec<f64> = line.split_whitespace().filter_map(|s| s.parse().ok()).collect();
                let length = (terms[2] - terms[0]).hypot(terms[3] - terms[1]);
                assert!((length - mm * PT_PER_MM).abs() < 0.00002);
            }
            assert!(text.contains(&format!("Each side measures {mm} mm.")));
        }
        assert!(scale_check((60., 100.)).is_err());
    }

    #[test]
    fn a4_sheet_with_blank_margins_can_print_at_full_size_with_marks() {
        let marks = RegMarks { enabled: true, length_mm: 14.5, inset_mm: 10., ..RegMarks::default() };
        for paper in [[0, 0, 0, 0], [255; 4]] {
            let image = craft::trace::Raster::from_fn(420, 594, |x, y| {
                if (64..356).contains(&x) && (75..519).contains(&y) { [30, 45, 60, 255] } else { paper }
            });
            let mut d = picture_doc(image);
            d.shapes[0].w = 210.;
            d.shapes[0].h = 297.;
            check_artwork(&d, &marks, 210., 297., false).unwrap();
            let images = images_of(&d).unwrap();
            assert_eq!((images[0].tl, images[0].tr, images[0].bl), ((0., 0.), (210., 0.), (0., 297.)));
            d.shapes[0].x -= 23.;
            assert!(check_artwork(&d, &marks, 210., 297., false).unwrap_err().contains("stickers.png"));
        }
    }

    #[test]
    fn a_partially_transparent_pixel_crossing_a_corner_still_blocks_printing() {
        let marks = RegMarks { enabled: true, ..RegMarks::default() };
        let image = craft::trace::Raster::from_fn(100, 100, |x, y| {
            if x == 35 && y == 35 { [0, 0, 0, 1] } else { [0; 4] }
        });
        let mut d = picture_doc(image);
        // The centre clears the corner, but a sliver of the pixel still enters it.
        d.shapes[0].x = 0.75;
        assert!(check_artwork(&d, &marks, 210., 297., false).is_err());
        d.shapes[0].x = 1.;
        assert!(check_artwork(&d, &marks, 210., 297., false).is_ok());
    }

    #[test]
    fn the_ink_check_uses_the_same_flips_and_rotation_as_the_printed_image() {
        let marks = RegMarks { enabled: true, ..RegMarks::default() };
        let image = craft::trace::Raster::from_fn(100, 100, |x, y| {
            if x < 5 && y < 5 { [0, 0, 0, 255] } else { [255; 4] }
        });
        let mut d = picture_doc(image);
        let fits = |doc: &Doc| check_artwork(doc, &marks, 210., 297., false).is_ok();
        assert!(!fits(&d));
        d.shapes[0].flip_x = true;
        assert!(!fits(&d));
        d.shapes[0].flip_y = true;
        assert!(fits(&d));
        d.shapes[0].rot = 90.;
        assert!(!fits(&d));
        d.shapes[0].rot = 45.;
        assert!(fits(&d));
    }

    #[test]
    fn fresh_artwork_prints_and_skip_controls_only_the_cutter() {
        let mut d = doc_with_square();
        let marks = RegMarks::default();
        let drawn = sheet_pdf(&d, &marks, 210.0, 297.0, false);
        assert!(String::from_utf8_lossy(&drawn).contains(" RG\n"));
        d.shapes[0].output = Output::Skip;
        let overlay = sheet_pdf(&d, &marks, 210.0, 297.0, true);
        assert_eq!(String::from_utf8_lossy(&overlay).matches("\nS\n").count(), 1);
        assert_eq!(drawn, sheet_pdf(&d, &marks, 210.0, 297.0, false));
        assert!(d.cut_contours().is_empty());
        d.shapes[0].line = None;
        assert_eq!(sheet_pdf(&d, &marks, 210.0, 297.0, false), sheet_pdf(&Doc::default(), &marks, 210.0, 297.0, false));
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
        sh.x = 40.0;
        sh.y = 40.0;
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
        assert!(text.contains("q 0 G 0 J 0 j"), "reset mark strokes to black");
        assert!(text.contains("f\n") || text.contains("f*\n"), "the square fills");
    }

    /// Sample with a picture + marks: /tmp/cameo-picture.pdf
    #[test]
    #[ignore]
    fn sample_picture() {
        let mut d = Doc::default();
        let a = d.next_id();
        // a 4×4 checker, placed at 40,40 at 100×70 mm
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
        sh.x = 40.0;
        sh.y = 40.0;
        sh.output = Output::Skip;
        d.shapes.push(sh);
        let m = RegMarks { enabled: true, ..RegMarks::default() };
        let path = std::env::temp_dir().join("cameo-picture.pdf");
        write_pdf(&d, &m, 210.0, 297.0, &path).unwrap();
        println!("wrote {}", path.display());
    }
}

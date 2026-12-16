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

/// Builds the PDF for one sheet: `w` × `h` mm, the shapes at their mat
/// positions (y flipped, PDF grows upward), reg marks on top when enabled.
pub fn sheet_pdf(doc: &Doc, marks: &RegMarks, w_mm: f64, h_mm: f64) -> Vec<u8> {
    let w = w_mm * PT_PER_MM;
    let h = h_mm * PT_PER_MM;
    let to_pt = |(x, y): (f64, f64)| (x * PT_PER_MM, h - y * PT_PER_MM); // flip y

    let mut content = String::new();
    // black strokes and fills for the marks
    content.push_str("0 G 0 g\n");
    if marks.enabled {
        for (square, arms) in regmarks::all_marks(marks, w_mm, h_mm) {
            // filled square
            let pts: Vec<(f64, f64)> = square.iter().map(|&p| to_pt(p)).collect();
            content.push_str(&fmt_path(&pts, true));
            content.push_str("f\n");
            // stroked crosshair arms
            content.push_str("1.5 w\n");
            for arm in &arms {
                let pts: Vec<(f64, f64)> = arm.iter().map(|&p| to_pt(p)).collect();
                content.push_str(&fmt_path(&pts, true));
                content.push_str("S\n");
            }
            content.push_str("1 w\n");
        }
    }
    // cut shapes (Output::Cut ones) as stroked paths
    for s in doc.shapes.iter() {
        if !matches!(s.output, crate::doc::Output::Cut) {
            continue;
        }
        for c in s.world() {
            let pts: Vec<(f64, f64)> = c.iter().map(|&p| to_pt(p)).collect();
            content.push_str(&fmt_path(&pts, c.len() > 2 && c.first() == c.last()));
            content.push_str("S\n");
        }
    }

    let content_bytes = content.into_bytes();
    let mut objects: Vec<Vec<u8>> = vec![];
    // 1: catalog, 2: pages, 3: page, 4: content stream
    objects.push(b"<< /Type /Catalog /Pages 2 0 R >>".to_vec());
    objects.push(b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec());
    objects.push(format!(
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {w:.2} {h:.2}] /Contents 4 0 R /Resources << >> >>",
        w = w,
        h = h
    ).into_bytes());
    objects.push(format!("<< /Length {} >>\nstream\n", content_bytes.len()).into_bytes());
    // stream data is appended to this object's body below (see write loop)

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
    let bytes = sheet_pdf(doc, marks, w_mm, h_mm);
    std::fs::write(path, bytes).map_err(|e| format!("writing {}: {e}", path.display()))
}

/// Opens the system print dialog with the sheet. `title` names the job.
/// macOS uses `lp` with the PDF piped in; without a printer the caller
/// falls back to [`write_pdf`].
pub fn print(doc: &Doc, marks: &RegMarks, w_mm: f64, h_mm: f64, title: &str) -> Result<(), String> {
    let bytes = sheet_pdf(doc, marks, w_mm, h_mm);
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doc::{Kind, Output, Shape};
    use crate::regmarks::RegMarks;

    fn doc_with_square() -> Doc {
        let mut d = Doc::default();
        let a = d.next_id();
        d.shapes.push(Shape::drawn(a, Kind::Rect, 10.0, 10.0, 20.0, 20.0));
        d.selected = vec![a];
        d
    }

    #[test]
    fn pdf_starts_with_header_and_ends_with_eof() {
        let d = doc_with_square();
        let pdf = sheet_pdf(&d, &RegMarks::default(), 210.0, 297.0);
        assert!(pdf.starts_with(b"%PDF-1.4"));
        assert!(pdf.ends_with(b"%%EOF\n"));
        assert!(pdf.windows(5).any(|w| w == b"xref\n"), "has xref");
        assert!(pdf.windows(8).any(|w| w == b"trailer\n"), "has trailer");
    }

    #[test]
    fn page_is_the_mat_size_in_points() {
        let d = doc_with_square();
        let pdf = sheet_pdf(&d, &RegMarks::default(), 210.0, 297.0);
        let text = String::from_utf8_lossy(&pdf);
        // 210mm = 595.28pt, 297mm = 841.89pt
        assert!(text.contains("/MediaBox [0 0 595.28 841.89]"), "MediaBox for A4");
    }

    #[test]
    fn marks_appear_at_the_four_inset_corners() {
        let d = Doc::default();
        let marks = RegMarks { enabled: true, ..RegMarks::default() };
        let pdf = sheet_pdf(&d, &marks, 210.0, 297.0);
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
        let pdf = sheet_pdf(&d, &RegMarks::default(), 210.0, 297.0);
        let text = String::from_utf8_lossy(&pdf);
        // the square at 10..30mm → 28.35..85.04pt; with marks off only shape strokes appear
        let with_skip = text.matches(" l\n").count();
        let marks = RegMarks { enabled: false, ..RegMarks::default() };
        let empty = sheet_pdf(&Doc::default(), &marks, 210.0, 297.0);
        assert_eq!(with_skip, String::from_utf8_lossy(&empty).matches(" l\n").count(), "Skip shape contributes nothing");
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
}

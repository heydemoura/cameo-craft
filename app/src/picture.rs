//! Pictures placed for printing: an image, or a PDF page drawn to pixels.
//! A picture is print-only: it is shown on the mat and printed with the
//! registration marks, and never reaches the blade.

use std::path::Path;
use std::sync::Arc;

use anyhow::{Result, anyhow};
use craft::pdf::interpret::InterpreterSettings;
use craft::pdf::raster::{self, Options, RenderCache};
use craft::trace::Raster;

use crate::doc::Contour;
use crate::trace::Picture;

/// Print resolution a PDF page is drawn at, dots per inch.
pub const PDF_DPI: f64 = 300.0;
/// The longest side a drawn page may have, px (memory bound).
const MAX_SIDE: f64 = 6000.0;
/// Pages read from one PDF at most.
pub const MAX_PAGES: usize = 20;
const MM_PER_INCH: f64 = 25.4;

/// What a picture shape shows.
#[derive(Clone, Debug, PartialEq)]
pub struct PictureSpec {
    pub name: String,
    pub picture: Picture,
    pub bleed: crate::bleed::Bleed,
}

/// A picture ready to place: its pixels and its size on paper, mm.
pub struct Placed {
    pub name: String,
    pub raster: Raster,
    pub size_mm: (f64, f64),
}

impl PictureSpec {
    pub fn new(name: String, raster: Raster) -> PictureSpec {
        PictureSpec { name, picture: Picture(Arc::new(raster)), bleed: Default::default() }
    }

    /// The picture's frame, in pixels, as the shape's outline.
    pub fn outline(&self) -> Vec<Contour> {
        let (w, h) = (self.picture.0.width as f64, self.picture.0.height as f64);
        vec![vec![(0.0, 0.0), (w, 0.0), (w, h), (0.0, h), (0.0, 0.0)]]
    }
}

/// Reads a PNG, JPEG, GIF, WebP… at 150 dpi (a picture with no size of its own).
pub fn load_image(path: &Path) -> Result<Placed> {
    let bytes = crate::sys::fs::read(path)?;
    let raster = Raster::decode_to_fit(&bytes).map_err(|e| anyhow!("{e}"))?;
    let k = MM_PER_INCH / 150.0;
    let size_mm = (raster.width as f64 * k, raster.height as f64 * k);
    Ok(Placed { name: file_name(path), raster, size_mm })
}

/// Draws each page of a PDF (up to [`MAX_PAGES`]) at its own paper size.
pub fn load_pdf(path: &Path) -> Result<Vec<Placed>> {
    let bytes = crate::sys::fs::read(path)?;
    let name = file_name(path);
    let pages = pdf_pages(bytes)?;
    let many = pages.len() > 1;
    Ok(pages
        .into_iter()
        .enumerate()
        .map(|(i, (raster, size_mm))| Placed { name: if many { format!("{name} · page {}", i + 1) } else { name.clone() }, raster, size_mm })
        .collect())
}

fn pdf_pages(bytes: Vec<u8>) -> Result<Vec<(Raster, (f64, f64))>> {
    let doc = craft::pdf::open(Arc::new(bytes), None).map_err(|e| anyhow!("{e}"))?;
    let cache = RenderCache::new();
    let settings = InterpreterSettings::default();
    let mut out = vec![];
    for page in doc.pages().iter().take(MAX_PAGES) {
        let (w_pt, h_pt) = page.render_dimensions();
        let (w_pt, h_pt) = (w_pt as f64, h_pt as f64);
        if !(w_pt > 0.0 && h_pt > 0.0) {
            continue;
        }
        let scale = (PDF_DPI / 72.0).min(MAX_SIDE / w_pt.max(h_pt));
        let options = Options { scale: [scale as f32; 2], background: [255, 255, 255, 255], ..Options::default() };
        let r = raster::render(page, &cache, &settings, &options).map_err(|e| anyhow!("{e}"))?;
        // opaque on white, so premultiplied bytes are the straight ones
        let raster = Raster::new(r.width, r.height, r.bytes().to_vec()).map_err(|e| anyhow!("{e}"))?;
        out.push((raster, (w_pt * MM_PER_INCH / 72.0, h_pt * MM_PER_INCH / 72.0)));
    }
    if out.is_empty() {
        return Err(anyhow!("the PDF has no pages"));
    }
    Ok(out)
}

/// Draws a one-page sheet `scale` pixels to the millimetre, as straight RGBA.
/// Give an opaque background for colours; without one only alpha is exact.
pub fn draw_sheet(pdf: Vec<u8>, scale: f64, size: [u32; 2], background: [u8; 4]) -> Result<Vec<u8>> {
    let doc = craft::pdf::open(Arc::new(pdf), None).map_err(|e| anyhow!("{e}"))?;
    let page = doc.pages().first().ok_or_else(|| anyhow!("the sheet is empty"))?;
    let options = Options { scale: [(scale * MM_PER_INCH / 72.0) as f32; 2], size: Some(size), background, ..Options::default() };
    let r = raster::render(page, &RenderCache::new(), &InterpreterSettings::default(), &options).map_err(|e| anyhow!("{e}"))?;
    Ok(r.bytes().to_vec())
}

fn file_name(path: &Path) -> String {
    path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A one-page PDF, `w`×`h` pt, with a red square at the top-left.
    fn tiny_pdf(w: u32, h: u32) -> Vec<u8> {
        let content = format!("1 0 0 rg 0 {} 20 20 re f", h - 20);
        let objs = [
            "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
            format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {w} {h}] /Contents 4 0 R >>"),
            format!("<< /Length {} >>\nstream\n{content}\nendstream", content.len()),
        ];
        let mut out = b"%PDF-1.4\n".to_vec();
        let mut offsets = vec![];
        for (i, o) in objs.iter().enumerate() {
            offsets.push(out.len());
            out.extend(format!("{} 0 obj\n{o}\nendobj\n", i + 1).bytes());
        }
        let xref = out.len();
        out.extend(format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1).bytes());
        for off in offsets {
            out.extend(format!("{off:010} 00000 n \n").bytes());
        }
        out.extend(format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", objs.len() + 1).bytes());
        out
    }

    #[test]
    fn a_pdf_page_is_drawn_at_its_paper_size() {
        let pages = pdf_pages(tiny_pdf(144, 72)).unwrap();
        assert_eq!(pages.len(), 1);
        let (r, (w, h)) = &pages[0];
        assert!((w - 50.8).abs() < 0.01 && (h - 25.4).abs() < 0.01, "2 × 1 in");
        assert_eq!((r.width, r.height), (600, 300), "300 dpi");
        assert_eq!(r.pixel(10, 10), [255, 0, 0, 255], "the square, top-left");
        assert_eq!(r.pixel(500, 200), [255, 255, 255, 255], "paper");
    }

    #[test]
    fn a_picture_never_reaches_the_blade() {
        use crate::doc::{Doc, Kind, Output, Shape};
        let spec = PictureSpec::new("p".into(), Raster::from_fn(4, 2, |_, _| [0, 0, 0, 255]));
        let mut d = Doc::default();
        let id = d.next_id();
        let mut s = Shape::new(id, Kind::Picture(spec.clone()), spec.outline()).unwrap();
        s.output = Output::Cut;
        d.shapes.push(s);
        assert!(d.cut_contours().is_empty());
    }

    #[test]
    fn printed_marks_are_four_open_elbows_over_the_artwork() {
        use crate::doc::{Doc, Kind, Shape};
        use crate::regmarks::RegMarks;
        let marks = RegMarks { enabled: true, inset_mm: 16.0, length_mm: 20.0, thickness_mm: 1.0 };
        // A picture deliberately under the first mark exposes any white overpainting.
        let spec = PictureSpec::new("red".into(), Raster::from_fn(1, 1, |_, _| [255, 0, 0, 255]));
        let outline = spec.outline();
        let mut d = Doc::default();
        let mut pic = Shape::new(d.next_id(), Kind::Picture(spec), outline).unwrap();
        (pic.x, pic.y, pic.w, pic.h) = (0.0, 0.0, 45.0, 45.0);
        d.shapes.push(pic);
        let pages = pdf_pages(crate::print_sheet::sheet_pdf(&d, &marks, 100.0, 120.0, false)).unwrap();
        let r = &pages[0].0;
        let px = |mm: f64| (mm * PDF_DPI / MM_PER_INCH) as u32;
        let sample = |x, y| r.pixel(px(x), px(y));
        for (x, dx) in [(16.0, 1.0), (84.0, -1.0)] {
            for (y, dy) in [(16.0, 1.0), (104.0, -1.0)] {
                let paper = if dx > 0.0 && dy > 0.0 { [255, 0, 0, 255] } else { [255; 4] };
                assert_eq!(sample(x + dx * 19.0, y), [0, 0, 0, 255]);
                assert_eq!(sample(x, y + dy * 19.0), [0, 0, 0, 255]);
                assert_eq!(sample(x + dx * 3.0, y + dy * 3.0), paper);
                assert_eq!(sample(x + dx * 22.0, y), paper);
                assert_eq!(sample(x, y - dy * 2.0), paper);
            }
        }
        assert_eq!(sample(50.0, 16.0), [255; 4], "border stays on screen");
        assert_eq!(sample(50.0, 8.0), [255; 4], "hatching stays on screen");
    }

    /// Prints one picture on a 100 mm sheet and draws the sheet back:
    /// the colour at mat point `at` (mm).
    fn printed(shape_edit: impl Fn(&mut crate::doc::Shape), raster: Raster, at: &[(f64, f64)]) -> Vec<[u8; 4]> {
        use crate::doc::{Doc, Kind, Shape};
        let spec = PictureSpec::new("p".into(), raster);
        let mut d = Doc::default();
        let id = d.next_id();
        let mut s = Shape::new(id, Kind::Picture(spec.clone()), spec.outline()).unwrap();
        (s.x, s.y, s.w, s.h) = (20.0, 20.0, 40.0, 20.0);
        shape_edit(&mut s);
        d.shapes.push(s);
        let pdf = crate::print_sheet::sheet_pdf(&d, &crate::regmarks::RegMarks::default(), 100.0, 100.0, false);
        let pages = pdf_pages(pdf).unwrap();
        let (r, (w, _)) = &pages[0];
        let k = r.width as f64 / w;
        at.iter().map(|(x, y)| r.pixel((x * k) as u32, (y * k) as u32)).collect()
    }

    /// Left half red, right half blue.
    fn halves() -> Raster {
        Raster::from_fn(2, 1, |x, _| if x == 0 { [255, 0, 0, 255] } else { [0, 0, 255, 255] })
    }

    fn reddish(c: [u8; 4]) -> bool {
        c[0] > 200 && c[2] < 60
    }

    fn bluish(c: [u8; 4]) -> bool {
        c[2] > 200 && c[0] < 60
    }

    #[test]
    fn a_printed_picture_sits_where_the_mat_shows_it() {
        // upright: red left, blue right, paper outside
        let c = printed(|_| {}, halves(), &[(25.0, 30.0), (55.0, 30.0), (80.0, 80.0)]);
        assert!(reddish(c[0]) && bluish(c[1]), "{c:?}");
        assert_eq!(c[2], [255, 255, 255, 255]);
        // a quarter turn clockwise about its centre (40, 30): red goes to the top
        let c = printed(|s| s.rot = 90.0, halves(), &[(40.0, 15.0), (40.0, 45.0)]);
        assert!(reddish(c[0]) && bluish(c[1]), "turned: {c:?}");
        // mirrored left to right, then turned: red goes to the bottom
        let c = printed(
            |s| {
                s.rot = 90.0;
                s.flip_x = true;
            },
            halves(),
            &[(40.0, 15.0), (40.0, 45.0)],
        );
        assert!(bluish(c[0]) && reddish(c[1]), "mirrored and turned: {c:?}");
    }

    #[test]
    fn a_transparent_part_of_a_picture_prints_as_paper() {
        let r = Raster::from_fn(2, 1, |x, _| if x == 0 { [255, 0, 0, 0] } else { [0, 0, 255, 255] });
        let c = printed(|_| {}, r, &[(25.0, 30.0), (55.0, 30.0)]);
        assert_eq!(c[0], [255, 255, 255, 255], "see-through prints nothing");
        assert!(bluish(c[1]), "{c:?}");
    }

}

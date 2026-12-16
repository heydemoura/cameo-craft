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
}

/// A picture ready to place: its pixels and its size on paper, mm.
pub struct Placed {
    pub name: String,
    pub raster: Raster,
    pub size_mm: (f64, f64),
}

impl PictureSpec {
    pub fn new(name: String, raster: Raster) -> PictureSpec {
        PictureSpec { name, picture: Picture(Arc::new(raster)) }
    }

    /// The picture's frame, in pixels, as the shape's outline.
    pub fn outline(&self) -> Vec<Contour> {
        let (w, h) = (self.picture.0.width as f64, self.picture.0.height as f64);
        vec![vec![(0.0, 0.0), (w, 0.0), (w, h), (0.0, h), (0.0, 0.0)]]
    }
}

/// Reads a PNG, JPEG, GIF, WebP… at 150 dpi (a picture with no size of its own).
pub fn load_image(path: &Path) -> Result<Placed> {
    let bytes = std::fs::read(path)?;
    let raster = Raster::decode_to_fit(&bytes).map_err(|e| anyhow!("{e}"))?;
    let k = MM_PER_INCH / 150.0;
    let size_mm = (raster.width as f64 * k, raster.height as f64 * k);
    Ok(Placed { name: file_name(path), raster, size_mm })
}

/// Draws each page of a PDF (up to [`MAX_PAGES`]) at its own paper size.
pub fn load_pdf(path: &Path) -> Result<Vec<Placed>> {
    let bytes = std::fs::read(path)?;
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
    fn print_marks_keep_their_crosshair_and_do_not_erase_artwork() {
        use crate::doc::Doc;
        use crate::print_sheet::{SheetImage, sheet_pdf_with};
        use crate::regmarks::RegMarks;
        let marks = RegMarks {
            enabled: true,
            ..RegMarks::default()
        };
        // Intentionally overlap the first mark, so clipping against white paper can't hide a failure.
        let red = SheetImage {
            rgb: vec![255, 0, 0],
            width: 1,
            height: 1,
            tl: (0.0, 0.0),
            tr: (25.0, 0.0),
            bl: (0.0, 25.0),
            has_alpha: false,
            alpha: vec![],
        };
        let mut d = Doc::default();
        let pic_id = d.next_id();
        let outline = vec![vec![(0.0, 0.0), (25.0, 0.0), (25.0, 25.0), (0.0, 25.0), (0.0, 0.0)]];
        let mut sh = crate::doc::Shape::new(pic_id, crate::doc::Kind::Picture(crate::picture::PictureSpec::new("red".into(), craft::trace::Raster::new(1, 1, vec![255, 0, 0, 255]).unwrap())), outline).unwrap();
        sh.output = crate::doc::Output::Skip;
        d.shapes.push(sh);
        let bytes = sheet_pdf_with(&d, &marks, 60.0, 60.0, &[red], false);
        if std::env::var_os("DUMP_PDF").is_some() {
            std::fs::write("/tmp/sil-prep/mark-test.pdf", &bytes).unwrap();
        }
        let pages = pdf_pages(bytes).unwrap();
        let r = &pages[0].0;
        let px = |mm: f64| (mm * PDF_DPI / MM_PER_INCH) as u32;
        let sample = |x, y| r.pixel(px(x), px(y));
        for (x, y) in marks.centres(60.0, 60.0) {
            assert_eq!(sample(x - 2.0, y - 2.0), [0, 0, 0, 255], "black square");
            assert_eq!(sample(x, y - 2.0), [255; 4], "vertical cross");
            assert_eq!(sample(x - 2.0, y), [255; 4], "horizontal cross");
        }
        for point in [(3.0f64, 10.0), (17.0, 10.0), (10.0, 3.0), (10.0, 17.0)] {
            let pxv = sample(point.0, point.1);
            if pxv != [255, 0, 0, 255] {
                eprintln!("artwork sample at {point:?} = {pxv:?}");
                for y in [6.0f64, 8.0, 10.0, 12.0, 14.0, 16.0, 18.0, 20.0, 22.0] {
                    let row: Vec<String> = (0..26).step_by(2).map(|x| {
                        let q = sample(x as f64, y);
                        if q == [255, 0, 0, 255] { "R".into() }
                        else if q == [255; 4] { "W".into() }
                        else if q == [0, 0, 0, 255] { "B".into() }
                        else { format!("{:02x}", q[0]) }
                    }).collect();
                    eprintln!("y={y}: {}", row.join(""));
                }
            }
            assert_eq!(pxv, [255, 0, 0, 255], "artwork immediately outside square");
        }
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

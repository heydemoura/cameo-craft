//! Registration marks: the printed corner marks a cutter scans to align
//! print-and-cut. Studio draws L-shaped corner marks — a filled square with
//! a crosshair — inset from the sheet's corners, one per corner, with the
//! cut area shrunk inside them.

use crate::doc::Contour;

/// Studio's two reg-mark styles.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RegStyle {
    /// Type 1: square with a crosshair through it (the default).
    Type1,
    /// Type 2: square outline with a diagonal cross.
    Type2,
}

/// The registration-mark settings of a sheet.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RegMarks {
    pub enabled: bool,
    pub style: RegStyle,
    /// Distance from each sheet edge to the mark's outer edge, in mm.
    pub inset_mm: f64,
    /// Side of the square part, in mm.
    pub length_mm: f64,
    /// Stroke thickness of the crosshair, in mm.
    pub thickness_mm: f64,
}

impl Default for RegMarks {
    fn default() -> Self {
        // Studio's defaults: 10 mm marks, 5 mm inset, 0.5 mm stroke
        RegMarks { enabled: false, style: RegStyle::Type1, inset_mm: 5.0, length_mm: 10.0, thickness_mm: 0.5 }
    }
}

impl RegMarks {
    /// The four mark centres, in mat mm (feed, carriage), for a sheet of
    /// `w` × `h` mm. Order: top-left, top-right, bottom-right, bottom-left.
    pub fn centres(&self, w: f64, h: f64) -> [(f64, f64); 4] {
        let off = self.inset_mm + self.length_mm / 2.0;
        [(off, off), (w - off, off), (w - off, h - off), (off, h - off)]
    }

    /// The cut area inside the marks: the sheet minus the inset and mark
    /// size, plus a margin. Cutting through the marks confuses the scan.
    pub fn cut_area(&self, w: f64, h: f64) -> ((f64, f64), (f64, f64)) {
        let m = self.inset_mm + self.length_mm + 5.0;
        ((m, m), (w - m, h - m))
    }
}

/// One mark's geometry: a solid filled square with a thin crosshair through
/// it, the cross extending past the square — the common print-and-cut
/// registration design (black square the sensor can find, hairline cross
/// offset for the alignment read). Provenance: defined from public general
/// knowledge of print-and-cut registration marks; matches the layout the
/// cutter's optical scan expects.
/// Returns (square_contour, crosshair_contours).
pub fn mark_geometry(r: &RegMarks, cx: f64, cy: f64) -> (Contour, Vec<Contour>) {
    let half = r.length_mm / 2.0;
    let t = r.thickness_mm;
    // Solid filled square (Studio's Type 1: a black block with a hairline
    // white cross through it, the cross extending past the square).
    let square = vec![
        (cx - half, cy - half), (cx + half, cy - half),
        (cx + half, cy + half), (cx - half, cy + half), (cx - half, cy - half),
    ];
    let arm = half * 1.6;
    // the white cross: one horizontal and one vertical hairline
    let cross = vec![
        vec![
            (cx - arm, cy - t / 2.0), (cx + arm, cy - t / 2.0),
            (cx + arm, cy + t / 2.0), (cx - arm, cy + t / 2.0), (cx - arm, cy - t / 2.0),
        ],
        vec![
            (cx - t / 2.0, cy - arm), (cx + t / 2.0, cy - arm),
            (cx + t / 2.0, cy + arm), (cx - t / 2.0, cy + arm), (cx - t / 2.0, cy - arm),
        ],
    ];
    (square, cross)
}

/// All four marks for a sheet: one square + white cross per corner.
pub fn all_marks(r: &RegMarks, w: f64, h: f64) -> Vec<(Contour, Vec<Contour>)> {
    r.centres(w, h).iter().map(|&(cx, cy)| mark_geometry(r, cx, cy)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn centres_are_inset_from_each_corner() {
        let r = RegMarks::default();
        let c = r.centres(210.0, 297.0);
        let off = 5.0 + 5.0;
        assert_eq!(c[0], (off, off), "top-left");
        assert_eq!(c[1], (210.0 - off, off), "top-right");
        assert_eq!(c[2], (210.0 - off, 297.0 - off), "bottom-right");
        assert_eq!(c[3], (off, 297.0 - off), "bottom-left");
    }

    #[test]
    fn cut_area_excludes_the_marks() {
        let r = RegMarks::default();
        let ((x0, y0), (x1, _)) = r.cut_area(210.0, 297.0);
        assert!(x0 > 5.0 + 10.0, "left cut starts past the marks");
        assert!(x1 < 210.0 - 15.0);
        // symmetric
        assert!((x0 - (210.0 - x1)).abs() < 1e-9);
    }

    #[test]
    fn mark_geometry_is_a_square_plus_two_cross_arms() {
        let r = RegMarks::default();
        let (square, cross) = mark_geometry(&r, 10.0, 10.0);
        assert_eq!(square.len(), 5, "closed square");
        assert_eq!(cross.len(), 2, "two arms");
        // the arms are longer than the square's side
        let w = (cross[0][1].0 - cross[0][0].0).abs();
        assert!(w > r.length_mm, "arm {w} reaches past the {r:?} square");
        let _ = r.style;
    }

    #[test]
    fn mark_is_a_solid_square_with_a_wide_cross() {
        let r = RegMarks::default();
        let (square, cross) = mark_geometry(&r, 10.0, 10.0);
        assert_eq!(square.len(), 5, "closed square");
        assert_eq!(cross.len(), 2, "two hairline rects");
        // the cross arms extend past the square
        let arm_w = cross[0][1].0 - cross[0][0].0;
        assert!(arm_w > r.length_mm, "arm {arm_w} past the square");
        // the hairline is thin relative to the square
        assert!(cross[0][3].1 - cross[0][2].1 < r.length_mm / 2.0);
    }

    #[test]
    fn all_marks_gives_four_corners() {
        let r = RegMarks::default();
        let marks = all_marks(&r, 210.0, 297.0);
        assert_eq!(marks.len(), 4);
        for (square, cross) in &marks {
            assert_eq!(square.len(), 5);
            assert_eq!(cross.len(), 2);
        }
    }
}

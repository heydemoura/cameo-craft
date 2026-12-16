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

    /// Whether the settings produce readable marks: thickness must be
    /// smaller than the square, and the marks with their inset must fit
    /// inside the sheet.
    pub fn validate(&self, w: f64, h: f64) -> Result<(), String> {
        if self.length_mm <= 0.0 {
            return Err("Mark size must be positive.".into());
        }
        if self.thickness_mm <= 0.0 {
            return Err("Mark thickness must be positive.".into());
        }
        if self.thickness_mm >= self.length_mm {
            return Err(format!(
                "Mark thickness ({:.2} mm) must be smaller than the mark size ({:.2} mm), or the marks erase themselves.",
                self.thickness_mm, self.length_mm
            ));
        }
        if self.inset_mm * 2.0 + self.length_mm >= w.min(h) {
            return Err("The marks don't fit inside the sheet at this inset and size.".into());
        }
        Ok(())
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
    // Solid filled square with the hairline white crosshair INSIDE it only —
    // four inner rects from the centre to each edge (Studio's mark: a black
    // block the sensor can find, with a white cross for the alignment read).
    let square = vec![
        (cx - half, cy - half), (cx + half, cy - half),
        (cx + half, cy + half), (cx - half, cy + half), (cx - half, cy - half),
    ];
    let cross = vec![
        // right arm: centre → right edge
        vec![(cx, cy - t / 2.0), (cx + half, cy - t / 2.0), (cx + half, cy + t / 2.0), (cx, cy + t / 2.0), (cx, cy - t / 2.0)],
        // left arm
        vec![(cx - half, cy - t / 2.0), (cx, cy - t / 2.0), (cx, cy + t / 2.0), (cx - half, cy + t / 2.0), (cx - half, cy - t / 2.0)],
        // top arm (toward the mat's top edge)
        vec![(cx - t / 2.0, cy - half), (cx + t / 2.0, cy - half), (cx + t / 2.0, cy), (cx - t / 2.0, cy), (cx - t / 2.0, cy - half)],
        // bottom arm
        vec![(cx - t / 2.0, cy), (cx + t / 2.0, cy), (cx + t / 2.0, cy + half), (cx - t / 2.0, cy + half), (cx - t / 2.0, cy)],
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
    fn mark_geometry_is_a_square_plus_four_inner_arms() {
        let r = RegMarks::default();
        let (square, cross) = mark_geometry(&r, 10.0, 10.0);
        assert_eq!(square.len(), 5, "closed square");
        assert_eq!(cross.len(), 4, "four inner arms");
        // every arm stays inside the square
        for arm in &cross {
            for (x, y) in arm {
                assert!((x - 10.0).abs() <= 5.0 + 1e-9 && (y - 10.0).abs() <= 5.0 + 1e-9);
            }
        }
    }

    #[test]
    fn validate_enforces_thickness_below_length() {
        let r = RegMarks { thickness_mm: 3.0, length_mm: 3.0, ..RegMarks::default() };
        assert!(r.validate(210.0, 297.0).is_err(), "equal thickness erases the marks");
        let r = RegMarks { thickness_mm: 0.5, length_mm: 0.1, ..RegMarks::default() };
        assert!(r.validate(210.0, 297.0).is_err());
        let r = RegMarks::default();
        assert!(r.validate(210.0, 297.0).is_ok());
        let r = RegMarks { inset_mm: 100.0, ..RegMarks::default() };
        assert!(r.validate(210.0, 297.0).is_err(), "marks don't fit");
    }

    #[test]
    fn mark_is_a_solid_square_with_inner_cross() {
        let r = RegMarks::default();
        let (square, cross) = mark_geometry(&r, 10.0, 10.0);
        assert_eq!(square.len(), 5, "closed square");
        assert_eq!(cross.len(), 4, "four inner white rects");
        // the cross is thin relative to the square
        assert!(cross[0][3].1 - cross[0][2].1 < r.length_mm / 2.0);
    }

    #[test]
    fn all_marks_gives_four_corners() {
        let r = RegMarks::default();
        let marks = all_marks(&r, 210.0, 297.0);
        assert_eq!(marks.len(), 4);
        for (square, cross) in &marks {
            assert_eq!(square.len(), 5);
            assert_eq!(cross.len(), 4, "four inner arms");
        }
    }
}

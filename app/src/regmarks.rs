//! Page geometry shared by the print sheet, preview and optical registration.
//! Only the four inward-facing corners print. The border and hatch are guides.

use crate::doc::Pt;
use cameo5a::job::{Mat, Registration};

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct RegMarks {
    pub enabled: bool,
    /// Sheet edge to the centre line of either arm.
    pub inset_mm: f64,
    pub length_mm: f64,
    pub thickness_mm: f64,
}

impl Default for RegMarks {
    fn default() -> Self {
        // The reference shows 0.787 in, 0.020 in and 0.625 in, respectively.
        Self { enabled: false, length_mm: 20.0, thickness_mm: 0.5, inset_mm: 15.875 }
    }
}

impl RegMarks {
    pub fn validate(self, w: f64, h: f64) -> Result<(), String> {
        if !w.is_finite() || !h.is_finite() || w <= 0.0 || h <= 0.0 {
            return Err("Choose a valid paper size in Page Setup.".into());
        }
        if !self.length_mm.is_finite() || self.length_mm <= 0.0 {
            return Err("Mark length must be positive.".into());
        }
        if !self.thickness_mm.is_finite() || self.thickness_mm <= 0.0 {
            return Err("Mark thickness must be positive.".into());
        }
        if self.thickness_mm >= self.length_mm {
            return Err(format!(
                "Thickness ({:.3} mm) must be smaller than length ({:.3} mm).",
                self.thickness_mm, self.length_mm
            ));
        }
        if !self.inset_mm.is_finite() || self.inset_mm < self.thickness_mm / 2.0 {
            return Err("Increase the inset to keep the full stroke on the sheet.".into());
        }
        if 2.0 * (self.inset_mm + self.length_mm) >= w.min(h) {
            return Err("Reduce the length or inset so opposite marks stay apart.".into());
        }
        Ok(())
    }

    pub fn guides(self, sheet: Pt) -> Option<Guides> {
        self.enabled.then_some(Guides { sheet, marks: self })
    }

    /// Use the printed elbows, in page millimetres. An invalid mark layout
    /// must never silently turn a print-and-cut job into a plain cut.
    pub fn registration(self, sheet: Pt, mat: Mat) -> Result<Option<Registration>, String> {
        let Some(guides) = self.guides(sheet) else { return Ok(None) };
        self.validate(sheet.0, sheet.1)?;
        let (tl, br) = guides.border();
        let (w, h) = mat.area_mm();
        let half = self.thickness_mm / 2.;
        if br.0 + half > w || br.1 + half > h {
            return Err("Registration marks extend beyond the mat. Check paper size and orientation.".into());
        }
        Registration::new(mat, tl, br, self.length_mm, self.thickness_mm)
            .map(Some).map_err(|e| e.to_string())
    }
}

/// One layout for the canvas, printed strokes, artwork placement and validation.
#[derive(Clone, Copy)]
pub struct Guides {
    sheet: Pt,
    marks: RegMarks,
}

impl Guides {
    pub fn thickness(self) -> f64 {
        self.marks.thickness_mm
    }

    pub fn border(self) -> (Pt, Pt) {
        let i = self.marks.inset_mm;
        ((i, i), (self.sheet.0 - i, self.sheet.1 - i))
    }

    /// Each open stroke runs from the horizontal tip through the elbow to the vertical tip.
    pub fn corners(self) -> [[Pt; 3]; 4] {
        let ((x, y), (r, b)) = self.border();
        let l = self.marks.length_mm;
        [
            [(x + l, y), (x, y), (x, y + l)],
            [(r - l, y), (r, y), (r, y + l)],
            [(r - l, b), (r, b), (r, b - l)],
            [(x + l, b), (x, b), (x, b - l)],
        ]
    }

    fn corner_zones(self) -> [(Pt, Pt); 4] {
        let (w, h) = self.sheet;
        let d = self.marks.inset_mm + self.marks.length_mm;
        [
            ((0.0, 0.0), (d, d)),
            ((w - d, 0.0), (w, d)),
            ((0.0, h - d), (d, h)),
            ((w - d, h - d), (w, h)),
        ]
    }

    /// Join the corners with top and bottom strips. No overlaps, so each
    /// translucent hatch line is painted only once.
    pub fn hatched(self) -> [(Pt, Pt); 6] {
        let [tl, tr, bl, br] = self.corner_zones();
        let (_, (left, _)) = tl;
        let ((right, _), _) = tr;
        let ((_, top), (_, bottom)) = self.border();
        [((left, 0.0), (right, top)), ((left, bottom), (right, self.sheet.1)), tl, tr, bl, br]
    }

    /// Of the two rectangular strips through the clear area, use the one
    /// that fits the artwork with the least reduction.
    pub fn placement_area(self, size: Pt) -> (Pt, Pt) {
        let ((x, y), (r, b)) = self.border();
        let l = self.marks.length_mm;
        if size.0 * (b - y - 2.0 * l) > size.1 * (r - x - 2.0 * l) {
            ((x, y + l), (r, b - l))
        } else {
            ((x + l, y), (r - l, b))
        }
    }

    /// Check actual segments. A diagonal can enter a hatched corner even
    /// when both endpoints are clear, or miss it despite overlapping bounds.
    pub fn allows(self, path: &[Pt]) -> bool {
        let ((x, y), (r, b)) = self.border();
        if path.iter().any(|&(u, v)| u < x - EPS || u > r + EPS || v < y - EPS || v > b + EPS) {
            return false;
        }
        self.corner_zones().iter().all(|&((left, top), (right, bottom))| {
            if let &[(u, v)] = path {
                return u <= left + EPS || u >= right - EPS || v <= top + EPS || v >= bottom - EPS;
            }
            path.windows(2).all(|p| {
                let ((ax, ay), (bx, by)) = (p[0], p[1]);
                // Intersect the parameter intervals where x and y each lie inside the zone.
                let mut lo = 0.0_f64;
                let mut hi = 1.0_f64;
                for (a, b, min, max) in [(ax, bx, left, right), (ay, by, top, bottom)] {
                    if (b - a).abs() < EPS {
                        if a <= min + EPS || a >= max - EPS {
                            return true;
                        }
                    } else {
                        let t0 = (min + EPS - a) / (b - a);
                        let t1 = (max - EPS - a) / (b - a);
                        lo = lo.max(t0.min(t1));
                        hi = hi.min(t0.max(t1));
                    }
                }
                lo >= hi
            })
        })
    }
}

const EPS: f64 = 1e-8;

#[cfg(test)]
mod tests {
    use super::*;

    fn enabled() -> RegMarks {
        RegMarks { enabled: true, ..Default::default() }
    }

    #[test]
    fn scanner_uses_the_same_elbows_as_the_printed_sheet() {
        let m = RegMarks { length_mm: 14.5, thickness_mm: 0.6, ..enabled() };
        for sheet in [(210.0, 297.0), (297.0, 210.0), (304.8, 304.8)] {
            let [tl, _, br, _] = m.guides(sheet).unwrap().corners();
            let scan = m.registration(sheet, Mat::M12x12).unwrap().unwrap();
            assert_eq!(scan, Registration::new(Mat::M12x12, tl[1], br[1], 14.5, 0.6).unwrap());
        }
        assert!(m.registration((297., 420.), Mat::M12x12).is_err());
        assert!(m.registration((297., 420.), Mat::M12x24).unwrap().is_some());
    }

    #[test]
    fn disabled_marks_can_be_ignored_but_invalid_enabled_marks_cannot() {
        let mut m = RegMarks { thickness_mm: 3., length_mm: 3., ..enabled() };
        assert!(m.registration((210., 297.), Mat::M12x12).is_err());
        m.enabled = false;
        assert!(m.registration((210., 297.), Mat::M12x12).unwrap().is_none());
        assert!(enabled().registration((f64::NAN, 297.), Mat::M12x12).is_err());
    }

    #[test]
    fn displayed_inches_match_the_reference() {
        let m = enabled();
        for (mm, shown) in [(m.length_mm, "0.787"), (m.thickness_mm, "0.020"), (m.inset_mm, "0.625")] {
            assert_eq!(format!("{:.3}", mm / 25.4), shown);
        }
    }

    #[test]
    fn elbows_follow_the_inset_and_face_inward_on_a_tall_sheet() {
        let m = RegMarks { inset_mm: 12.0, length_mm: 16.0, ..enabled() };
        let g = m.guides((210.0, 420.0)).unwrap();
        assert_eq!(g.corners(), [
            [(28.0, 12.0), (12.0, 12.0), (12.0, 28.0)],
            [(182.0, 12.0), (198.0, 12.0), (198.0, 28.0)],
            [(182.0, 408.0), (198.0, 408.0), (198.0, 392.0)],
            [(28.0, 408.0), (12.0, 408.0), (12.0, 392.0)],
        ]);
        assert_eq!(g.hatched()[0], ((28.0, 0.0), (182.0, 12.0)));
        assert_eq!(g.hatched()[1], ((28.0, 408.0), (182.0, 420.0)));
        assert_eq!(g.hatched()[5], ((182.0, 392.0), (210.0, 420.0)));
    }

    #[test]
    fn only_the_corners_extend_in_from_the_border() {
        let g = enabled().guides((100.0, 100.0)).unwrap();
        assert!(g.allows(&[(40.0, 16.0), (60.0, 16.0)]));
        assert!(g.allows(&[(16.0, 40.0), (16.0, 60.0)]));
        assert!(!g.allows(&[(10.0, 40.0), (11.0, 60.0)]));
        // Endpoints are both clear. Only the first diagonal cuts through a corner.
        assert!(!g.allows(&[(20.0, 40.0), (40.0, 20.0)]));
        assert!(g.allows(&[(20.0, 60.0), (60.0, 20.0)]));
    }

    #[test]
    fn neither_arm_can_be_covered_by_artwork() {
        let g = enabled().guides((210.0, 297.0)).unwrap();
        for corner in g.corners() {
            assert!(!g.allows(&corner[..2]));
            assert!(!g.allows(&corner[1..]));
            assert!(!g.allows(&[corner[1]]));
        }
    }

    #[test]
    fn imported_pictures_fit_between_the_hatched_corners() {
        let g = enabled().guides((210.0, 297.0)).unwrap();
        for size in [(10.0, 100.0), (100.0, 10.0), (100.0, 100.0)] {
            let ((l, t), (r, b)) = g.placement_area(size);
            assert!(g.allows(&[(l, t), (r, t), (r, b), (l, b), (l, t)]));
        }
    }

    #[test]
    fn reject_invalid_strokes_and_colliding_arms() {
        let mut m = enabled();
        assert!(m.validate(210.0, 297.0).is_ok());
        assert!(m.validate(70.0, 297.0).is_err());
        m.length_mm = 3.0;
        m.thickness_mm = 3.0;
        assert!(m.validate(210.0, 297.0).is_err());
        m.thickness_mm = f64::NAN;
        assert!(m.validate(210.0, 297.0).is_err());
        assert!(RegMarks::default().guides((210.0, 297.0)).is_none());
    }
}

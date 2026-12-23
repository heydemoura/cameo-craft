//! Optical alignment for an ordinary photo of a cutting mat.
//! The reference stays separate from artwork and machine geometry.

use serde::{Deserialize, Serialize};

use crate::doc::Pt;
use crate::trace::Picture;

pub(crate) const FIT_TOLERANCE_MM: f64 = 0.75;
pub(crate) const OUTPUT_LOCK: &str = "Cutting is disabled for mat photo projects pending physical verification.";
pub(crate) const POINT_NAMES: [&str; 5] = ["Top left", "Top right", "Bottom right", "Bottom left", "Centre"];

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Target {
    pub origin: Pt,
    pub span: Pt,
}

impl Default for Target {
    fn default() -> Self {
        Self { origin: (15.0, 15.0), span: (180.0, 180.0) }
    }
}

impl Target {
    pub(crate) fn valid(self) -> bool {
        [self.origin.0, self.origin.1].iter().all(|v| (0.0..=1000.0).contains(v))
            && [self.span.0, self.span.1].iter().all(|v| (20.0..=610.0).contains(v))
    }

    pub(crate) fn points(self) -> [Pt; 5] {
        let (x, y) = self.origin;
        let (w, h) = self.span;
        [(x, y), (x + w, y), (x + w, y + h), (x, y + h), (x + w / 2.0, y + h / 2.0)]
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Calibration {
    pub target: Target,
    pub points: [Pt; 5],
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Fit {
    // Similarity transform: uniform scale and rotation, with no shear.
    a: f64,
    b: f64,
    offset: Pt,
    pub(crate) residuals_mm: [f64; 5],
}

impl Fit {
    pub(crate) fn scale(self) -> f64 {
        self.a.hypot(self.b)
    }

    pub(crate) fn map(self, (x, y): Pt) -> Pt {
        (self.a * x - self.b * y + self.offset.0, self.b * x + self.a * y + self.offset.1)
    }

    pub(crate) fn worst(self) -> f64 {
        self.residuals_mm.into_iter().fold(0.0, f64::max)
    }
}

impl Calibration {
    pub(crate) fn fit(self, size: Pt) -> Result<Fit, String> {
        if !self.target.valid()
            || !self.points.iter().all(|&(x, y)| (0.0..=size.0).contains(&x) && (0.0..=size.1).contains(&y))
        {
            return Err("Enter the measured rectangle and pick all five marks inside the photo.".into());
        }

        // Fit the four corners only. The centre is an independent check.
        let corners = &self.points[..4];
        let target = self.target.points();
        let mean = |points: &[Pt]| {
            let sum = points.iter().fold((0.0, 0.0), |acc, p| (acc.0 + p.0, acc.1 + p.1));
            (sum.0 / points.len() as f64, sum.1 / points.len() as f64)
        };
        let source_centre = mean(corners);
        let target_centre = target[4];
        let mut denom = 0.0;
        let mut real = 0.0;
        let mut imag = 0.0;
        for (&(px, py), &(tx, ty)) in corners.iter().zip(&target) {
            let (x, y) = (px - source_centre.0, py - source_centre.1);
            let (u, v) = (tx - target_centre.0, ty - target_centre.1);
            real += x * u + y * v;
            imag += x * v - y * u;
            denom += x * x + y * y;
        }
        if denom < 1.0 {
            return Err("The corner marks overlap. Pick the four corners and centre again.".into());
        }
        let (a, b) = (real / denom, imag / denom);
        let offset = (target_centre.0 - a * source_centre.0 + b * source_centre.1,
            target_centre.1 - b * source_centre.0 - a * source_centre.1);
        let mut fit = Fit { a, b, offset, residuals_mm: [0.0; 5] };
        if !(0.0001..=0.5).contains(&fit.scale()) {
            return Err("The photo has too little detail or the corner order is wrong. Retake it and pick the marks again.".into());
        }
        for (i, p) in self.points.into_iter().enumerate() {
            let (x, y) = fit.map(p);
            fit.residuals_mm[i] = (x - target[i].0).hypot(y - target[i].1);
        }
        if fit.worst() > FIT_TOLERANCE_MM {
            let i = fit.residuals_mm.iter().position(|&e| e == fit.worst()).unwrap();
            return Err(format!("{} is off by {:.2} mm. The limit is {:.2} mm. Check the marks or retake the photo straight above the mat.",
                POINT_NAMES[i], fit.worst(), FIT_TOLERANCE_MM));
        }
        Ok(fit)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Reference {
    pub name: String,
    pub picture: Picture,
    pub calibration: Option<Calibration>,
}

impl Reference {
    pub(crate) fn size(&self) -> Pt {
        (self.picture.0.width.into(), self.picture.0.height.into())
    }

    pub(crate) fn fit(&self) -> Option<Fit> {
        self.calibration.and_then(|calibration| calibration.fit(self.size()).ok())
    }

    pub(crate) fn preview_box(&self, (w, h): Pt) -> (Pt, f64) {
        let size = self.size();
        let zoom = (w / size.0).min(h / size.1) * 0.92;
        (((w - size.0 * zoom) / 2.0, (h - size.1 * zoom) / 2.0), zoom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doc::{Doc, Kind, Shape};
    use crate::machine::test_link;
    use crate::{Conn, Job, Studio, paper::Paper, print_sheet, project, regmarks::RegMarks};

    fn calibration() -> Calibration {
        let target = Target::default();
        let (s, c) = 0.16_f64.sin_cos();
        let points = target.points().map(|(x, y)| {
            let (u, v) = ((x - 105.0) * 4.0, (y - 105.0) * 4.0);
            (580.0 + c * u - s * v, 590.0 + s * u + c * v)
        });
        Calibration { target, points }
    }

    #[test]
    fn similarity_recovers_millimetres_and_rejects_skew_and_wrong_centre() {
        let mut calibration = calibration();
        let size = (1200., 1200.);
        let fit = calibration.fit(size).unwrap();
        for (point, expected) in calibration.points.into_iter().zip(calibration.target.points()) {
            let (x, y) = fit.map(point);
            assert!((x - expected.0).hypot(y - expected.1) < 1e-9);
        }
        assert!((fit.scale() - 0.25).abs() < 1e-9);
        calibration.points[4].0 += 4.0;
        assert!(calibration.fit(size).unwrap_err().contains("Centre is off by 1.00 mm"));
        calibration.points[4].0 -= 4.0;
        calibration.points[1].0 -= 36.0;
        assert!(calibration.fit(size).unwrap_err().contains("retake the photo straight above"));
        calibration.points = [(5., 5.); 5];
        assert!(calibration.fit(size).unwrap_err().contains("overlap"));
    }

    #[test]
    fn mat_photo_round_trip_keeps_the_reference_out_of_pdf_and_blocks_send() {
        let photo = Reference {
            name: "Grid photo".into(),
            picture: Picture(std::sync::Arc::new(craft::trace::Raster::from_fn(1200, 1200, |_, _| [120, 150, 170, 255]))),
            calibration: None,
        };
        let square = Shape::drawn(1, Kind::Rect, 25., 25., 15., 15.);
        let mut doc = Doc::from_shapes(vec![square]);
        let pdf = |doc: &Doc| print_sheet::sheet_pdf(doc, &RegMarks::default(), 210., 297., true);
        let ink = pdf(&doc);
        let mut studio = Studio::new();
        studio.machine_mut().conn = Conn::On { model: "CAMEO 5 ALPHA".into(), holders: vec![2, 0] };
        studio.machine_mut().status = Some(crate::Status::Ready);
        let (link, mut commands, _) = test_link();
        studio.machine_mut().link = Some(link);
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("reference.cameo");

        for calibration in [None, Some(calibration())] {
            doc.mat_photo = Some(Reference { calibration, ..photo.clone() });
            project::write(&file, &doc, Paper::default(), RegMarks::default(), false).unwrap();
            assert_eq!(std::fs::read(&file).unwrap()[6], 6);
            studio.doc = project::read(&file).unwrap().0;
            let loaded = studio.doc.mat_photo.as_ref().unwrap();
            assert_eq!(loaded.calibration, calibration);
            assert_eq!(loaded.name, photo.name);
            assert_eq!(loaded.size(), photo.size());
            assert!(loaded.picture.0.rgba == photo.picture.0.rgba);
            assert_eq!(studio.doc.shapes, doc.shapes);
            assert_eq!(pdf(&studio.doc), ink);
            for job in [Job::Design, Job::Mat(0), Job::ReadMarks, Job::Test] {
                assert_eq!(studio.blocked(job).as_deref(), Some(OUTPUT_LOCK));
                studio.start(job);
                assert!(commands.try_recv().is_err());
            }
        }
    }
}

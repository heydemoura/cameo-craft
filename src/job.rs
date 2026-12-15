//! Build a cut job (list of commands) from contours in millimetres.

use crate::protocol::mm_to_su;
use anyhow::{bail, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum Mat {
    /// 12x12 in cutting mat
    #[value(name = "12x12")]
    M12x12,
    /// 12x24 in cutting mat
    #[value(name = "12x24")]
    M12x24,
}

impl Mat {
    pub fn tg(self) -> u8 {
        match self {
            Mat::M12x12 => 1,
            Mat::M12x24 => 2,
        }
    }
    /// Cut area (feed, carriage) in SU, as sent with `Z`.
    pub fn area_su(self) -> (i64, i64) {
        match self {
            Mat::M12x12 => (6066, 6066),
            Mat::M12x24 => (12162, 6066),
        }
    }
    /// Reply expected to `U` after the header, when known.
    pub fn expected_u(self) -> Option<(i64, i64)> {
        match self {
            Mat::M12x12 => Some((6100, 6100)),
            // opencutter's inferred 12200,6100 — not verified on our machine yet,
            // so it is only printed, never enforced.
            Mat::M12x24 => None,
        }
    }
    /// Cut area in mm (width = carriage axis x, height = feed axis y).
    pub fn area_mm(self) -> (f64, f64) {
        let (feed, carriage) = self.area_su();
        (carriage as f64 / 20.0, feed as f64 / 20.0)
    }
}

#[derive(Debug, Clone, clap::Args)]
pub struct Settings {
    #[arg(long, value_enum, default_value = "12x12")]
    pub mat: Mat,
    /// Speed 1..30
    #[arg(long, default_value_t = 5, value_parser = clap::value_parser!(u8).range(1..=30))]
    pub speed: u8,
    /// Force 1..40
    #[arg(long, default_value_t = 10, value_parser = clap::value_parser!(u8).range(1..=40))]
    pub force: u8,
    /// Acceleration 1..10
    #[arg(long, default_value_t = 3, value_parser = clap::value_parser!(u8).range(1..=10))]
    pub accel: u8,
    /// Blade offset 0..99
    #[arg(long, default_value_t = 18, value_parser = clap::value_parser!(u8).range(0..=99))]
    pub offset: u8,
    /// AutoBlade depth 0..10
    #[arg(long, default_value_t = 1, value_parser = clap::value_parser!(u8).range(0..=10))]
    pub depth: u8,
    /// On closed shapes, start this many mm before the start point and end
    /// this many mm past it so the cut closes cleanly (0 = off)
    #[arg(long, default_value_t = 1.0)]
    pub overlap: f64,
}

/// A polyline in mm: x to the right, y down, origin at the mat's top-left.
pub type Contour = Vec<(f64, f64)>;

pub fn header(mat: Mat) -> Vec<String> {
    vec![format!("TG{}", mat.tg()), "FN0".into(), "TB50,0".into()]
}

pub fn setup(s: &Settings) -> Vec<String> {
    let (feed, carriage) = s.mat.area_su();
    vec![
        "\\30,30".into(),
        format!("Z{feed},{carriage}"),
        "J1".into(),
        format!("!{},1", s.speed),
        format!("FX{},1", s.force),
        format!("TJ{}", s.accel),
        format!("FC{},1,1", s.offset),
        "FE0,1".into(),
        "FF1,1,1".into(),
        format!("TF{},1", s.depth), // must stay last in the setup block
    ]
}

pub fn trailer() -> Vec<String> {
    vec!["\\0,0".into(), "M0,0".into(), "FN0".into(), "TB50,0".into()]
}

/// Point in mm → (feed, carriage) SU.
pub fn su(p: (f64, f64)) -> (i64, i64) {
    (mm_to_su(p.1), mm_to_su(p.0))
}

pub fn contours(mat: Mat, contours: &[Contour]) -> Result<Vec<String>> {
    let (max_feed, max_car) = mat.area_su();
    let mut out = vec![];
    for c in contours.iter().filter(|c| c.len() >= 2) {
        let mut last = None;
        for (i, &p) in c.iter().enumerate() {
            let (a, b) = su(p);
            if !(0..=max_feed).contains(&a) || !(0..=max_car).contains(&b) {
                bail!("point ({:.2}, {:.2}) mm is outside the {:?} cut area", p.0, p.1, mat);
            }
            if last == Some((a, b)) {
                continue;
            }
            out.push(format!("{}{a},{b}", if i == 0 { 'M' } else { 'D' }));
            last = Some((a, b));
        }
    }
    Ok(out)
}

/// Body of a job sent after the status/tool/unit checks.
pub struct Job {
    pub header: Vec<String>,
    pub body: Vec<String>,
}

/// Point `d` mm along `c` walking from index 0 (forward) — used to extend
/// closed contours past their start.
fn walk_forward(c: &[(f64, f64)], mut d: f64) -> Vec<(f64, f64)> {
    let mut out = vec![];
    for w in c.windows(2) {
        let (a, b) = (w[0], w[1]);
        let len = ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt();
        if len >= d {
            let t = if len > 0.0 { d / len } else { 0.0 };
            out.push((a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t));
            return out;
        }
        out.push(b);
        d -= len;
    }
    out
}

/// Closed contour (first == last point): lead in `mm` along the closing
/// segment and run `mm` past the start.
pub fn with_overlap(c: &Contour, mm: f64) -> Contour {
    let closed = c.len() >= 3 && {
        let (a, b) = (c[0], c[c.len() - 1]);
        (a.0 - b.0).abs() < 1e-6 && (a.1 - b.1).abs() < 1e-6
    };
    if mm <= 0.0 || !closed {
        return c.clone();
    }
    let rev: Vec<_> = c.iter().rev().copied().collect();
    let lead_in = walk_forward(&rev, mm).last().copied().unwrap_or(c[0]);
    let mut out = vec![lead_in];
    // Lead-in point may sit past earlier vertices on tiny shapes; include
    // those vertices so the blade still follows the outline.
    let skipped: Vec<_> = walk_forward(&rev, mm);
    out.extend(skipped.iter().rev().skip(1).copied());
    out.extend(c.iter().copied());
    out.extend(walk_forward(c, mm));
    out
}

pub fn build(s: &Settings, cs: &[Contour]) -> Result<Job> {
    let mut body = setup(s);
    let cs: Vec<Contour> = cs.iter().map(|c| with_overlap(c, s.overlap)).collect();
    body.extend(contours(s.mat, &cs)?);
    body.extend(trailer());
    Ok(Job { header: header(s.mat), body })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn defaults() -> Settings {
        Settings { mat: Mat::M12x12, speed: 5, force: 10, accel: 3, offset: 18, depth: 1, overlap: 0.0 }
    }

    #[test]
    fn matches_verified_job_bytes() {
        let j = build(&defaults(), &[vec![(10.0, 10.0), (60.0, 10.0), (60.0, 60.0), (10.0, 10.0)]]).unwrap();
        assert_eq!(j.header.join("\x03") + "\x03", "TG1\x03FN0\x03TB50,0\x03");
        let setup = "\\30,30\x03Z6066,6066\x03J1\x03!5,1\x03FX10,1\x03TJ3\x03FC18,1,1\x03FE0,1\x03FF1,1,1\x03TF1,1\x03";
        let body = j.body.join("\x03") + "\x03";
        assert!(body.starts_with(setup));
        // x right / y down → M<y>,<x>
        assert!(body.contains("M200,200\x03D200,1200\x03D1200,1200\x03D200,200\x03"));
        assert!(body.ends_with("\\0,0\x03M0,0\x03FN0\x03TB50,0\x03"));
    }

    #[test]
    fn overlap_on_closed_square() {
        let sq = vec![(10.0, 10.0), (60.0, 10.0), (60.0, 60.0), (10.0, 60.0), (10.0, 10.0)];
        let o = with_overlap(&sq, 1.0);
        assert_eq!(o.first(), Some(&(10.0, 11.0)), "lead-in 1 mm back along the closing edge");
        assert_eq!(o.last(), Some(&(11.0, 10.0)), "runs 1 mm past the start");
        assert_eq!(&o[1..6], &sq[..]);
        let open = vec![(0.0, 0.0), (5.0, 0.0)];
        assert_eq!(with_overlap(&open, 1.0), open);
    }

    #[test]
    fn refuses_out_of_area() {
        assert!(contours(Mat::M12x12, &[vec![(0.0, 0.0), (400.0, 0.0)]]).is_err());
        assert!(contours(Mat::M12x24, &[vec![(0.0, 0.0), (0.0, 600.0)]]).is_ok());
    }
}

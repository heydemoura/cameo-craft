//! Build a cut job (list of commands) from contours in millimetres.

use crate::protocol::{
    mm_to_su, MARK_INSET_MM, MARK_LENGTH_MM, MARK_THICKNESS_MM, MAX_CARRIAGE, MAX_COORD,
    SEARCH_MARGIN_MM, SU_PER_MM,
};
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
            Mat::M12x12 => (MAX_CARRIAGE, MAX_CARRIAGE),
            Mat::M12x24 => (MAX_COORD, MAX_CARRIAGE),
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
        (carriage as f64 / SU_PER_MM, feed as f64 / SU_PER_MM)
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

/// Gate the four-corner scan on a model reply, allowing a firmware suffix.
pub fn supports_registration(model: &str) -> bool {
    let name = model.trim().to_ascii_uppercase();
    name == "CAMEO 5 ALPHA" || name.strip_prefix("CAMEO 5 ALPHA V").is_some_and(|version| {
        version.split('.').all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
    })
}

/// Four printed L marks. Keep the actual elbow coordinates in millimetres
/// until after subtracting the origin so a half-unit inset does not shift
/// every path or change the distance between marks.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Registration {
    mat: Mat,
    top_left: (f64, f64),
    bottom_right: (f64, f64),
    length_su: i64,
    thickness_su: i64,
}

impl Registration {
    pub fn new(
        mat: Mat,
        top_left: (f64, f64),
        bottom_right: (f64, f64),
        length_mm: f64,
        thickness_mm: f64,
    ) -> Result<Self> {
        let (x, y) = top_left;
        let (r, b) = bottom_right;
        let (w, h) = mat.area_mm();
        if !MARK_INSET_MM.contains(&x) || !MARK_INSET_MM.contains(&y) {
            bail!("Registration mark insets must be between 2 and 40 mm.");
        }
        if !(x..=w).contains(&r) || !(y..=h).contains(&b) {
            bail!("Registration marks must fit the selected mat.");
        }
        if !MARK_LENGTH_MM.contains(&length_mm) || !MARK_THICKNESS_MM.contains(&thickness_mm) {
            bail!("Use mark lengths of 3–40 mm and thicknesses of 0.1–3 mm.");
        }
        let length_su = mm_to_su(length_mm);
        let thickness_su = mm_to_su(thickness_mm);
        if thickness_su >= length_su {
            bail!("Registration marks must be thinner than their length.");
        }
        let reg = Self { mat, top_left, bottom_right, length_su, thickness_su };
        let (height, width) = reg.spans_su();
        if height.min(width) <= 2 * length_su || (r - x).min(b - y) <= 2.0 * length_mm {
            bail!("Opposite registration marks must stay apart.");
        }
        let (feed, carriage) = mat.area_su();
        if mm_to_su(x) + width > carriage || mm_to_su(y) + height > feed {
            bail!("Registration scan exceeds the selected mat.");
        }
        Ok(reg)
    }

    pub fn mat(&self) -> Mat {
        self.mat
    }

    fn spans_su(&self) -> (i64, i64) {
        su((self.bottom_right.0 - self.top_left.0, self.bottom_right.1 - self.top_left.1))
    }

    /// The Alpha's four-corner search uses feed first, then carriage.
    /// See fablabnbg/inkscape-silhouette 075ee76, silhouette/Graphtec.py.
    /// The last command needs its own reply before sending any cut paths.
    pub fn scan_commands(&self) -> Vec<String> {
        let (height, width) = self.spans_su();
        let start = |v: f64| mm_to_su((v - SEARCH_MARGIN_MM).max(0.0));
        let (top, left) = (start(self.top_left.1), start(self.top_left.0));
        vec![
            "TB50,0".into(),
            "TB99".into(),
            "TB52,2".into(),
            format!("TB51,{}", self.length_su),
            format!("TB53,{}", self.thickness_su),
            "TB55,1".into(),
            format!("TB124,{height},{width},{top},{left}"),
        ]
    }
}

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
    /// Run setup after the unit check, then register before sending the body.
    pub(crate) registration: Option<(Registration, Vec<String>)>,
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
    Ok(Job { header: header(s.mat), registration: None, body })
}

/// The cutter sets its origin at the first elbow after a successful scan.
/// Validate against the printed rectangle before rounding to machine units.
pub fn build_registered(s: &Settings, cs: &[Contour], reg: Registration) -> Result<Job> {
    if reg.mat() != s.mat {
        bail!("Registration and cut job must use the same mat.");
    }
    if !s.overlap.is_finite() || s.overlap < 0.0 {
        bail!("Invalid cut overlap.");
    }
    let ((left, top), (right, bottom)) = (reg.top_left, reg.bottom_right);
    let mut paths = Vec::with_capacity(cs.len());
    for c in cs {
        let mut relative = Vec::with_capacity(c.len());
        for &(x, y) in c {
            if !(left..=right).contains(&x) || !(top..=bottom).contains(&y) {
                bail!("Keep every cut path inside the registration marks.");
            }
            relative.push((x - left, y - top));
        }
        paths.push(with_overlap(&relative, s.overlap));
    }
    let mut body = contours(s.mat, &paths)?;
    if !body.iter().any(|cmd| cmd.starts_with('D')) {
        bail!("No cut paths between the registration marks.");
    }
    body.extend(trailer());
    Ok(Job { header: header(s.mat), registration: Some((reg, setup(s))), body })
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
        assert!(j.registration.is_none());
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

    #[test]
    fn registration_requires_the_alpha_model() {
        for model in ["CAMEO 5 ALPHA", " CAMEO 5 ALPHA V1.02  ", "cameo 5 alpha v2.0.1"] {
            assert!(supports_registration(model));
        }
        for model in ["", "CAMEO 5 V1.02", "CAMEO 5 ALPHA PLUS", "CAMEO 5 ALPHABET",
            "CAMEO 5 ALPHA V", "CAMEO 5 ALPHA V1.2 OTHER", "CAMEO 5 ALPHA V1..2"] {
            assert!(!supports_registration(model));
        }
    }

    #[test]
    fn a4_scan_uses_printed_spans_and_waits_to_cut_in_mark_coordinates() {
        let i = 15.875;
        let reg = Registration::new(Mat::M12x12, (i, i), (210.0 - i, 297.0 - i), 20.0, 0.5).unwrap();
        let scan = reg.scan_commands();
        assert_eq!(scan, ["TB50,0", "TB99", "TB52,2", "TB51,400", "TB53,10", "TB55,1",
            "TB124,5305,3565,118,118"]);
        crate::protocol::pack(&scan).unwrap();
        let s = defaults();
        let j = build_registered(&s, &[vec![(i + 30., i + 40.), (i + 50., i + 60.)]], reg).unwrap();
        assert_eq!(j.header, header(s.mat));
        assert_eq!(j.registration, Some((reg, setup(&s))));
        assert_eq!(j.body, ["M800,600", "D1200,1000", "\\0,0", "M0,0", "FN0", "TB50,0"]);
    }

    #[test]
    fn registered_paths_keep_overlap_and_search_window_starts_on_mat() {
        let s = Settings { mat: Mat::M12x24, overlap: 1., ..defaults() };
        let reg = Registration::new(s.mat, (8., 19.), (258., 519.), 16., 0.75).unwrap();
        let scan = reg.scan_commands();
        assert_eq!(scan[3], "TB51,320");
        assert_eq!(scan[4], "TB53,15");
        assert_eq!(scan[6], "TB124,10000,5000,180,0");
        crate::protocol::pack(&scan).unwrap();
        let square = vec![(38., 49.), (88., 49.), (88., 99.), (38., 99.), (38., 49.)];
        let job = build_registered(&s, &[square], reg).unwrap();
        assert_eq!(job.body[0], "M620,600");
        assert_eq!(job.body[6], "D600,620");
    }

    #[test]
    fn invalid_marks_cannot_create_a_scan_plan() {
        let a = (15., 15.);
        let b = (195., 282.);
        for (origin, end, length, thickness) in [
            ((1.99, 15.), b, 20., 0.5), ((15., 40.01), b, 20., 0.5),
            ((f64::NAN, 15.), b, 20., 0.5), (a, (195., f64::INFINITY), 20., 0.5),
            (a, (304., 282.), 20., 0.5), (a, (195., 500.), 20., 0.5),
            (a, (55., 280.), 20., 0.5), (a, (14., 280.), 20., 0.5),
            (a, b, 40.01, 0.5), (a, b, 2.99, 0.5), (a, b, 3., 3.), (a, b, 3., 2.99),
            (a, b, 20., 0.09), (a, b, 20., 3.01), (a, b, f64::NAN, 0.5), (a, b, 20., f64::NAN),
        ] {
            assert!(Registration::new(Mat::M12x12, origin, end, length, thickness).is_err());
        }
    }

    #[test]
    fn no_rebasing_an_invalid_or_out_of_bounds_cut_into_a_valid_one() {
        let s = defaults();
        let reg = Registration::new(s.mat, (15., 15.), (195., 282.), 20., 0.5).unwrap();
        for end in [(14.999, 50.), (40., 282.001), (195.001, 42.), (f64::NAN, 55.), (20., f64::INFINITY)] {
            assert!(build_registered(&s, &[vec![(40., 40.), end]], reg).is_err());
        }
        assert!(build_registered(&s, &[], reg).is_err());
        assert!(build_registered(&s, &[vec![(40., 40.), (40., 40.001)]], reg).is_err());
        let different = Settings { mat: Mat::M12x24, ..s };
        assert!(build_registered(&different, &[vec![(40., 40.), (45., 45.)]], reg).is_err());
    }
}

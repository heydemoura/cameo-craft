//! Paths in millimetres to the machine's drawing commands, in inches.

use super::wire::Op;
use crate::job::{with_overlap, Contour, Mat};
use anyhow::{ensure, Result};

/// The clamp follows from the tool: pens go in A, blades in B.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    Blade,
    Pen,
}

/// What the app offers, in steps of ten machine units. The highest value
/// seen from the maker's software on an Explore Air 2 is 307.
pub const FORCE: std::ops::RangeInclusive<u8> = 1..=31;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Options {
    pub mat: Mat,
    pub tool: Tool,
    /// Tens of machine units.
    pub force: u8,
    /// Millimetres cut twice where a closed shape meets.
    pub overlap: f64,
}

/// Cut area in millimetres: 11.5 in wide, half an inch short of the mat.
pub fn area_mm(mat: Mat) -> (f64, f64) {
    match mat {
        Mat::M12x12 => (292.1, 292.1),
        Mat::M12x24 => (292.1, 596.9),
    }
}

const MM_PER_INCH: f64 = 25.4;
pub(super) const POINTS_PER_FRAME: usize = 13;
const POINT: usize = 9;
const UP: u8 = 2;
const DOWN: u8 = 0;
/// Where an Explore Air 2 rests its carriage, in inches.
const PARK: (f64, f64) = (4.0, 0.0);

/// Motion table accepted by an original Maker. Its fields aren't understood,
/// so the app sends it whole and offers no speed setting.
const GEOMETRY: [u8; 45] = [
    0x0f, 0x0f, 0x0f, 0x0f, 0x0f, 0x01, 0x2c, 0x01, 0x2c, 0x01, 0x90, 0x01, 0x90, 0x03, 0xe8,
    0x01, 0x2c, 0x01, 0x2c, 0x01, 0x90, 0x01, 0x90, 0x03, 0xe8, 0x03, 0xe8, 0x03, 0xe8, 0x07,
    0xd0, 0x07, 0xd0, 0x09, 0xc4, 0x03, 0xe8, 0x03, 0xe8, 0x0f, 0x14, 0x0f, 0x14, 0x61, 0xa8,
];

pub(super) type Command = (Op, Vec<u8>);

fn point(kind: u8, (x, y): (f64, f64)) -> [u8; POINT] {
    let mut out = [kind; POINT];
    out[1..5].copy_from_slice(&(x as f32).to_le_bytes());
    out[5..].copy_from_slice(&(y as f32).to_le_bytes());
    out
}

/// Everything sent after the person presses Go. Checked in full first, so a
/// bad path can't fail halfway through a cut.
pub(super) fn build(o: &Options, contours: &[Contour]) -> Result<Vec<Command>> {
    ensure!(FORCE.contains(&o.force), "Use pressure {}–{}.", FORCE.start(), FORCE.end());
    ensure!(o.overlap.is_finite() && (0.0..=5.0).contains(&o.overlap), "Check the overlap.");
    let (width, height) = area_mm(o.mat);
    let mut points = Vec::new();
    for contour in contours.iter().filter(|c| c.len() >= 2) {
        let contour = match o.tool {
            Tool::Blade => with_overlap(contour, o.overlap),
            Tool::Pen => contour.clone(),
        };
        let mut last = None;
        for &(x, y) in &contour {
            ensure!((0.0..=width).contains(&x) && (0.0..=height).contains(&y),
                "Part of the design is outside the {width} × {height} mm cut area.");
            let next = point(if last.is_none() { UP } else { DOWN }, (x / MM_PER_INCH, y / MM_PER_INCH));
            // Repeated points would only make the blade dwell.
            if last.is_some_and(|last: [u8; POINT]| last[1..] == next[1..]) { continue; }
            points.push(next);
            last = Some(next);
        }
    }
    ensure!(points.iter().any(|p| p[0] == DOWN), "There are no paths to cut.");
    points.push(point(UP, PARK));

    let (head, clamp) = match o.tool {
        Tool::Pen => (0xa9, 2),
        Tool::Blade => (0x28, 0),
    };
    let mut state = vec![head, 0, 0, 0x0d, 0x0c, 0x03, 0xe8, 0x03, 0xe8, clamp];
    state.extend((u16::from(o.force) * 10).to_be_bytes());
    let mut out = vec![
        (Op::MachineState, state),
        (Op::Geometry, GEOMETRY.to_vec()),
        (Op::BeginDraw, vec![0; 3]),
    ];
    out.extend(points.chunks(POINTS_PER_FRAME).map(|p| (Op::Vectors, p.concat())));
    out.push((Op::EndDraw, vec![0; 3]));
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(s: &str) -> Vec<u8> {
        s.split_whitespace().map(|b| u8::from_str_radix(b, 16).unwrap()).collect()
    }

    fn pen() -> Options {
        Options { mat: Mat::M12x12, tool: Tool::Pen, force: 12, overlap: 1.0 }
    }

    fn inches(points: &[(f64, f64)]) -> Contour {
        points.iter().map(|(x, y)| (x * 25.4, y * 25.4)).collect()
    }

    /// Bytes published for the job an original Maker accepted.
    #[test]
    fn matches_the_job_an_original_maker_accepted() {
        let square = inches(&[(2., 1.), (4., 1.), (4., 3.), (2., 3.), (2., 1.)]);
        let job = build(&pen(), &[square]).unwrap();
        assert_eq!(job[0], (Op::MachineState, hex("a9 00 00 0d 0c 03 e8 03 e8 02 00 78")));
        assert_eq!(job[1], (Op::Geometry, hex("0f 0f 0f 0f 0f 01 2c 01 2c 01 90 01 90 03 e8 01 2c 01 2c 01 90 01 90 03 e8 03 e8 03 e8 07 d0 07 d0 09 c4 03 e8 03 e8 0f 14 0f 14 61 a8")));
        assert_eq!(job[2], (Op::BeginDraw, vec![0; 3]));
        let square = hex("02 00 00 00 40 00 00 80 3f 00 00 00 80 40 00 00 80 3f 00 00 00 80 40 00 00 40 40 00 00 00 00 40 00 00 40 40 00 00 00 00 40 00 00 80 3f");
        assert_eq!(job[3].1[..45], square);
        assert_eq!(job[3].1[45..], point(UP, PARK), "the tool lifts before the carriage parks");
        assert_eq!(job[4], (Op::EndDraw, vec![0; 3]));
    }

    #[test]
    fn a_blade_uses_the_other_clamp_and_its_pressure() {
        let o = Options { tool: Tool::Blade, force: 20, ..pen() };
        let square = inches(&[(2., 1.), (4., 1.), (4., 3.), (2., 3.), (2., 1.)]);
        let job = build(&o, &[square]).unwrap();
        assert_eq!(job[0].1, hex("28 00 00 0d 0c 03 e8 03 e8 00 00 c8"));
        assert_eq!(job[3].1.len() / POINT, 8, "lead-in, five corners, overlap and park");
    }

    #[test]
    fn long_paths_split_without_losing_a_point() {
        let line: Contour = (0..40).map(|i| (f64::from(i), 5.0)).collect();
        let job = build(&pen(), &[line]).unwrap();
        let frames: Vec<_> = job.iter().filter(|(op, _)| *op == Op::Vectors).map(|(_, b)| b.len() / POINT).collect();
        assert_eq!(frames, [13, 13, 13, 2]);
    }

    #[test]
    fn nothing_is_built_from_a_bad_path_or_setting() {
        let ok = vec![(1., 1.), (9., 9.)];
        assert!(build(&pen(), &[]).is_err());
        assert!(build(&pen(), &[vec![(1., 1.)]]).is_err());
        assert!(build(&pen(), &[vec![(1., 1.), (1., 1.)]]).is_err());
        for bad in [(292.2, 1.), (1., 292.2), (-0.1, 1.), (f64::NAN, 1.), (1., f64::INFINITY)] {
            assert!(build(&pen(), &[ok.clone(), vec![(1., 1.), bad]]).is_err());
        }
        assert!(build(&Options { mat: Mat::M12x24, ..pen() }, &[vec![(1., 1.), (1., 590.)]]).is_ok());
        for force in [0, 32] {
            assert!(build(&Options { force, ..pen() }, &[ok.clone()]).is_err());
        }
    }
}

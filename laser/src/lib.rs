//! Offline laser planner. All public coordinates are top-left, Y-down millimetres.
//! Only the emitter converts to the A1 profile's lower-left G54 work coordinates.
//! No device discovery, IO, machine configuration or implicit return to origin.
#![forbid(unsafe_code)]

use serde::{Deserialize, Serialize};
use std::collections::HashSet;

mod gcode;
mod raster;
mod vector;

pub type Point = (f64, f64);
pub type Bounds = (Point, Point);
pub type Path = Vec<Point>;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum Mode {
    Cut,
    Score,
    Fill,
    Image,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum ImageMode {
    Threshold,
    Dither,
    Grayscale,
}

/// A known dialect and work envelope, never read from an untrusted document.
/// These are assumptions to qualify on the actual standard A1 before dispatch.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Profile {
    #[default]
    FalconA1,
}

impl Profile {
    pub fn bed(self) -> Point {
        (381., 305.)
    }
    pub fn max_power(self) -> u16 {
        1000
    }
    pub fn max_speed(self) -> f64 {
        12000.
    }
}

#[derive(Debug, Clone)]
pub enum Geometry<'a> {
    /// One compound shape. Separate shapes are separate geometry entries.
    Paths(Vec<Path>),
    /// Straight RGBA. World position of the upper-left corner and full edge
    /// vectors (including rotation and flips) for the source image.
    Image {
        rgba: &'a [u8],
        width: u32,
        height: u32,
        origin: Point,
        x_axis: Point,
        y_axis: Point,
    },
}

#[derive(Debug, Clone)]
pub struct Operation<'a> {
    pub id: u64,
    pub mode: Mode,
    /// Millimetres per minute.
    pub speed: f64,
    /// Percentage of full scale.
    pub power: f64,
    pub passes: u8,
    pub air: bool,
    /// Millimetres per scan row.
    pub interval: f64,
    pub image: ImageMode,
    pub threshold: u8,
    pub geometry: Vec<Geometry<'a>>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Move {
    /// The first rapid has no known departure point and uses from == to.
    pub from: Point,
    pub to: Point,
    /// Commanded S units. Always zero for a rapid.
    pub power: u16,
    /// Feed in mm/min, zero for a controller-governed rapid.
    pub speed: f64,
    pub op: u64,
    pub pass: u8,
    pub rapid: bool,
    pub air: bool,
}

/// Exposed read-only through Plan so only checked motions can reach the encoder.
#[derive(Clone, Debug, PartialEq)]
pub struct Preview {
    pub moves: Vec<Move>,
    /// Travel within the job, excluding the unknown initial approach.
    pub bounds: Bounds,
    pub burn_bounds: Bounds,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    profile: Profile,
    preview: Preview,
}

impl std::ops::Deref for Plan {
    type Target = Preview;
    fn deref(&self) -> &Preview {
        &self.preview
    }
}

const EMPTY: Bounds = (
    (f64::INFINITY, f64::INFINITY),
    (f64::NEG_INFINITY, f64::NEG_INFINITY),
);
const MAX_MOVES: usize = 500_000;
const TOO_LARGE: &str = "This laser job is too complex. Split it into smaller jobs.";

fn include(((x, y), (r, b)): &mut Bounds, (u, v): Point) {
    *x = x.min(u);
    *y = y.min(v);
    *r = r.max(u);
    *b = b.max(v);
}

fn component(x: f64) -> f64 {
    (x * 1000.).round() / 1000.
}

fn checked(profile: Profile, (x, y): Point) -> Result<Point, String> {
    let (w, h) = profile.bed();
    // Check the unrounded coordinates too. Only absorb floating point noise.
    if !(-1e-9..=w + 1e-9).contains(&x) || !(-1e-9..=h + 1e-9).contains(&y) {
        return Err(format!(
            "Laser travel outside the {w} × {h} mm bed. Check position and overscan."
        ));
    }
    Ok((component(x).max(0.), component(y).max(0.)))
}

fn power(profile: Profile, op: &Operation<'_>) -> u16 {
    (op.power * f64::from(profile.max_power()) / 100.).round() as u16
}

struct Builder {
    profile: Profile,
    preview: Preview,
    budget: usize,
}

impl Builder {
    fn work(&mut self, cost: usize) -> Result<(), String> {
        self.budget = self.budget.checked_sub(cost).ok_or(TOO_LARGE)?;
        Ok(())
    }

    /// A rapid always has power off. A zero-power feed keeps scan velocity.
    fn push(
        &mut self,
        op: &Operation<'_>,
        pass: u8,
        pt: Point,
        command: Option<u16>,
    ) -> Result<(), String> {
        let to = checked(self.profile, pt)?;
        let rapid = command.is_none();
        let from = self.preview.moves.last().map_or(to, |m| m.to);
        let power = command.unwrap_or_default();
        if self.preview.moves.len() >= MAX_MOVES {
            return Err(TOO_LARGE.into());
        }
        if power > 0 {
            if from == to {
                return Err("Marking segment collapses at 0.001 mm precision.".into());
            }
            include(&mut self.preview.burn_bounds, from);
            include(&mut self.preview.burn_bounds, to);
        }
        include(&mut self.preview.bounds, to);
        self.preview.moves.push(Move {
            from,
            to,
            power,
            speed: if rapid { 0. } else { component(op.speed) },
            op: op.id,
            pass,
            rapid,
            air: op.air,
        });
        Ok(())
    }
}

/// Execute markings in requested order before any cut. Inner cuts are always
/// completed before releasing the corresponding outline, even across operations.
pub fn plan(profile: &Profile, ops: &[Operation<'_>]) -> Result<Plan, String> {
    if ops.is_empty() {
        return Err("Assign at least one laser operation.".into());
    }
    let mut ids = HashSet::new();
    let mut job = Builder {
        profile: *profile,
        preview: Preview {
            moves: Vec::new(),
            bounds: EMPTY,
            burn_bounds: EMPTY,
        },
        budget: 25_000_000,
    };
    let mut vectors = vector::Vectors::default();
    for op in ops {
        if op.id == 0 || !ids.insert(op.id) {
            return Err("Laser operations need unique nonzero IDs.".into());
        }
        if !(1.0..=profile.max_speed()).contains(&op.speed)
            || !(0.1..=100.).contains(&op.power)
            || !(1..=20).contains(&op.passes)
        {
            return Err(format!(
                "Operation {} needs 1–12000 mm/min, 0.1–100% power and 1–20 passes.",
                op.id
            ));
        }
        if op.geometry.is_empty() {
            return Err(format!("Operation {} has no geometry.", op.id));
        }
        match op.mode {
            Mode::Score | Mode::Cut => vectors.add(&mut job, op)?,
            Mode::Fill | Mode::Image => raster::add(&mut job, op)?,
        }
    }
    vectors.finish(&mut job)?;
    if job.preview.burn_bounds == EMPTY {
        return Err("Laser job contains no marks.".into());
    }
    Ok(Plan {
        profile: *profile,
        preview: job.preview,
    })
}

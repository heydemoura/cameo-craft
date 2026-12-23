use super::{Plan, Point};
use std::fmt::Write;

const START: &str = "M5\nG21\nG90\nG94\nG54\n";

fn rapid(out: &mut String, (x, y): Point, height: f64) {
    writeln!(out, "G0 X{x:.3} Y{:.3} S0", height - y).unwrap();
}

impl Plan {
    /// Explicit units, positioning, work system and power. No user-supplied text,
    /// configuration writes, activation at rest, dwell or unreviewed parking.
    pub fn gcode(&self) -> String {
        let mut out = String::from(START);
        out.push_str("M4 S0\n");
        let mut air = None;
        let h = self.profile.bed().1;
        for m in &self.moves {
            if air != Some(m.air) {
                out.push_str(if m.air { "M8\n" } else { "M9\n" });
                air = Some(m.air);
            }
            if m.rapid {
                rapid(&mut out, m.to, h);
            } else {
                let (x, y) = m.to;
                writeln!(out, "G1 X{x:.3} Y{:.3} F{:.3} S{}", h - y, m.speed, m.power).unwrap();
            }
        }
        out.push_str("M5 S0\nM9\nG90\nM2\n");
        out
    }

    /// Disarmed motion around the whole travel envelope, including overscan.
    /// Different from the A1's own offline framing, which may emit light.
    pub fn frame_gcode(&self) -> String {
        let mut out = String::from(START);
        let ((l, t), (r, b)) = self.bounds;
        for p in [(l, t), (r, t), (r, b), (l, b), (l, t)] {
            rapid(&mut out, p, self.profile.bed().1);
        }
        out.push_str("M5 S0\nG90\nM2\n");
        out
    }
}

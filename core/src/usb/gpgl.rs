//! CAMEO 2 single-carriage GPGL. Protocol references (no driver code reused):
//! jordiboehme/flatcraft 8299bb1, docs/protocol/gpgl.md §§2–5, 7, 9;
//! fablabnbg/inkscape-silhouette 308df83, silhouette/Graphtec.py setup & plot;
//! vineofthedead-sudo/silhouette-on-linux 3f25a74, ss-gpgl Classic.

use crate::job::{self, Contour, Mat, Settings};
use crate::protocol::{Status, ESC, ETX};
use anyhow::{ensure, Result};

pub(super) const STATUS: &[u8] = &[ESC, 0x05];
pub(super) const MODEL: &[u8] = b"FG\x03";
const MAX_WRITE: usize = 256;

pub(super) fn model(reply: &[u8]) -> Result<String> {
    let name = std::str::from_utf8(reply)?.trim_end_matches(' ');
    ensure!(
        name == "CAMEO 2"
            || name.strip_prefix("CAMEO 2 V").is_some_and(|v| {
                v.split('.')
                    .all(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
            }),
        "Expected a CAMEO 2 firmware reply"
    );
    Ok(name.to_owned())
}

pub(super) fn status(reply: &[u8]) -> Result<Status> {
    // No trimming or digit search. A space-padded zero is a mark search reply.
    ensure!(matches!(reply, [b'0'..=b'4']), "Unexpected CAMEO 2 status");
    Ok(Status::parse(reply))
}

/// Compile an ordinary mat cut into the exact USB writes, excluding queries.
/// No user-provided command strings, registration, tool selection, acceleration
/// or automatic blade depth. The blade on this machine is set by hand.
pub fn build(s: &Settings, paths: &[Contour]) -> Result<Vec<Vec<u8>>> {
    ensure!((1..=10).contains(&s.speed), "CAMEO 2 speed must be 1–10");
    ensure!((1..=33).contains(&s.force), "CAMEO 2 force must be 1–33");
    ensure!(s.offset <= 99, "Blade offset must be 0–99");
    ensure!(
        s.overlap.is_finite() && s.overlap >= 0.,
        "Invalid cut overlap"
    );

    // Declare the physical grid from the top left. Keep Cameo Craft's
    // slightly smaller working area for the artwork, matching the preview.
    let grid = match s.mat {
        Mat::M12x12 => "Z6096,6096",
        Mat::M12x24 => "Z12192,6096",
    };
    let (width, height) = s.mat.area_mm();
    let mut packets = vec![vec![ESC, 0x04]];
    let mut emit = |cmd: &str| {
        let last = packets.last_mut().unwrap();
        if last.len() + cmd.len() + 1 > MAX_WRITE {
            packets.push(Vec::with_capacity(MAX_WRITE));
        }
        let packet = packets.last_mut().unwrap();
        packet.extend_from_slice(cmd.as_bytes());
        packet.push(ETX);
    };
    emit(&format!("!{}", s.speed));
    emit(&format!("FX{}", s.force));
    emit(&format!("FC{}", s.offset));
    for cmd in [
        "FY1", "FN0", "TB50,0", "\\0,0", grid, "L0", "FE0,0", "FF0,0,0",
    ] {
        emit(cmd);
    }

    let mut drawn = false;
    for path in paths {
        // Check before rounding. NaN and small negative values can otherwise
        // become valid zeroes when converted to device units.
        for &(x, y) in path {
            ensure!(
                (0.0..=width).contains(&x) && (0.0..=height).contains(&y),
                "Point ({x:.2}, {y:.2}) mm is outside the selected mat"
            );
        }
        let mut points: Vec<_> = job::with_overlap(path, s.overlap)
            .into_iter()
            .map(job::su)
            .collect();
        points.dedup();
        if points.len() < 2 {
            continue;
        }
        let (y, x) = points[0];
        emit(&format!("M{y},{x}"));
        // At most 16 absolute pairs (5 feed digits + 4 carriage digits)
        // fit comfortably in one write, with no split commands.
        for segment in points[1..].chunks(16) {
            let mut command = String::from("D");
            for (i, (y, x)) in segment.iter().enumerate() {
                use std::fmt::Write;
                if i != 0 {
                    command.push(',');
                }
                write!(command, "{y},{x}").unwrap();
            }
            emit(&command);
        }
        drawn = true;
    }
    ensure!(drawn, "No cut paths on the selected mat");
    emit("H"); // Flush the last draw, then park left.
    Ok(packets)
}

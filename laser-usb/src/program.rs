//! Check the actual bytes before the first write, including the frame path.
//! This deliberately accepts only the subset produced by the A1 emitter.
use crate::{
    Result,
    profile::{Point, inside},
};

const HEADER: &str = "M5\nG21\nG90\nG94\nG54\n";
const FOOTER: &str = "M5 S0\nG90\nM2\n";

pub fn jog((x, y): Point, dx: f64, dy: f64) -> Result<Vec<u8>> {
    let (x, y) = (x + dx, y + dy);
    if !inside((x, y)) {
        return Err("Jog would leave the work area.".into());
    }
    Ok(format!("{HEADER}G0 X{x:.3} Y{y:.3} S0\n{FOOTER}").into_bytes())
}

fn decimal(word: &str, prefix: char) -> Option<f64> {
    let value = word.strip_prefix(prefix)?;
    let (whole, decimal) = value.split_once('.')?;
    if whole.is_empty()
        || whole.len() > 5
        || decimal.len() != 3
        || !whole
            .bytes()
            .chain(decimal.bytes())
            .all(|ch| ch.is_ascii_digit())
    {
        return None;
    }
    value.parse().ok()
}

pub fn target(line: &str) -> Option<Point> {
    let mut words = line.split(' ').skip(1);
    Some((decimal(words.next()?, 'X')?, decimal(words.next()?, 'Y')?))
}

pub fn check(program: &[u8], max_speed: f64) -> Result<Point> {
    if program.len() > 64 * 1024 * 1024 {
        return Err("Job too large for USB. Save G-code instead.".into());
    }
    let body = std::str::from_utf8(program)
        .ok()
        .and_then(|p| p.strip_prefix(HEADER))
        .ok_or("Missing disarmed A1 header.")?;
    let (powered, body) = if let Some(s) = body.strip_prefix("M4 S0\n") {
        (true, s.strip_suffix("M5 S0\nM9\nG90\nM2\n"))
    } else {
        (false, body.strip_suffix(FOOTER))
    };
    let body = body.ok_or("Missing power-off sequence.")?;
    if !body.ends_with('\n') || body.contains('\r') {
        return Err("Invalid program line endings.".into());
    }
    let mut previous = None;
    let mut air_known = false;
    for line in body.lines() {
        if line.len() > 72 {
            return Err("Program line too long.".into());
        }
        if powered && matches!(line, "M8" | "M9") {
            air_known = true;
            continue;
        }
        let point = target(line)
            .filter(|p| inside(*p))
            .ok_or("Invalid or out-of-bounds XY move.")?;
        let mut words = line.split(' ');
        let mode = words.next();
        let arg = words.nth(2);
        match (mode, arg, words.next(), words.next()) {
            (Some("G0"), Some("S0"), None, None) => {}
            (Some("G1"), Some(f), Some(s), None) if powered && air_known && previous.is_some() => {
                let speed = decimal(f, 'F').ok_or("Missing feed.")?;
                let power = s
                    .strip_prefix('S')
                    .and_then(|word| word.parse::<u16>().ok())
                    .ok_or("Invalid power.")?;
                if power > 1000
                    || !(1.0..=max_speed).contains(&speed)
                    || (power > 0 && previous == Some(point))
                {
                    return Err("Invalid laser feed, power or stationary burn.".into());
                }
            }
            _ => return Err("Unsupported laser command.".into()),
        }
        previous = Some(point);
    }
    previous.ok_or_else(|| "No motion in laser job.".into())
}

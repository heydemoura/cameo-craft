//! A conservative allow-list for the standard A1. Unrecognized controllers
//! can report diagnostics, but cannot become ready.
use super::Result;
use std::collections::BTreeMap;

pub type Point = (f64, f64);
pub fn inside((x, y): Point) -> bool {
    (0.0..=381.).contains(&x) && (0.0..=305.).contains(&y)
}

fn finite(s: &str) -> Result<f64> {
    s.parse::<f64>()
        .ok()
        .filter(|x| x.is_finite())
        .ok_or_else(|| format!("Invalid controller value {s}."))
}

fn vector(s: &str) -> Result<[f64; 3]> {
    let mut parts = s.split(',');
    let mut values = [0.; 3];
    for value in &mut values {
        *value = finite(parts.next().ok_or("Incomplete coordinate report.")?)?;
    }
    if parts.next().is_some() {
        return Err("Unexpected axis count.".into());
    }
    Ok(values)
}

#[derive(PartialEq, Debug)]
pub struct Profile {
    device_id: Option<String>,
    build: String,
    version: String,
    settings: BTreeMap<u16, f64>,
}

impl Profile {
    pub fn max_rate(&self) -> f64 {
        self.settings[&110].min(self.settings[&111]).min(12000.)
    }

    pub fn parse(records: &[String]) -> Result<Self> {
        let mut device_id = None;
        let mut values = BTreeMap::new();
        let mut reports = BTreeMap::new();
        for line in records {
            if let Some((k, v)) = line.strip_prefix('$').and_then(|t| t.split_once('=')) {
                let k = k.parse::<u16>().map_err(|_| "Unknown setting number.")?;
                // Vendor extensions can contain text. Record only checked fields.
                if matches!(k,13|30..=32|110|111|120|121|130|131|150..=152|160|165)
                    && values.insert(k, finite(v)?).is_some()
                {
                    return Err(format!("Duplicate setting ${k}."));
                }
            } else if let Some((k, v)) = line
                .strip_prefix('[')
                .and_then(|s| s.strip_suffix(']'))
                .and_then(|s| s.split_once(':'))
            {
                if reports.insert(k, v.trim()).is_some() {
                    return Err(format!("Duplicate {k} report."));
                }
            } else if let Some(id) = line.strip_prefix("ID:") {
                if id.trim().is_empty() || device_id.replace(id.to_owned()).is_some() {
                    return Err("Ambiguous controller identity.".into());
                }
            } else {
                return Err("Unknown diagnostic response.".into());
            }
        }
        let get = |k: &str| {
            reports
                .get(k)
                .copied()
                .ok_or_else(|| format!("Missing {k} report."))
        };
        let version = get("VER")?;
        let build = get("software versions")?;
        if !version.starts_with("1.1") || !build.starts_with("CV40-MASTER-Release V") {
            return Err("Unverified controller. Expected A1 CV40 and GRBL 1.1.".into());
        }
        for (k, expected) in [
            (13, 0.), // Status reports must also be in mm.
            (30, 1000.),
            (31, 0.),
            (32, 1.),
            (130, 381.),
            (131, 305.),
            (160, 1.),
            (165, 1.),
        ] {
            if values.get(&k) != Some(&expected) {
                return Err(format!(
                    "Missing or incompatible A1 setting ${k} (expected {expected})."
                ));
            }
        }
        for k in [110, 111, 120, 121] {
            let min = if k >= 120 { 500. } else { 1. };
            if !values.get(&k).is_some_and(|v| *v >= min) {
                return Err(format!("Missing or insufficient motion limit ${k}."));
            }
        }
        for k in ["G54", "G92"] {
            if vector(get(k)?)? != [0.; 3] {
                return Err(format!("Unexpected {k} offset."));
            }
        }
        if finite(get("TLO")?)? != 0. {
            return Err("Unexpected tool offset.".into());
        }
        let modes: Vec<_> = get("GC")?.split_whitespace().collect();
        let unsafe_mode = modes.iter().any(|word| {
            matches!(
                *word,
                "M3" | "M4"
                    | "M7"
                    | "M8"
                    | "G20"
                    | "G91"
                    | "G55"
                    | "G56"
                    | "G57"
                    | "G58"
                    | "G59"
                    | "G93"
            ) || word.strip_prefix('S').is_some_and(|n| finite(n) != Ok(0.))
        });
        if unsafe_mode
            || !["G54", "G21", "G90", "G94", "M5", "M9"]
                .iter()
                .all(|word| modes.contains(word))
            || !modes
                .iter()
                .any(|v| v.strip_prefix('S').is_some_and(|n| finite(n) == Ok(0.)))
        {
            return Err("Unexpected parser state, power or work system.".into());
        }
        Ok(Self {
            device_id,
            build: build.into(),
            version: version.into(),
            settings: values,
        })
    }
}

#[derive(Debug)]
pub struct Report<'a> {
    pub state: &'a str,
    pub position: Point,
    /// Overrides are intermittent. Omission never certifies neutral settings.
    pub neutral_overrides: bool,
}

impl<'a> Report<'a> {
    pub fn parse(line: &'a str) -> Result<Self> {
        let parts = line
            .strip_prefix('<')
            .and_then(|s| s.strip_suffix('>'))
            .ok_or("Malformed status.")?;
        let mut parts = parts.split('|');
        let state = parts.next().ok_or("No machine state.")?;
        if !matches!(state, "Idle" | "Run" | "Hold:0" | "Hold:1") {
            return Err(format!("Controller is in {state}."));
        }
        let mut position = None;
        let mut speeds = None;
        let mut neutral_overrides = false;
        for part in parts {
            let (k, val) = part.split_once(':').ok_or("Malformed status field.")?;
            match k {
                "MPos" | "WPos" if position.is_none() => {
                    let [x, y, _] = vector(val)?;
                    if !inside((x, y)) {
                        return Err("Reported position is outside the work area.".into());
                    }
                    position = Some((x, y));
                }
                "FS" if speeds.is_none() => {
                    let (f, s) = val.split_once(',').ok_or("Missing laser power.")?;
                    let (f, s) = (finite(f)?, finite(s)?);
                    if f < 0. || !(0.0..=1000.).contains(&s) {
                        return Err("Invalid feed or laser power.".into());
                    }
                    speeds = Some((f, s));
                }
                "WCO" if vector(val)? == [0.; 3] => {}
                "Ov" if !neutral_overrides && val == "100,100,100" => neutral_overrides = true,
                "Bf" | "Ln" | "A" => {} // Never use advertised buffer capacity as authorization.
                _ => return Err(format!("Unsafe or unknown controller field {part}.")),
            }
        }
        let speeds = speeds.ok_or("Missing controller feed or power status.")?;
        if matches!(state, "Idle" | "Hold:0") && speeds != (0., 0.) {
            return Err("Controller has not confirmed zero speed and power.".into());
        }
        Ok(Self {
            state,
            position: position.ok_or("Missing controller position.")?,
            neutral_overrides,
        })
    }
}

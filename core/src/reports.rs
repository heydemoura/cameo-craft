//! Experimental offline checks on saved `mat-report` output. This module
//! has no transport or settings access, even in a Bluetooth-enabled build.

use anyhow::{ensure, Context, Result};
use cameo5a::{
    job::{self, Mat},
    protocol,
};
use std::{
    io::Read,
    path::{Path, PathBuf},
};

#[derive(clap::Subcommand)]
pub enum Comparison {
    /// Compare a 12x12 control and a 12x24 capture with tools unchanged
    Mat { small: PathBuf, long: PathBuf },
    /// Compare two 12x12 captures with holder 2 empty and then fitted with a pen
    Pen { empty: PathBuf, fitted: PathBuf },
}

struct Capture {
    model: String,
    mat: Mat,
    units: (i64, i64),
    holders: [i64; 2],
}

impl Capture {
    fn load(path: &Path) -> Result<Self> {
        const LIMIT: u64 = 16 * 1024;
        let mut text = String::new();
        // Reports occupy a few hundred bytes, including the readable summary.
        std::fs::File::open(path)?
            .take(LIMIT + 1)
            .read_to_string(&mut text)?;
        ensure!(
            text.len() as u64 <= LIMIT,
            "Expected one short mat-report capture"
        );
        Self::parse(&text)
    }

    fn parse(text: &str) -> Result<Self> {
        // Accept the original report format as well. Decode the raw replies
        // independently of any version-specific labels in the summary.
        let field = |label: &str| -> Result<&str> {
            let mut fields = text.lines().filter_map(|line| line.strip_prefix(label));
            let value = fields
                .next()
                .with_context(|| format!("Missing field {label}"))?;
            ensure!(
                fields.next().is_none(),
                "Repeated field {label} Save one report per file."
            );
            Ok(value.trim())
        };
        let bytes = |label: &str| -> Result<Vec<u8>> {
            field(label)?
                .split_ascii_whitespace()
                .map(|pair| {
                    ensure!(
                        pair.len() == 2 && pair.bytes().all(|b| b.is_ascii_hexdigit()),
                        "Invalid hex in {label}"
                    );
                    Ok(u8::from_str_radix(pair, 16)?)
                })
                .collect()
        };
        let model = field("model:")?.to_ascii_uppercase();
        ensure!(
            job::supports_registration(&model) && model.contains(" V"),
            "Expected a CAMEO 5 Alpha model with firmware version"
        );
        let mat = match field("mat profile:")? {
            "12x12" => Mat::M12x12,
            "12x24" => Mat::M12x24,
            _ => anyhow::bail!("Unknown mat profile"),
        };
        let units = protocol::parse_mat_units(&bytes("U bytes:")?)?;
        let holders = protocol::parse_holders(&bytes("tool bytes:")?)?
            .try_into()
            .map_err(|_| anyhow::anyhow!("Expected exactly two holder codes"))?;
        Ok(Self {
            model,
            mat,
            units,
            holders,
        })
    }

    fn check_control(&self, other: &Self) -> Result<()> {
        ensure!(
            self.model == other.model,
            "Model or firmware differs between reports"
        );
        ensure!(
            self.mat == Mat::M12x12 && Some(self.units) == self.mat.expected_u(),
            "The first report must be a 12x12 control matching the verified unit reply"
        );
        ensure!(
            self.holders[0] == other.holders[0],
            "Holder 1 changed between reports"
        );
        Ok(())
    }

    fn check_mat(&self, long: &Self) -> Result<String> {
        self.check_control(long)?;
        ensure!(
            long.mat == Mat::M12x24,
            "Expected a 12x24 profile in the second report"
        );
        ensure!(
            self.holders == long.holders,
            "Keep both tools unchanged for the mat comparison"
        );
        // A hypothesis for review only. Never populate Mat::expected_u from this.
        let (feed, carriage) = self.units;
        let candidate = (2 * feed, carriage);
        ensure!(
            long.units == candidate,
            "12x24 reply {:?} differs from the double-feed hypothesis {candidate:?}. Keep both reports for review.",
            long.units
        );
        Ok(format!(
            "{} · 12x24 reply {candidate:?} matches the double-feed hypothesis.",
            self.model
        ))
    }

    fn check_pen(&self, fitted: &Self) -> Result<String> {
        self.check_control(fitted)?;
        ensure!(
            self.mat == fitted.mat && self.units == fitted.units,
            "Keep the 12x12 mat profile and unit reply unchanged"
        );
        ensure!(
            self.holders[1] == 0,
            "Expected holder 2 to be empty in the first report"
        );
        let code = fitted.holders[1];
        let label = protocol::tool_name(code);
        ensure!(
            code == protocol::CANDIDATE_PEN_CODE,
            "Holder 2 reported {code} ({label}). No pen match. Keep both reports for review."
        );
        Ok(format!(
            "{} · holder 2 changed from 0 to {code}, the candidate pen code.",
            self.model
        ))
    }
}

impl Comparison {
    pub fn run(&self) -> Result<()> {
        let load = |path: &Path| {
            Capture::load(path).with_context(|| format!("Reading {}", path.display()))
        };
        let result = match self {
            Self::Mat { small, long } => load(small)?.check_mat(&load(long)?)?,
            Self::Pen { empty, fitted } => load(empty)?.check_pen(&load(fitted)?)?,
        };
        println!("Experimental · {result}");
        println!("Offline comparison only. Hardware verification is still required. No settings changed.");
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn report(mat: &str, units: &str, holders: &str) -> String {
        format!("model:       CAMEO 5 ALPHA V1.02\r\nmat profile: {mat}\r\nU bytes:     {}\r\ntool bytes:  {}\r\n",
            protocol::hex(units.as_bytes()), protocol::hex(holders.as_bytes()))
    }

    fn small() -> String {
        report("12x12", " 6100, 6100\x03", " 2, 0\x03")
    }

    #[test]
    fn simulated_mat_match_is_only_a_hypothesis() {
        let control = Capture::parse(&small()).unwrap();
        let long = Capture::parse(&report("12x24", "12200,6100\x03", "2,0\x03")).unwrap();
        assert!(control.check_mat(&long).unwrap().contains("hypothesis"));
        assert_eq!(Mat::M12x24.expected_u(), None);
        assert!(control.check_mat(&control).is_err());
        assert!(long.check_mat(&control).is_err());
        for s in [
            report("12x24", "6100,12200\x03", "2,0\x03"),
            report("12x24", "12199,6100\x03", "2,0\x03"),
            report("12x24", "12200,6100\x03", "2,7\x03"),
        ] {
            assert!(control.check_mat(&Capture::parse(&s).unwrap()).is_err());
        }
    }

    #[test]
    fn pen_comparison_requires_controls_and_only_accepts_a_candidate() {
        let control = Capture::parse(&small()).unwrap();
        let pen = report("12x12", "6100,6100\x03", "2,7\x03");
        let fitted = Capture::parse(&pen).unwrap();
        assert!(control.check_pen(&fitted).unwrap().contains("candidate"));
        assert!(fitted.check_pen(&fitted).is_err());
        for s in [
            small() + "holder 2:    7 (pen)\n",
            pen.replace("V1.02", "V1.03"),
            report("12x24", "6100,6100\x03", "2,7\x03"),
            report("12x12", "6100,6101\x03", "2,7\x03"),
            report("12x12", "6100,6100\x03", "1,7\x03"),
            report("12x12", "6100,6100\x03", "2,1\x03"),
            report("12x12", "6100,6100\x03", "2,99\x03"),
        ] {
            assert!(control.check_pen(&Capture::parse(&s).unwrap()).is_err());
        }
    }

    #[test]
    fn refuse_malformed_incomplete_or_combined_captures() {
        for bad in [
            small().replace(" ALPHA V1.02", ""),
            small().replace(" V1.02", ""),
            small().replace("12x12", "other"),
            small().replace("U bytes:", "missing:"),
            small().replace("03", "gg"),
            small() + &small(),
            report("12x12", "6100,6100", "2,0\x03"),
            report("12x12", "6100,6100\x03", "2\x03"),
            report("12x12", "6100,6100\x03", "2,7,7\x03"),
        ] {
            assert!(Capture::parse(&bad).is_err());
        }
    }
}

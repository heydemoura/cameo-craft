//! CAMEO 5 Alpha wire protocol: framing, safety guard and packing.
//!
//! Everything that reaches the machine goes through [`check_command`] or
//! [`Esc`]; anything not on the allowlist is refused before it is written.

use anyhow::{bail, Result};

pub const SERVICE: &str = "e2088282-4fde-42f9-bb22-6ec3c7ed8f91";
pub const CHAR_WRITE: &str = "6d92661d-f429-4d67-929b-28e7a9780912";
pub const CHAR_REPLY: &str = "8dcf199a-30e7-4bd4-beb6-beb57dca866c";
pub const CHAR_STATUS: &str = "61490654-b5b4-458c-a867-9e15bc1471e0";

pub const ETX: u8 = 0x03;
pub const ESC: u8 = 0x1b;
/// Largest single GATT write the machine accepts.
pub const MAX_WRITE: usize = 182;
/// Largest batch sent before waiting for "ready" again.
pub const MAX_BATCH: usize = 1024;
/// Machine units per millimetre (1 SU = 0.05 mm).
pub const SU_PER_MM: f64 = 20.0;

/// The only ESC sequences we ever send. Others (0x11 arms a firmware
/// update, 0x12/0x13, 0x00, >= 0x0A) are deliberately unrepresentable.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Esc {
    Status,
    Stop,
    Tool,
}

impl Esc {
    pub fn bytes(self) -> [u8; 2] {
        let b = match self {
            Esc::Status => 0x05,
            Esc::Stop => 0x09,
            Esc::Tool => 0x15,
        };
        [ESC, b]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Ready,
    Busy,
    NoMat,
    Paused,
    Cancelling,
    Rejected,
    Unknown(u8),
}

impl Status {
    pub fn parse(reply: &[u8]) -> Status {
        match reply.iter().find(|b| b.is_ascii_digit()) {
            Some(b'0') => Status::Ready,
            Some(b'1') => Status::Busy,
            Some(b'2') => Status::NoMat,
            Some(b'3') => Status::Paused,
            Some(b'4') => Status::Cancelling,
            Some(b'5') => Status::Rejected,
            Some(&b) => Status::Unknown(b),
            None => Status::Unknown(0),
        }
    }
}

/// Provisional diagnostic label. Never use this code to authorise dispatch.
pub const CANDIDATE_PEN_CODE: i64 = 7;

pub fn tool_name(code: i64) -> &'static str {
    match code {
        0 => "none",
        1 => "ratchet blade",
        2 => "AutoBlade",
        3 => "deep-cut blade",
        4 => "kraft blade",
        5 => "rotary blade",
        6 => "punch",
        CANDIDATE_PEN_CODE => "pen",
        8 => "foil",
        _ => "unknown",
    }
}

/// A missing or malformed field must never shift holder 2 into position 1.
pub fn parse_holders(reply: &[u8]) -> Result<Vec<i64>> {
    let Some(bytes) = reply.strip_suffix(&[ETX]) else { bail!("Incomplete tool reply") };
    std::str::from_utf8(bytes)?.split(',')
        .map(|s| s.trim().parse::<u8>().map(i64::from).map_err(|_| anyhow::anyhow!("Invalid tool reply")))
        .collect()
}

/// Parse a reply like `"  1000,  1000,    10\x03"` into numbers.
pub fn parse_numbers(reply: &[u8]) -> Vec<i64> {
    String::from_utf8_lossy(reply)
        .trim_end_matches(ETX as char)
        .split(',')
        .filter_map(|s| s.trim().parse().ok())
        .collect()
}

/// Dimensions from a single complete U reply, in feed and carriage order.
pub fn parse_mat_units(reply: &[u8]) -> Result<(i64, i64)> {
    let Some(bytes) = reply.strip_suffix(&[ETX]) else { bail!("Incomplete mat unit reply") };
    let Some((feed, carriage)) = std::str::from_utf8(bytes)?.split_once(',') else {
        bail!("Expected two dimensions in the mat unit reply");
    };
    let positive = |field: &str| field.trim().parse::<i64>().ok().filter(|&n| n > 0)
        .ok_or_else(|| anyhow::anyhow!("Invalid dimension in the mat unit reply"));
    Ok((positive(feed)?, positive(carriage)?))
}

pub fn mm_to_su(mm: f64) -> i64 {
    (mm * SU_PER_MM).round() as i64
}

fn ints(s: &str, n: usize) -> Option<Vec<i64>> {
    let v: Vec<i64> = s.split(',').map(|p| p.parse().ok()).collect::<Option<_>>()?;
    (v.len() == n).then_some(v)
}

fn in_range(v: i64, lo: i64, hi: i64) -> bool {
    (lo..=hi).contains(&v)
}

/// Largest coordinate on either axis (12x24 mat feed length).
pub const MAX_COORD: i64 = 12162;
pub(crate) const MAX_CARRIAGE: i64 = 6066;

// Match the limits in Page Setup. The search starts up to 10 mm before
// the first elbow on each axis, never outside the mat.
pub(crate) const MARK_INSET_MM: std::ops::RangeInclusive<f64> = 2.0..=40.0;
pub(crate) const MARK_LENGTH_MM: std::ops::RangeInclusive<f64> = 3.0..=40.0;
pub(crate) const MARK_THICKNESS_MM: std::ops::RangeInclusive<f64> = 0.1..=3.0;
pub(crate) const SEARCH_MARGIN_MM: f64 = 10.0;

fn scan_axis(span: i64, start: i64, limit: i64) -> bool {
    let margin = mm_to_su(SEARCH_MARGIN_MM);
    let origin = if start == 0 { mm_to_su(*MARK_INSET_MM.start()) } else { start + margin };
    start <= mm_to_su(*MARK_INSET_MM.end()) - margin
        && span > 2 * mm_to_su(*MARK_LENGTH_MM.start())
        && origin + span <= limit
}

fn registration_command(cmd: &str) -> bool {
    let Some((op, args)) = cmd.split_once(',') else { return false };
    // Only canonical unsigned decimal fields. Bound length before parsing
    // or adding scan dimensions, even on the raw query path.
    if args.split(',').any(|n| n.is_empty() || n.len() > 5 || (n.len() > 1 && n.starts_with('0'))
        || !n.bytes().all(|b| b.is_ascii_digit()))
    {
        return false;
    }
    match op {
        "TB51" => ints(args, 1).is_some_and(|v| MARK_LENGTH_MM.contains(&(v[0] as f64 / SU_PER_MM))),
        "TB53" => ints(args, 1).is_some_and(|v| MARK_THICKNESS_MM.contains(&(v[0] as f64 / SU_PER_MM))),
        "TB124" => ints(args, 4).is_some_and(|v| {
            scan_axis(v[0], v[2], MAX_COORD) && scan_axis(v[1], v[3], MAX_CARRIAGE)
        }),
        _ => false,
    }
}

/// Allowlist check for one ASCII command (without the trailing ETX).
/// Everything not matched here is refused — see PROTOCOL.md's NEVER list.
pub fn check_command(cmd: &str) -> Result<()> {
    let ok = match cmd {
        "FG" | "G" | "U" | "[" | "FN0" | "TB50,0" => true,
        "TB99" | "TB52,2" | "TB55,1" => true,
        _ if cmd.starts_with("TB") => registration_command(cmd),
        _ => {
            let (head, rest) = cmd.split_at(cmd.find(|c: char| c.is_ascii_digit()).unwrap_or(cmd.len()));
            match head {
                "TG" => ints(rest, 1).is_some_and(|v| in_range(v[0], 1, 2)),
                "\\" | "Z" | "M" | "D" => ints(rest, 2)
                    .is_some_and(|v| v.iter().all(|&c| in_range(c, 0, MAX_COORD))),
                "J" => ints(rest, 1).is_some_and(|v| in_range(v[0], 1, 2)),
                "!" => ints(rest, 2).is_some_and(|v| in_range(v[0], 1, 30)),
                "FX" => ints(rest, 2).is_some_and(|v| in_range(v[0], 1, 40)),
                "TJ" => ints(rest, 1).is_some_and(|v| in_range(v[0], 1, 10)),
                "FC" => ints(rest, 3).is_some_and(|v| in_range(v[0], 0, 99) && v[1] == 1),
                "FE" => ints(rest, 2).is_some_and(|v| in_range(v[0], 0, 1)),
                "FF" => ints(rest, 3).is_some_and(|v| in_range(v[0], 0, 9) && in_range(v[1], 0, 9)),
                "TF" => ints(rest, 2).is_some_and(|v| in_range(v[0], 0, 10) && v[1] == 1),
                _ => false,
            }
        }
    };
    if !ok {
        bail!("refusing command not on the allowlist: {cmd:?}");
    }
    Ok(())
}

/// Frame commands into GATT writes: each write ≤ MAX_WRITE bytes, made of
/// whole ETX-terminated commands. Writes are then grouped into batches of
/// ≤ MAX_BATCH bytes; the caller waits for "ready" after each batch.
pub fn pack(cmds: &[String]) -> Result<Vec<Vec<Vec<u8>>>> {
    let mut batches: Vec<Vec<Vec<u8>>> = vec![];
    let mut batch: Vec<Vec<u8>> = vec![];
    let mut batch_len = 0;
    let mut write: Vec<u8> = vec![];
    let flush_write = |write: &mut Vec<u8>, batch: &mut Vec<Vec<u8>>, batch_len: &mut usize| {
        if !write.is_empty() {
            *batch_len += write.len();
            batch.push(std::mem::take(write));
        }
    };
    for cmd in cmds {
        check_command(cmd)?;
        let len = cmd.len() + 1;
        if len > MAX_WRITE {
            bail!("command too long for one write: {cmd:?}");
        }
        if write.len() + len > MAX_WRITE {
            flush_write(&mut write, &mut batch, &mut batch_len);
        }
        if batch_len + write.len() + len > MAX_BATCH {
            flush_write(&mut write, &mut batch, &mut batch_len);
            batches.push(std::mem::take(&mut batch));
            batch_len = 0;
        }
        write.extend_from_slice(cmd.as_bytes());
        write.push(ETX);
    }
    flush_write(&mut write, &mut batch, &mut batch_len);
    if !batch.is_empty() {
        batches.push(batch);
    }
    Ok(batches)
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allowlist() {
        for ok in ["FG", "G", "U", "[", "TG1", "FN0", "TB50,0", "\\30,30", "Z6066,6066", "J1",
            "!5,1", "FX10,1", "TJ3", "FC18,1,1", "FE0,1", "FF1,1,1", "TF1,1", "M1000,1000", "D0,0"] {
            check_command(ok).unwrap();
        }
        for bad in ["FP", "FPG", "TH", "TB72", "TB70", "FB", "TD", "TE", "ZF", "TA", "SC", "TN",
            "FD", "FM", "FY", "FU", "APS", "ACT", "AOC", "TS", "TR", "BZ", "BZK", "TZ", "tg1",
            "TG3", "!31,1", "FX41,1", "TJ11", "TF11,1", "TF1,2", "M-1,0", "M0,99999", "M1,2,3",
            "M", "", "TB50,1", "FG\x03"] {
            assert!(check_command(bad).is_err(), "{bad:?} should be refused");
        }
    }

    #[test]
    fn only_the_four_corner_scan_and_bounded_setup_are_allowed() {
        for ok in [
            "TB99", "TB52,2", "TB51,60", "TB51,800", "TB53,2", "TB53,60", "TB55,1",
            "TB124,5305,3565,118,118", "TB124,10000,5000,600,0",
        ] {
            check_command(ok).unwrap();
        }
        for bad in [
            "TB", "TB99,0", "TB52,0", "TB52,02", "TB55,0", "TB51,59", "TB51,801", "TB51,400,1",
            "TB53,1", "TB53,61", "TB53,+10", "TB53,010", "TB53, 10", "TB53,10\x03M0,0",
            "TB23,5305,3565", "TB123,5305,3565,118,118", "TB124,5305,3565,118", "TB124,5305,3565,118,118,0",
            "TB124,5305,3565,118,-1", "TB124,5305,3565,601,0", "TB124,120,5000,1,1",
            "TB124,0,5000,1,1", "TB124,12000,5000,200,200", "TB124,5000,6000,0,10",
            "TB124,9999999999999999999,5000,0,0", "TB124,5305,3565,,118", "TB124,5305,3565,0,0\x03",
        ] {
            assert!(check_command(bad).is_err(), "unexpectedly allowed {bad:?}");
        }
    }

    #[test]
    fn esc_bytes() {
        assert_eq!(Esc::Status.bytes(), [0x1b, 0x05]);
        assert_eq!(Esc::Stop.bytes(), [0x1b, 0x09]);
        assert_eq!(Esc::Tool.bytes(), [0x1b, 0x15]);
    }

    #[test]
    fn replies() {
        assert_eq!(parse_numbers(b"  1000,  1000,    10\x03"), vec![1000, 1000, 10]);
        assert_eq!(parse_holders(b" 2, 0\x03").unwrap(), vec![2, 0]);
        for bad in [b"?,2\x03".as_slice(), b",2\x03", b"2,0", b"2,0\x03,2\x03"] {
            assert!(parse_holders(bad).is_err());
        }
        assert_eq!(Status::parse(b"0\x03"), Status::Ready);
        assert_eq!(Status::parse(b"3\x03"), Status::Paused);
    }

    #[test]
    fn packing_limits() {
        let cmds: Vec<String> = (0..500).map(|i| format!("D{},{}", i * 10, i * 10)).collect();
        let batches = pack(&cmds).unwrap();
        let mut rebuilt = vec![];
        for b in &batches {
            assert!(b.iter().map(Vec::len).sum::<usize>() <= MAX_BATCH);
            for w in b {
                assert!(w.len() <= MAX_WRITE);
                assert_eq!(*w.last().unwrap(), ETX, "writes end on a command boundary");
                rebuilt.extend_from_slice(w);
            }
        }
        let expect: Vec<u8> = cmds.iter().flat_map(|c| c.bytes().chain([ETX])).collect();
        assert_eq!(rebuilt, expect);
    }
}

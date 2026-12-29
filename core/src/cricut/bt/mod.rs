//! Classic Bluetooth serial links. Pairing is left to the system's settings:
//! this only lists machines that are already paired and opens them.

#[cfg(target_os = "linux")]
#[path = "linux.rs"]
mod os;
#[cfg(target_os = "macos")]
#[path = "macos.rs"]
mod os;
#[cfg(windows)]
#[path = "windows.rs"]
mod os;
#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
mod os {
    use super::*;
    pub fn paired() -> Result<Vec<Device>> { Ok(vec![]) }
    pub fn open(_: [u8; 6]) -> Result<Box<dyn Wire>> { anyhow::bail!("Not supported on this system.") }
}

use super::{is_maker, Device, Wire};
use anyhow::{Context, Result};

/// The Bluetooth serial port service.
#[cfg_attr(target_os = "linux", allow(dead_code))]
const SERIAL_PORT: u32 = 0x1101;

/// Paired Makers, in or out of range. Doesn't connect to anything.
pub fn paired() -> Result<Vec<Device>> {
    let mut found = os::paired()?;
    found.retain(|d| is_maker(&d.name) && address(&d.id).is_some());
    found.sort_by(|a, b| (&a.name, &a.id).cmp(&(&b.name, &b.id)));
    found.dedup_by(|a, b| a.id == b.id);
    Ok(found)
}

pub(super) fn open(id: &str) -> Result<Box<dyn Wire>> {
    os::open(address(id).context("Not a Bluetooth address.")?)
}

/// Runs the Bluetooth helper process, if these arguments ask for it.
/// Only macOS needs one. Call this first in `main`.
pub fn bridge() -> bool {
    #[cfg(target_os = "macos")]
    return os::bridge();
    #[cfg(not(target_os = "macos"))]
    false
}

fn address(id: &str) -> Option<[u8; 6]> {
    let mut out = [0; 6];
    let mut parts = id.split([':', '-']);
    for byte in &mut out {
        let part = parts.next()?;
        if part.len() != 2 || !part.bytes().all(|b| b.is_ascii_hexdigit()) { return None; }
        *byte = u8::from_str_radix(part, 16).ok()?;
    }
    parts.next().is_none().then_some(out)
}

#[cfg_attr(target_os = "linux", allow(dead_code))]
fn text(address: [u8; 6]) -> String {
    address.map(|b| format!("{b:02X}")).join(":")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_round_trip_and_reject_anything_else() {
        assert_eq!(text(address("aa-0b-CC-01-02-ff").unwrap()), "AA:0B:CC:01:02:FF");
        for bad in ["", "AA:BB:CC:DD:EE", "AA:BB:CC:DD:EE:FF:00", "AA:BB:CC:DD:EE:F", "+1:BB:CC:DD:EE:FF", "GG:BB:CC:DD:EE:FF"] {
            assert!(address(bad).is_none(), "{bad}");
        }
    }
}

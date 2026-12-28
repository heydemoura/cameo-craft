//! The browser writes the file, so there is no card to inspect or read back.
use std::path::Path;

pub(super) fn save(path: &Path, data: &[u8], _: bool) -> Result<(), String> {
    if data.is_empty() || !path.extension().is_some_and(|s| s.eq_ignore_ascii_case("gcode")) {
        return Err("Choose a .gcode filename for a nonempty laser job.".into());
    }
    crate::sys::fs::write(path, data).map_err(|e| e.to_string())
}

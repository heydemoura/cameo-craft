//! Save only the already reviewed job. In card mode the caller asks the user
//! to choose the root of a dedicated FAT32 volume. A path alone cannot verify
//! the format, mount point, or which file the device will pick after ejection.
use std::fs::{self, File};
use std::io::{self, Read, Seek, Write};
use std::path::Path;
use tempfile::{Builder, NamedTempFile};

// Compare ASCII suffixes without discarding jobs with non-UTF-8 names.
fn conflict(path: &Path) -> bool {
    let Some(name) = path.file_name() else { return false };
    let mut bytes = name.as_encoded_bytes();
    while matches!(bytes.last(), Some(b'.' | b' ')) {
        bytes = &bytes[..bytes.len() - 1];
    }
    let Some(dot) = bytes.iter().rposition(|&b| b == b'.') else { return false };
    ["gcode", "gc", "g", "nc", "ngc", "bin", "hex", "uf2", "img", "dfu", "fw"]
        .iter()
        .any(|ext| bytes[dot + 1..].eq_ignore_ascii_case(ext.as_bytes()))
}

fn inspect(dir: &Path, published: Option<&Path>) -> io::Result<()> {
    let mut found = false;
    for entry in fs::read_dir(dir)? {
        let path = entry?.path();
        if published.is_some_and(|target| path.file_name() == target.file_name()) {
            found = true;
        } else if conflict(&path) {
            return Err(io::Error::other(format!(
                "Another job or firmware file was found at {}. Use a dedicated card with a single job.",
                path.display()
            )));
        }
    }
    if published.is_some() && !found {
        return Err(io::Error::other("The destination no longer lists the exported job."));
    }
    Ok(())
}

fn verify(mut file: File, data: &[u8]) -> io::Result<()> {
    file.rewind()?;
    let mut buf = [0u8; 16 * 1024];
    for chunk in data.chunks(buf.len()) {
        let part = &mut buf[..chunk.len()];
        file.read_exact(part)?;
        if part != chunk {
            return Err(io::Error::other("G-code readback mismatch."));
        }
    }
    if file.read(&mut buf)? != 0 {
        return Err(io::Error::other("Unexpected data after the last G-code line."));
    }
    Ok(())
}

fn stage(dir: &Path, data: &[u8], card: bool) -> io::Result<NamedTempFile> {
    if card { inspect(dir, None)?; }
    let mut temp = Builder::new().prefix("cameo-").suffix(".tmp").tempfile_in(dir)?;
    temp.write_all(data)?;
    temp.flush()?;
    temp.as_file().sync_all()?;
    Ok(temp)
}

fn publish(temp: NamedTempFile, dir: &Path, path: &Path, data: &[u8], card: bool) -> Result<(), String> {
    verify(temp.reopen().map_err(|e| e.to_string())?, data)
        .map_err(|e| format!("Could not verify the temporary G-code file. {e}"))?;
    if card { inspect(dir, None).map_err(|e| e.to_string())?; }
    // Use an OS no-replace rename where available. Never fall back to
    // std::fs::rename (can overwrite) or copying into an executable filename.
    let file = temp.persist_noclobber(path).map_err(|e| {
        if e.error.kind() == io::ErrorKind::AlreadyExists {
            "File already exists. Choose a new name.".to_owned()
        } else {
            format!("Could not publish a new G-code file safely. {}", e.error)
        }
    })?;

    let confirm = || -> io::Result<()> {
        file.sync_all()?;
        drop(file);
        #[cfg(unix)]
        File::open(dir)?.sync_all()?;
        verify(File::open(path)?, data)?;
        if card { inspect(dir, Some(path))?; }
        Ok(())
    };
    // Never remove an existing or newly published job after a race. The
    // pathname may now refer to another file.
    confirm().map_err(|e| format!(
        "The G-code file was created but could not be confirmed. Do not run it. {e}"
    ))
}

pub(super) fn save(path: &Path, data: &[u8], card: bool) -> Result<(), String> {
    if data.is_empty() || !path.extension().is_some_and(|s| s.eq_ignore_ascii_case("gcode")) {
        return Err("Choose a .gcode filename for a nonempty laser job.".into());
    }
    let dir = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let temp = stage(dir, data, card).map_err(|e| format!("Could not prepare the G-code file. {e}"))?;
    publish(temp, dir, path, data, card)
}

#[cfg(test)]
mod tests {
    use super::*;

    const JOB: &[u8] = b"M5\nM2\n";

    #[test]
    fn verified_card_job_can_coexist_with_notes_but_never_replaces_a_file() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::write(root.join("readme.txt"), b"keep").unwrap();
        let path = root.join("tag.GCODE");
        save(&path, JOB, true).unwrap();
        assert_eq!(fs::read(&path).unwrap(), JOB);
        assert!(save(&path, b"different", false).is_err());
        assert!(save(&root.join("second.gcode"), JOB, true).is_err());
        assert_eq!(fs::read(&path).unwrap(), JOB);
        assert_eq!(fs::read_dir(root).unwrap().count(), 2);
        save(&root.join("local.gcode"), JOB, false).unwrap();
    }

    #[test]
    fn card_conflicts_are_case_insensitive_and_preserved() {
        for name in ["old.g", "job.Gc", "work.NC", "old.NgC", "other.GCode", "CV40.bin.BIN", "board.HEX"] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join(name);
            fs::write(&path, b"original").unwrap();
            assert!(save(&dir.path().join("next.gcode"), JOB, true).is_err());
            assert_eq!(fs::read(&path).unwrap(), b"original");
            assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
        }
    }

    #[test]
    fn concurrent_change_after_staging_does_not_publish_or_overwrite() {
        for card in [true, false] {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path();
            let path = root.join("tag.gcode");
            let temp = stage(root, JOB, card).unwrap();
            assert!(!conflict(temp.path()));
            let other = if card { root.join("firmware.bin") } else { path.clone() };
            fs::write(&other, b"original").unwrap();
            assert!(publish(temp, root, &path, JOB, card).is_err());
            assert_eq!(fs::read(&other).unwrap(), b"original");
            assert_eq!(fs::read_dir(root).unwrap().count(), 1);
        }
    }

    #[test]
    fn empty_invalid_and_incomplete_files_are_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("tag.gcode");
        assert!(save(&path, &[], true).is_err());
        assert!(save(&path.with_extension("bin"), JOB, false).is_err());
        assert!(!path.exists());
        for data in [b"M5".as_slice(), b"M5\nM2\nextra", b"M5\nM3\n"] {
            let mut temp = tempfile::tempfile().unwrap();
            temp.write_all(data).unwrap();
            assert!(verify(temp, JOB).is_err());
        }
        let incomplete = stage(dir.path(), JOB, true).unwrap();
        incomplete.as_file().set_len(1).unwrap();
        assert!(publish(incomplete, dir.path(), &path, JOB, true).is_err());
        assert!(!path.exists());
        let guard = stage(dir.path(), JOB, true).unwrap();
        let other = dir.path().join("new.g");
        fs::write(&other, b"later").unwrap();
        assert!(inspect(dir.path(), Some(guard.path())).is_err());
    }
}

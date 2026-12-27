//! Puts a checked download where the running copy is. The app keeps running
//! from the old files until it restarts.

use std::fs;
#[cfg(not(target_os = "macos"))]
use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use craft::update::process;

use crate::about::APP_NAME;

const TEMP: &str = ".cameo-craft-update-";
#[cfg(windows)]
const OLD: &str = "cameo-craft.old-";

/// What an update replaces.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Target {
    /// The program file. Whatever else is in its folder may be the user's.
    #[cfg(not(target_os = "macos"))]
    Program(PathBuf),
    /// The whole app.
    #[cfg(target_os = "macos")]
    Bundle(PathBuf),
}

impl Target {
    /// The copy that `exe` runs from, or why it can't be replaced.
    pub fn of(exe: &Path) -> Result<Self, String> {
        if exe.ancestors().skip(1).any(|dir| dir.join("CACHEDIR.TAG").is_file()) {
            return Err("This copy was built from source, so it can’t replace itself.".into());
        }
        #[cfg(target_os = "macos")]
        let target = {
            let bundle = crate::windows::mac_bundle(exe).ok_or("This copy isn’t inside Cameo Craft.app, so it can’t replace itself.")?;
            if bundle.components().any(|part| part.as_os_str() == "AppTranslocation") {
                return Err("macOS is running this copy from a temporary place. Move Cameo Craft to Applications and open it from there to update it.".into());
            }
            Self::Bundle(bundle.to_owned())
        };
        #[cfg(not(target_os = "macos"))]
        let target = Self::Program(exe.to_owned());
        let folder = target.folder()?;
        tempfile::Builder::new().prefix(TEMP).tempfile_in(folder)
            .map_err(|_| format!("Cameo Craft can’t write to {}, so it can’t replace itself.", folder.display()))?;
        Ok(target)
    }

    fn path(&self) -> &Path {
        match self {
            #[cfg(not(target_os = "macos"))]
            Self::Program(path) => path,
            #[cfg(target_os = "macos")]
            Self::Bundle(path) => path,
        }
    }

    fn folder(&self) -> Result<&Path, String> {
        self.path().parent().ok_or_else(|| "Cameo Craft isn’t in a folder.".into())
    }

    /// Replace this copy with `version` from `package`.
    pub fn replace(&self, package: &Path, version: &str) -> Result<(), String> {
        #[cfg(target_os = "macos")]
        return replace_bundle(self.path(), self.folder()?, package, version);
        #[cfg(not(target_os = "macos"))]
        self.replace_program(package, |new| answers(new, version))
    }

    #[cfg(not(target_os = "macos"))]
    fn replace_program(&self, package: &Path, check: impl Fn(&Path) -> Result<(), String>) -> Result<(), String> {
        // Beside the old one, so that the swap is a rename.
        let mut new = tempfile::Builder::new().prefix(TEMP).suffix(std::env::consts::EXE_SUFFIX).tempfile_in(self.folder()?).map_err(place)?;
        unpack(package, new.as_file_mut())?;
        new.as_file().sync_all().map_err(place)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            new.as_file().set_permissions(fs::Permissions::from_mode(0o755)).map_err(place)?;
        }
        // Closed first: an open file can't be run.
        let new = new.into_temp_path();
        check(&new)?;
        swap(new, self.path())
    }
}

fn place(error: io::Error) -> String {
    format!("Couldn’t put the new version in place. {error}")
}

/// The new program must start on this computer and be the version it claims.
fn answers(program: &Path, version: &str) -> Result<(), String> {
    let mut command = process::command(program);
    command.arg("--version");
    let said = process::run_command(command, APP_NAME, Duration::from_secs(60))
        .map_err(|error| format!("The new version doesn’t start on this computer. {error}"))?;
    if is_version(&said, version) { Ok(()) } else { Err("The download isn’t the version it should be.".into()) }
}

fn is_version(said: &str, version: &str) -> bool {
    said.strip_prefix(APP_NAME).and_then(|rest| rest.strip_prefix(' ')).and_then(|rest| rest.strip_prefix(version))
        .is_some_and(|rest| rest.starts_with(char::is_whitespace))
}

#[cfg(all(unix, not(target_os = "macos")))]
fn unpack(package: &Path, to: &mut File) -> Result<(), String> {
    let mut archive = tar::Archive::new(flate2::read::GzDecoder::new(File::open(package).map_err(place)?));
    for entry in archive.entries().map_err(place)? {
        let mut entry = entry.map_err(place)?;
        if entry.header().entry_type().is_file() && entry.path().is_ok_and(|path| path == Path::new("Cameo Craft/cameo-craft")) {
            return io::copy(&mut entry, to).map(drop).map_err(place);
        }
    }
    Err("The download has no Cameo Craft in it.".into())
}

#[cfg(windows)]
fn unpack(package: &Path, to: &mut File) -> Result<(), String> {
    let mut archive = zip::ZipArchive::new(File::open(package).map_err(place)?).map_err(|error| place(error.into()))?;
    for at in 0..archive.len() {
        let mut entry = archive.by_index(at).map_err(|error| place(error.into()))?;
        // PowerShell may have written the names with backslashes.
        if entry.is_file() && entry.name().is_ok_and(|name| name.replace('\\', "/") == "Cameo Craft/cameo-craft.exe") {
            return io::copy(&mut entry, to).map(drop).map_err(place);
        }
    }
    Err("The download has no Cameo Craft in it.".into())
}

#[cfg(all(unix, not(target_os = "macos")))]
fn swap(new: tempfile::TempPath, program: &Path) -> Result<(), String> {
    new.persist(program).map_err(|error| place(error.error))
}

/// Windows keeps a running program from being deleted or written, but lets it
/// be renamed. The old one goes when no window runs it any more.
#[cfg(windows)]
fn swap(new: tempfile::TempPath, program: &Path) -> Result<(), String> {
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_millis();
    let old = program.with_file_name(format!("{OLD}{stamp}.exe"));
    fs::rename(program, &old).map_err(place)?;
    if let Err(error) = new.persist(program) {
        return Err(match fs::rename(&old, program) {
            Ok(()) => place(error.error),
            Err(_) => format!("{} The previous version is now {}.", place(error.error), old.display()),
        });
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn replace_bundle(bundle: &Path, folder: &Path, package: &Path, version: &str) -> Result<(), String> {
    use craft::update::install::macos::signed_by;
    let run = |program: &str, args: &[&std::ffi::OsStr]| {
        let mut command = process::command(program);
        command.args(args);
        process::run_command(command, program, Duration::from_secs(180))
    };
    let stage = tempfile::Builder::new().prefix(TEMP).tempdir_in(folder).map_err(place)?;
    run("/usr/bin/ditto", &["-x".as_ref(), "-k".as_ref(), package.as_os_str(), stage.path().as_os_str()])
        .map_err(|error| format!("Couldn’t unpack the download. {error}"))?;
    let new = stage.path().join("Cameo Craft/Cameo Craft.app");
    run("/usr/bin/codesign", &["--verify".as_ref(), "--deep".as_ref(), "--strict".as_ref(), new.as_os_str()])
        .map_err(|_| "The new version’s signature isn’t valid, so it wasn’t installed.")?;
    // A copy signed by its developer only gives way to one signed by the same developer.
    if let Some(team) = team(bundle)? && !signed_by(&new, &team) {
        return Err("The Mac version of this update isn’t signed yet, so it wasn’t installed. Try again later.".into());
    }
    let plist = new.join("Contents/Info.plist");
    let id = run("/usr/bin/plutil", &["-extract".as_ref(), "CFBundleIdentifier".as_ref(), "raw".as_ref(), plist.as_os_str()])?;
    if id.trim() != crate::APP_ID { return Err("The download isn’t Cameo Craft.".into()); }
    answers(&new.join("Contents/MacOS/cameo-craft"), version)?;
    let old = stage.path().join("Previous.app");
    fs::rename(bundle, &old).map_err(place)?;
    if let Err(error) = fs::rename(&new, bundle) {
        if fs::rename(&old, bundle).is_err() {
            // Never delete the only copy left.
            return Err(format!("{} The previous version is in {}.", place(error), stage.keep().display()));
        }
        return Err(place(error));
    }
    Ok(())
}

/// The developer team that signed `bundle`. None for a copy signed on the spot.
#[cfg(target_os = "macos")]
fn team(bundle: &Path) -> Result<Option<String>, String> {
    // codesign describes a bundle on its error stream.
    let output = process::command("/usr/bin/codesign").args(["--display", "--verbose=2"]).arg(bundle).output()
        .map_err(|error| format!("Couldn’t read this copy’s signature. {error}"))?;
    if !output.status.success() { return Err("Couldn’t read this copy’s signature.".into()); }
    Ok(team_in(&String::from_utf8_lossy(&output.stderr)))
}

#[cfg(any(target_os = "macos", test))]
fn team_in(description: &str) -> Option<String> {
    description.lines().find_map(|line| line.strip_prefix("TeamIdentifier=")).filter(|team| *team != "not set").map(str::to_owned)
}

/// Remove what earlier updates left beside the program: on Windows the version
/// that was running, anywhere a half-made file from an update that was cut off.
pub(super) fn tidy(exe: &Path) {
    let Some(entries) = exe.parent().and_then(|dir| fs::read_dir(dir).ok()) else { return };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if !entry.file_type().is_ok_and(|kind| kind.is_file()) { continue; }
        #[cfg(windows)]
        let replaced = name.starts_with(OLD) && name.ends_with(".exe");
        #[cfg(not(windows))]
        let replaced = false;
        // Another window may be writing a fresh one.
        let cut_off = name.starts_with(TEMP) && entry.metadata().and_then(|meta| meta.modified()).ok()
            .and_then(|time| time.elapsed().ok()).is_some_and(|age| age > Duration::from_secs(24 * 60 * 60));
        if replaced || cut_off { let _ = fs::remove_file(entry.path()); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_version_must_match_to_the_last_digit() {
        assert!(is_version("Cameo Craft 0.7.0 (abc123)\nCopyright", "0.7.0") && is_version("Cameo Craft 0.7.0\r\n", "0.7.0"));
        for said in ["Cameo Craft 0.7.01\n", "Cameo Craft 0.6.0\n", "0.7.0\n", "Cameo Craft 0.7.0-dev\n", ""] {
            assert!(!is_version(said, "0.7.0"), "{said}");
        }
    }

    #[test]
    fn a_mac_copy_knows_its_developer() {
        assert_eq!(team_in("Identifier=x\nTeamIdentifier=ABCDE12345\nSealed"), Some("ABCDE12345".into()));
        assert_eq!(team_in("Signature=adhoc\nTeamIdentifier=not set\n"), None);
    }

    #[cfg(target_os = "linux")]
    mod linux {
        use super::*;
        use std::os::unix::fs::PermissionsExt;

        fn package(dir: &Path, name: &str, program: &str) -> PathBuf {
            let path = dir.join("package.tar.gz");
            let mut tar = tar::Builder::new(flate2::write::GzEncoder::new(File::create(&path).unwrap(), flate2::Compression::fast()));
            for (name, body) in [("Cameo Craft/README.md", "new words"), (name, program)] {
                let mut header = tar::Header::new_gnu();
                header.set_size(body.len() as u64);
                header.set_mode(0o644);
                tar.append_data(&mut header, name, body.as_bytes()).unwrap();
            }
            tar.into_inner().unwrap().finish().unwrap();
            path
        }

        fn copy(dir: &Path) -> PathBuf {
            let app = dir.join("Apps");
            fs::create_dir(&app).unwrap();
            fs::write(app.join("cameo-craft"), "old").unwrap();
            fs::write(app.join("README.md"), "my notes").unwrap();
            app.join("cameo-craft")
        }

        const NEW: &str = "Cameo Craft 0.7.0 (abc)\n";

        /// Reads the answer instead of running for it. A process that starts
        /// briefly shares this one's open locks, which the draft tests count on.
        fn reads(version: &str) -> impl Fn(&Path) -> Result<(), String> {
            move |new| if is_version(&fs::read_to_string(new).unwrap(), version) { Ok(()) } else { Err("wrong version".into()) }
        }

        #[test]
        fn an_update_replaces_the_program_and_nothing_else() {
            let dir = tempfile::tempdir().unwrap();
            let exe = copy(dir.path());
            let target = Target::of(&exe).unwrap();
            target.replace_program(&package(dir.path(), "Cameo Craft/cameo-craft", NEW), reads("0.7.0")).unwrap();
            assert_eq!(fs::read_to_string(&exe).unwrap(), NEW);
            assert_eq!(fs::metadata(&exe).unwrap().permissions().mode() & 0o777, 0o755);
            assert_eq!(fs::read_to_string(exe.with_file_name("README.md")).unwrap(), "my notes");
            assert_eq!(fs::read_dir(exe.parent().unwrap()).unwrap().count(), 2, "nothing left behind");
        }

        #[test]
        fn a_bad_download_leaves_the_old_program_alone() {
            let dir = tempfile::tempdir().unwrap();
            let exe = copy(dir.path());
            let target = Target::of(&exe).unwrap();
            for (name, program, version) in [
                ("Cameo Craft/cameo-craft", NEW, "0.8.0"),
                ("Cameo Craft/cameo-craft", "not a program", "0.7.0"),
                ("elsewhere/cameo-craft", NEW, "0.7.0"),
            ] {
                assert!(target.replace_program(&package(dir.path(), name, program), reads(version)).is_err(), "{program}");
            }
            fs::write(dir.path().join("broken"), "junk").unwrap();
            assert!(target.replace_program(&dir.path().join("broken"), reads("0.7.0")).is_err());
            assert_eq!(fs::read_to_string(&exe).unwrap(), "old");
            assert_eq!(fs::read_dir(exe.parent().unwrap()).unwrap().count(), 2, "nothing left behind");
        }

        #[test]
        fn a_copy_built_from_source_is_left_to_its_developer() {
            let dir = tempfile::tempdir().unwrap();
            let exe = copy(dir.path());
            fs::write(dir.path().join("CACHEDIR.TAG"), "").unwrap();
            assert!(Target::of(&exe).unwrap_err().contains("built from source"));
        }

        #[test]
        fn tidying_spares_other_files_and_updates_under_way() {
            let dir = tempfile::tempdir().unwrap();
            let exe = copy(dir.path());
            let (fresh, stale) = (exe.with_file_name(format!("{TEMP}a")), exe.with_file_name(format!("{TEMP}b")));
            fs::write(&fresh, "").unwrap();
            File::create(&stale).unwrap().set_modified(std::time::SystemTime::now() - Duration::from_secs(3 * 24 * 60 * 60)).unwrap();
            tidy(&exe);
            assert!(fresh.exists() && !stale.exists() && exe.exists() && exe.with_file_name("README.md").exists());
        }
    }
}

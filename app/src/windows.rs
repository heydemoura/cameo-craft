//! One studio per OS process. Craft's visible root owns its event loop, close
//! policy and native menu. A sibling stays usable even if the first root exits.
use craft::egui;
use std::ffi::OsString;
use std::fs::{File, TryLockError};
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;

/// The number of a blank design, leased from every window of the app.
pub(super) struct Slot(usize, #[expect(dead_code, reason = "holds the lease")] File);

pub(super) struct Windows {
    pub requested: bool,
    numbers: Option<PathBuf>,
    errors: (mpsc::Sender<io::Error>, mpsc::Receiver<io::Error>),
}

impl Default for Windows {
    fn default() -> Self {
        Self { requested: false, numbers: None, errors: mpsc::channel() }
    }
}

impl Windows {
    pub fn number_designs(&mut self) {
        self.numbers = dirs::data_local_dir().map(|dir| dir.join("Cameo Craft/windows"));
    }

    // Keep a stable title and default Save As name for each blank design. A
    // crash releases the number. Read-only app data needn't block the editor.
    pub fn number(&self) -> Option<Slot> {
        self.numbers.as_deref().and_then(|dir| claim(dir).ok())
    }

    pub fn poll(&mut self, ctx: &egui::Context, light: bool) -> io::Result<()> {
        if std::mem::take(&mut self.requested) {
            let mut command = launch_command(&crate::update::exe()?, light, cfg!(target_os = "macos"), &[SECOND.into()]);
            let errors = self.errors.0.clone();
            let ctx = ctx.clone();
            // Reap the child off the UI thread. On macOS this waits for the
            // Launch Services request, on other platforms for the new window.
            std::thread::Builder::new().name("new-window".into()).spawn(move || {
                let result = command
                    .status()
                    .and_then(|status| if status.success() { Ok(()) } else { Err(io::Error::other(status.to_string())) });
                if let Err(error) = result {
                    let _ = errors.send(error);
                    ctx.request_repaint();
                }
            })?;
        }
        self.errors.1.try_recv().map_or(Ok(()), Err)
    }
}

pub(super) fn untitled(slot: Option<&Slot>) -> String {
    match slot {
        Some(Slot(n, _)) if *n > 1 => format!("Untitled {n}"),
        _ => "Untitled".into(),
    }
}

fn claim(dir: &Path) -> io::Result<Slot> {
    std::fs::create_dir_all(dir)?;
    for number in 1.. {
        let file = File::options().read(true).write(true).create(true).truncate(false).open(dir.join(format!("{number}.lock")))?;
        match file.try_lock() {
            Ok(()) => return Ok(Slot(number, file)),
            Err(TryLockError::WouldBlock) => continue,
            Err(TryLockError::Error(e)) => return Err(e),
        }
    }
    unreachable!()
}

// Ask Launch Services for a fresh instance of this exact bundle. Using the
// bundle ID could open a different installed version. Also support cargo run.
pub(super) fn mac_bundle(exe: &Path) -> Option<&Path> {
    let bundle = exe.ancestors().nth(3)?;
    (bundle.extension()? == "app" && exe == bundle.join("Contents/MacOS/cameo-craft")).then_some(bundle)
}

/// Tells a new window that the user has already been greeted.
pub(super) const SECOND: &str = "--second-window";

/// The updated app, with the saved projects that were open.
pub(super) fn restart_command(exe: &Path, light: bool, projects: &[PathBuf]) -> Command {
    let projects: Vec<OsString> = projects.iter().map(|path| std::path::absolute(path).unwrap_or_else(|_| path.clone()).into()).collect();
    launch_command(exe, light, cfg!(target_os = "macos"), &projects)
}

fn launch_command(exe: &Path, light: bool, macos: bool, args: &[OsString]) -> Command {
    // Never replay --connect or --mcp from the first window.
    let args = light.then(|| "--light".into()).into_iter().chain(args.iter().cloned());
    let mut command = if macos && let Some(bundle) = mac_bundle(exe) {
        let mut open = Command::new("/usr/bin/open");
        open.arg("-n").arg(bundle);
        let mut args = args.peekable();
        if args.peek().is_some() {
            open.arg("--args").args(args);
        }
        open
    } else {
        let mut app = Command::new(exe);
        app.args(args);
        app
    };
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW for the console
    }
    command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    command
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Studio,
        chrome::Action,
        doc::{Kind, Shape},
    };

    #[test]
    fn blank_titles_are_distinct_across_windows_and_tabs() {
        let dir = tempfile::tempdir().unwrap();
        let mut a = Studio::new();
        let mut b = Studio::new();
        a.untitled = Some(claim(dir.path()).unwrap());
        b.untitled = Some(claim(dir.path()).unwrap());
        assert_eq!(a.project_name(), "Untitled");
        assert_eq!(b.project_name(), "Untitled 2");
        assert_eq!(b.save_name(), "Untitled 2.cameo");
        drop(a);
        assert_eq!(claim(dir.path()).unwrap().0, 1);
        assert_eq!(b.project_name(), "Untitled 2");
        b.windows.numbers = Some(dir.path().to_owned());
        b.run(Action::New);
        assert_eq!(b.project_name(), "Untitled", "tabs take the free numbers of closed windows");
        b.run(Action::New);
        assert_eq!(b.project_name(), "Untitled 3");
    }

    #[test]
    fn new_window_leaves_the_design_undo_history_and_preview_alone() {
        let mut s = Studio::new();
        let id = s.doc.next_id();
        s.doc.add(Shape::drawn(id, Kind::Rect, 10., 20., 30., 40.));
        let revision = s.doc.revision;
        for preview in [false, true] {
            s.set_preview(preview);
            s.run(Action::NewWindow);
            assert!(std::mem::take(&mut s.windows.requested));
            assert_eq!(s.preview, preview);
            assert_eq!(s.doc.revision, revision);
            assert!(s.modified() && s.doc.can_undo());
            assert!(!s.file_prompt_pending());
        }
        s.run(Action::New);
        assert!(!s.windows.requested && s.tabs.len() == 2);
    }

    #[test]
    fn launch_forwards_the_appearance_and_named_files_only() {
        let path = Path::new("Cameo Craft/cameo-craft");
        let cmd = launch_command(path, false, false, &[]);
        assert_eq!(cmd.get_program(), path);
        assert_eq!(cmd.get_args().count(), 0);
        assert!(launch_command(path, true, false, &[]).get_args().eq(["--light"]));
        let app = Path::new("/Applications/Cameo Craft.app");
        let bin = app.join("Contents/MacOS/cameo-craft");
        let open = launch_command(&bin, true, true, &[]);
        assert_eq!(open.get_program(), "/usr/bin/open");
        assert!(open.get_args().eq(["-n", "/Applications/Cameo Craft.app", "--args", "--light"]));
        assert!(launch_command(&bin, false, true, &[]).get_args().eq(["-n", "/Applications/Cameo Craft.app"]));
        assert_eq!(launch_command(path, false, true, &[]).get_program(), path);
        let files = ["/tmp/A b.cameo".into()];
        assert!(launch_command(path, true, false, &files).get_args().eq(["--light", "/tmp/A b.cameo"]));
        assert!(launch_command(&bin, false, true, &files).get_args().eq(["-n", "/Applications/Cameo Craft.app", "--args", "/tmp/A b.cameo"]));
    }
}

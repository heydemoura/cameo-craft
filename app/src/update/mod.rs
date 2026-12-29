//! Finds new releases, tells the user and installs them.
//!
//! Each window asks GitHub when it opens and every few hours after that. The
//! first answer may open a notice. Later ones only light the button in the
//! title bar, so nothing interrupts work.

mod dialog;
mod install;
mod release;
mod signature;

use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use craft::egui::{self, Ui};
use craft::ui::dialog::DialogResult;
use craft::update::{Stop, http::Transfer};
use serde::{Deserialize, Serialize};

use crate::{Studio, about, windows};
use dialog::{Choice, UpdateDialog};
use install::Target;
use release::{Found, Trouble};

const EVERY: Duration = Duration::from_secs(6 * 60 * 60);
const AFTER_FAILURE: Duration = Duration::from_secs(30 * 60);
/// An answer slower than this no longer belongs to the app opening.
const OPENING: Duration = Duration::from_secs(60);

#[derive(Clone, Debug, PartialEq)]
enum Phase {
    Checking,
    Current,
    Unreachable(String),
    /// This newer version couldn't be confirmed as the original.
    Unconfirmed(String),
    Offer,
    Downloading { done: u64, total: u64 },
    Installing,
    Ready,
    Failed(String),
}

enum Event {
    Checked { asked: bool, answer: Result<Option<(Found, Option<String>)>, Trouble> },
    Downloading { done: u64, total: u64 },
    Installing,
    /// The version now in place.
    Installed(Result<String, Trouble>),
}

#[derive(Default, Deserialize, Serialize)]
#[serde(default)]
struct Choices {
    /// Don't show the notice when the app opens.
    quiet: bool,
}

pub(super) struct Updates {
    found: Option<Found>,
    blocked: Option<String>,
    phase: Phase,
    /// The notice waits for a moment when nothing else needs the user.
    notice: bool,
    /// Since when an answer counts as part of opening. None in a second window.
    opened: Option<Instant>,
    choices: Choices,
    /// The window to wake, and where the choices and downloads go. None keeps
    /// tests off the disk and network.
    home: Option<(egui::Context, PathBuf)>,
    stop: Arc<Stop>,
    restart: bool,
    events: (mpsc::Sender<Event>, mpsc::Receiver<Event>),
}

impl Default for Updates {
    fn default() -> Self {
        Self {
            found: None, blocked: None, phase: Phase::Current, notice: false, opened: None, choices: Choices::default(), home: None,
            stop: Arc::default(), restart: false, events: mpsc::channel(),
        }
    }
}

/// Where this copy was started from. An update moves the running file on some
/// systems, and asking again later would follow it.
pub(super) fn exe() -> std::io::Result<PathBuf> {
    static EXE: OnceLock<PathBuf> = OnceLock::new();
    if let Some(exe) = EXE.get() { return Ok(exe.clone()); }
    let exe = std::env::current_exe()?;
    Ok(EXE.get_or_init(|| exe).clone())
}

/// What to start once this window is gone.
static RESTART: Mutex<Option<(bool, Vec<PathBuf>)>> = Mutex::new(None);

/// Start the new version if the user asked for it. Called when the window has closed.
pub(super) fn restart_if_asked() {
    let asked = RESTART.lock().ok().and_then(|mut asked| asked.take());
    if let Some((light, projects)) = asked
        && let Err(error) = exe().and_then(|exe| windows::restart_command(&exe, light, &projects).spawn())
    {
        eprintln!("Cameo Craft was updated but couldn’t start again: {error}");
    }
}

impl Updates {
    fn choices_file(&self) -> Option<PathBuf> {
        self.home.as_ref().map(|(_, folder)| folder.join("updates.json"))
    }

    /// Start watching for releases.
    pub fn watch(&mut self, ctx: &egui::Context, folder: PathBuf, second_window: bool) {
        self.home = Some((ctx.clone(), folder));
        self.choices = self.choices_file().and_then(|path| fs::read(path).ok()).and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default();
        self.opened = (!second_window).then(Instant::now);
        let (events, ctx) = (self.events.0.clone(), ctx.clone());
        let _ = thread::Builder::new().name("update-watch".into()).spawn(move || {
            if let Ok(exe) = exe() { install::tidy(&exe); }
            loop {
                let answer = look();
                let pause = if answer.is_ok() { EVERY } else { AFTER_FAILURE };
                if events.send(Event::Checked { asked: false, answer }).is_err() { return; }
                ctx.request_repaint();
                thread::sleep(pause);
            }
        });
    }

    fn keep(&mut self, quiet: bool) -> Result<(), String> {
        if self.choices.quiet == quiet { return Ok(()); }
        self.choices.quiet = quiet;
        let Some(path) = self.choices_file() else { return Ok(()) };
        let bytes = serde_json::to_vec(&self.choices).map_err(|error| error.to_string())?;
        if let Some(dir) = path.parent() { fs::create_dir_all(dir).map_err(|error| error.to_string())?; }
        craft::atomic::atomic_write(&path, &bytes).map_err(|error| error.to_string())
    }

    fn working(&self) -> bool {
        matches!(self.phase, Phase::Downloading { .. } | Phase::Installing)
    }

    /// The words of the title-bar button.
    pub fn alert(&self) -> Option<&'static str> {
        match self.phase {
            Phase::Ready => Some("Restart to update"),
            _ if self.working() => Some("Updating…"),
            _ => self.found.is_some().then_some("Update available"),
        }
    }

    fn receive(&mut self, event: Event) {
        match event {
            // An update under way or in place stands, whatever a check says.
            Event::Checked { .. } if self.working() || self.phase == Phase::Ready => {}
            Event::Checked { asked, answer } => {
                let opening = !asked && self.opened.take().is_some_and(|opened| opened.elapsed() < OPENING);
                match answer {
                    Ok(Some((found, blocked))) => {
                        self.notice |= opening && !self.choices.quiet;
                        (self.found, self.blocked, self.phase) = (Some(found), blocked, Phase::Offer);
                    }
                    Ok(None) => (self.found, self.notice, self.phase) = (None, false, Phase::Current),
                    // Being offline or early for a release is no news unless someone asked.
                    Err(why) if asked => self.refuse(why, Phase::Unreachable),
                    Err(_) => {}
                }
            }
            Event::Downloading { done, total } => if self.working() { self.phase = Phase::Downloading { done, total } },
            Event::Installing => self.phase = Phase::Installing,
            Event::Installed(Ok(version)) => {
                if let Some(found) = &mut self.found { found.version = version; }
                self.phase = Phase::Ready;
            }
            Event::Installed(Err(_)) if self.stop.check().is_err() => self.phase = Phase::Offer,
            Event::Installed(Err(why)) => self.refuse(why, Phase::Failed),
        }
    }

    fn refuse(&mut self, why: Trouble, other: fn(String) -> Phase) {
        self.phase = match why {
            Trouble::Unconfirmed(version) => {
                self.found = None;
                Phase::Unconfirmed(version)
            }
            Trouble::Other(why) => other(why),
        };
    }

    /// The user closed the window.
    fn leave(&mut self) {
        match self.phase {
            Phase::Downloading { .. } => self.stop.cancel(),
            Phase::Installing | Phase::Ready => {}
            _ => self.phase = if self.found.is_some() { Phase::Offer } else { Phase::Current },
        }
    }

    fn check(&mut self) {
        self.phase = Phase::Checking;
        let Some((ctx, _)) = self.home.clone() else { return };
        let events = self.events.0.clone();
        thread::spawn(move || {
            let _ = events.send(Event::Checked { asked: true, answer: look() });
            ctx.request_repaint();
        });
    }

    fn install(&mut self) {
        if self.working() { return; }
        self.stop = Arc::default();
        self.phase = Phase::Downloading { done: 0, total: 0 };
        let Some((ctx, folder)) = self.home.clone() else { return };
        let (events, stop) = (self.events.0.clone(), self.stop.clone());
        thread::spawn(move || {
            let tell = |event| {
                let _ = events.send(event);
                ctx.request_repaint();
            };
            let done = exe().map_err(|error| Trouble::Other(error.to_string()))
                .and_then(|exe| fetch_and_replace(&exe, about::VERSION, &folder.join("updates"), &stop, &tell));
            tell(Event::Installed(done));
        });
    }
}

/// The newest release and why this copy couldn't take it, if it can't.
fn look() -> Result<Option<(Found, Option<String>)>, Trouble> {
    let found = release::latest(&release::client()?, &release::Source::github()?, about::VERSION)?;
    Ok(found.map(|found| {
        let blocked = match &found.package {
            None => Some("There is no ready-made version for this computer. Build this one from source.".into()),
            Some(_) => exe().map_err(|error| error.to_string()).and_then(|exe| Target::of(&exe)).err(),
        };
        (found, blocked)
    }))
}

/// Put the newest release where `exe` is. Returns its version.
fn fetch_and_replace(exe: &Path, running: &str, folder: &Path, stop: &Stop, tell: &dyn Fn(Event)) -> Result<String, Trouble> {
    let target = Target::of(exe)?;
    fs::create_dir_all(folder).map_err(|error| format!("Couldn’t make room for the download. {error}"))?;
    let lock = File::options().write(true).create(true).truncate(false).open(folder.join("lock")).map_err(|error| error.to_string())?;
    if lock.try_lock().is_err() { return Err("Another Cameo Craft window is updating. Restart when it has finished.".into()); }
    // The notice may be hours old, and packages can be replaced by signed ones.
    let http = release::client()?;
    let found = release::latest(&http, &release::Source::github()?, running)?.ok_or("The update is no longer available.")?;
    let package = found.package.ok_or("There is no ready-made version for this computer.")?;
    let sha256 = package.sha256.as_deref().ok_or("The release has no checksum for this package, so it wasn’t downloaded.")?;
    let file = folder.join(&package.name);
    let mut told = Instant::now();
    tell(Event::Downloading { done: 0, total: package.size });
    http.download(&package.url, &file, package.size, sha256, stop, &mut |transfer| {
        let (Transfer::Bytes { done, total } | Transfer::Reconnecting { done, total }) = transfer;
        if told.elapsed() > Duration::from_millis(100) {
            told = Instant::now();
            tell(Event::Downloading { done, total });
        }
    }).map_err(|error| if error == craft::update::protocol::PAUSED {
        "The connection dropped. Try again to carry on where it stopped.".to_owned()
    } else {
        format!("Couldn’t download the update: {error}.")
    })?;
    stop.check()?;
    tell(Event::Installing);
    let done = target.replace(&file, &found.version);
    // Kept after a failure: the next try checks it and skips the download.
    if done.is_ok() { let _ = fs::remove_file(&file); }
    done?;
    Ok(found.version)
}

impl Studio {
    /// Open the update window at whatever is known now.
    pub(super) fn show_update(&mut self) {
        self.updates.notice = false;
        let updates = &self.updates;
        self.dialogs_host.open(UpdateDialog {
            phase: updates.phase.clone(), found: updates.found.clone(), blocked: updates.blocked.clone(), quiet: updates.choices.quiet, picked: None, open: true,
        });
    }

    /// Help › Check for updates.
    pub(super) fn check_for_updates(&mut self) {
        if !self.updates.working() && self.updates.phase != Phase::Ready { self.updates.check(); }
        self.show_update();
    }

    fn free_for_notice(&self, ctx: &egui::Context) -> bool {
        !(self.cutting || self.laser.busy() || self.file_busy() || self.prompt_pending() || self.recovery.showing() || self.files.close
            || !self.dialogs_host.is_empty() || self.experiments.open || self.confirm.is_some() || self.mark_read.is_some()
            || !self.open_args.is_empty() || ctx.input(|input| input.pointer.any_down()))
    }

    pub(super) fn update_ui(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        while let Ok(event) = self.updates.events.1.try_recv() { self.updates.receive(event); }
        if self.updates.notice && self.free_for_notice(&ctx) {
            self.show_update();
            ctx.request_repaint();
        }
        let mut choice = None;
        if let Some(dialog) = self.dialogs_host.get_mut::<UpdateDialog>() {
            if dialog.phase != self.updates.phase { ctx.request_repaint(); }
            dialog.phase = self.updates.phase.clone();
            dialog.found = self.updates.found.clone();
            dialog.blocked = self.updates.blocked.clone();
            choice = dialog.picked.take().map(|picked| (picked, dialog.quiet));
        }
        if let Some(result) = self.dialogs_host.take::<UpdateDialog>() {
            choice = Some(match result {
                DialogResult::Ok(answer) => answer,
                _ => (Choice::Leave, self.updates.choices.quiet),
            });
        }
        if let Some((choice, quiet)) = choice {
            self.answer_update(choice, quiet, &ctx);
            ctx.request_repaint();
        }
        // "Cancel" on an unsaved design keeps the window, so a later close is a plain one.
        if self.updates.restart && !self.files.close && !self.prompt_pending() && !self.file_busy() && !self.saving_before_close() {
            self.updates.restart = false;
        }
    }

    fn answer_update(&mut self, choice: Choice, quiet: bool, ctx: &egui::Context) {
        if let Err(error) = self.updates.keep(quiet) {
            self.note = format!("Couldn’t save your choice about update notices. {error}");
        }
        match choice {
            Choice::Update => self.updates.install(),
            Choice::Check => self.updates.check(),
            Choice::Page => {
                if let Some(found) = &self.updates.found { ctx.open_url(egui::OpenUrl::new_tab(&found.page)); }
            }
            Choice::Restart => {
                self.updates.restart = true;
                if self.allow_close() { ctx.send_viewport_cmd(egui::ViewportCommand::Close); }
            }
            Choice::Leave => {}
        }
        if matches!(choice, Choice::Leave | Choice::Page) { self.updates.leave(); }
    }

    /// The window is closing for good. Note what to open again after an update.
    pub(super) fn arrange_restart(&mut self) {
        if !self.updates.restart { return; }
        let projects = self.tab_faces().into_iter().filter_map(|(_, face)| face.path).collect();
        let light = self.env.mode == craft::theme::ModeChoice::Light;
        if let Ok(mut restart) = RESTART.lock() { *restart = Some((light, projects)); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{chrome::Action, doc::{Kind, Shape}};
    use craft::ui::dialog::PromptChoice;

    fn found(version: &str) -> Found {
        Found { version: version.into(), summary: String::new(), page: "https://github.com/heydemoura/cameo-craft/releases".into(), package: None }
    }

    fn answer(asked: bool, version: &str) -> Event {
        Event::Checked { asked, answer: Ok(Some((found(version), None))) }
    }

    fn opening(quiet: bool) -> Updates {
        Updates { opened: Some(Instant::now()), choices: Choices { quiet }, ..Updates::default() }
    }

    #[test]
    fn the_notice_belongs_to_opening_and_the_button_stays() {
        let mut updates = opening(false);
        assert_eq!(updates.alert(), None);
        updates.receive(answer(false, "9.0.0"));
        assert!(updates.notice && updates.alert() == Some("Update available"));

        // Found while working: the button lights and nothing pops up.
        let mut updates = opening(false);
        updates.receive(Event::Checked { asked: false, answer: Ok(None) });
        updates.receive(answer(false, "9.0.0"));
        assert!(!updates.notice && updates.alert() == Some("Update available"));

        let mut late = Updates { opened: Instant::now().checked_sub(OPENING), ..Updates::default() };
        late.receive(answer(false, "9.0.0"));
        assert!(!late.notice && late.alert().is_some());

        let mut second = Updates::default();
        second.receive(answer(false, "9.0.0"));
        assert!(!second.notice && second.alert().is_some(), "a second window doesn't ask again");
    }

    #[test]
    fn the_checkbox_keeps_the_notice_away_next_time_until_it_is_cleared() {
        let dir = tempfile::tempdir().unwrap();
        let next_time = || {
            let bytes = fs::read(dir.path().join("updates.json")).unwrap();
            let mut updates = Updates { opened: Some(Instant::now()), choices: serde_json::from_slice(&bytes).unwrap(), ..Updates::default() };
            updates.receive(answer(false, "9.0.0"));
            (updates.notice, updates.alert().is_some())
        };
        let mut s = Studio::new();
        s.updates.home = Some((egui::Context::default(), dir.path().to_owned()));
        s.updates.receive(answer(false, "9.0.0"));
        s.answer_update(Choice::Leave, true, &egui::Context::default());
        assert_eq!(next_time(), (false, true), "no notice, but the button still says so");
        s.answer_update(Choice::Leave, false, &egui::Context::default());
        assert_eq!(next_time(), (true, true));
    }

    #[test]
    fn skipping_keeps_the_offer_and_being_offline_is_quiet() {
        let mut updates = opening(false);
        updates.receive(Event::Checked { asked: false, answer: Err("offline".into()) });
        assert_eq!((updates.phase.clone(), updates.alert()), (Phase::Current, None));
        updates.receive(Event::Checked { asked: true, answer: Err("offline".into()) });
        assert_eq!(updates.phase, Phase::Unreachable("offline".into()));
        updates.leave();
        updates.receive(answer(true, "9.0.0"));
        updates.leave();
        assert_eq!((updates.phase.clone(), updates.alert()), (Phase::Offer, Some("Update available")));
    }

    #[test]
    fn an_unconfirmed_release_is_quiet_until_someone_asks() {
        let unconfirmed = |asked| Event::Checked { asked, answer: Err(Trouble::Unconfirmed("9.0.0".into())) };
        let mut updates = opening(false);
        updates.receive(unconfirmed(false));
        assert_eq!((updates.phase.clone(), updates.notice, updates.alert()), (Phase::Current, false, None));

        updates.receive(unconfirmed(true));
        assert_eq!(updates.phase, Phase::Unconfirmed("9.0.0".into()));
        updates.leave();
        assert_eq!((updates.phase.clone(), updates.alert()), (Phase::Current, None));

        // Its files were replaced between the notice and Update now.
        updates.receive(answer(false, "9.0.0"));
        updates.install();
        updates.receive(Event::Installed(Err(Trouble::Unconfirmed("9.0.0".into()))));
        assert_eq!((updates.phase.clone(), updates.alert()), (Phase::Unconfirmed("9.0.0".into()), None));
    }

    #[test]
    fn an_update_runs_to_ready_can_be_cancelled_and_reports_a_failure() {
        let mut updates = Updates::default();
        updates.receive(answer(false, "9.0.0"));
        updates.install();
        updates.receive(answer(false, "9.1.0"));
        updates.receive(Event::Downloading { done: 1, total: 2 });
        assert_eq!(updates.phase, Phase::Downloading { done: 1, total: 2 });
        updates.leave();
        updates.receive(Event::Installed(Err("cancelled".into())));
        assert_eq!(updates.phase, Phase::Offer);

        updates.install();
        updates.receive(Event::Installed(Err("no room".into())));
        assert_eq!(updates.phase, Phase::Failed("no room".into()));
        updates.install();
        updates.receive(Event::Installing);
        updates.leave();
        updates.receive(Event::Installed(Ok("9.1.0".into())));
        updates.receive(answer(false, "9.2.0"));
        updates.leave();
        assert_eq!((updates.phase.clone(), updates.alert()), (Phase::Ready, Some("Restart to update")));
    }

    #[test]
    fn each_phase_offers_its_choices() {
        let mut dialog = UpdateDialog { phase: Phase::Offer, found: Some(found("9.0.0")), blocked: None, quiet: false, picked: None, open: true };
        let choices = |dialog: &UpdateDialog| dialog.face().1.into_iter().map(|(_, choice)| choice).collect::<Vec<_>>();
        assert_eq!(dialog.face().0, "Cameo Craft 9.0.0 is available");
        assert_eq!(choices(&dialog), [Choice::Update, Choice::Leave]);
        dialog.blocked = Some("Built from source".into());
        assert_eq!(choices(&dialog), [Choice::Page, Choice::Leave], "never offer what can't be done");
        dialog.phase = Phase::Unconfirmed("9.0.0".into());
        assert_eq!(choices(&dialog), [Choice::Check, Choice::Leave], "nothing leads to an unconfirmed download");
        dialog.phase = Phase::Ready;
        assert_eq!(choices(&dialog), [Choice::Restart, Choice::Leave]);
    }

    #[test]
    fn restarting_asks_about_unsaved_work_and_cancel_forgets_it() {
        let mut s = Studio::new();
        let id = s.doc.next_id();
        s.doc.add(Shape::drawn(id, Kind::Rect, 10., 20., 30., 40.));
        s.updates.phase = Phase::Ready;
        let ctx = egui::Context::default();
        let pass = |s: &mut Studio| {
            let mut frame = ctx.run_ui(egui::RawInput::default(), |ui| s.update_ui(ui));
            frame.textures_delta.clear();
        };
        s.answer_update(Choice::Restart, false, &ctx);
        assert!(s.file_prompt_pending() && !s.files.close);
        pass(&mut s);
        assert!(s.updates.restart, "still waiting for the answer");
        s.answer_file_prompt(PromptChoice::Cancel);
        pass(&mut s);
        assert!(!s.updates.restart && !s.files.close);

        s.answer_update(Choice::Restart, false, &ctx);
        s.answer_file_prompt(PromptChoice::Alternate);
        assert!(s.files.close);
        assert_eq!(RESTART.lock().unwrap().take(), Some((false, vec![])), "an unsaved design has no file to open");
    }

    #[test]
    fn a_running_job_holds_the_notice_back() {
        let ctx = egui::Context::default();
        let mut s = Studio::new();
        // The test runner's own arguments look like files to open.
        s.open_args.clear();
        assert!(s.free_for_notice(&ctx));
        s.cutting = true;
        assert!(!s.free_for_notice(&ctx));
        s.cutting = false;
        s.run(Action::About);
        assert!(!s.free_for_notice(&ctx), "one question at a time");
    }

    /// Set CAMEO_COPY to the program of an extracted older release. The copy
    /// runs while the published release takes its place.
    #[test]
    #[ignore = "downloads the latest release and replaces the copy at CAMEO_COPY"]
    fn a_real_running_copy_takes_the_published_release() {
        let exe = PathBuf::from(std::env::var_os("CAMEO_COPY").expect("CAMEO_COPY names the program to update"));
        let mut command = std::process::Command::new(&exe);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x4); // CREATE_SUSPENDED: in use, whatever the display can do
        }
        let mut running = command.spawn().unwrap();
        let folder = tempfile::tempdir().unwrap();
        let done = fetch_and_replace(&exe, "0.0.1", folder.path(), &Stop::default(), &|_| ());
        println!("still running: {:?}, outcome: {done:?}", running.try_wait().unwrap().is_none());
        let _ = running.kill();
        let _ = running.wait();
        if std::env::var_os("CAMEO_REFUSES").is_some() {
            assert!(matches!(done, Err(Trouble::Other(why)) if why.contains("isn’t signed yet")));
            return;
        }
        let version = done.unwrap();
        let said = std::process::Command::new(&exe).arg("--version").output().unwrap();
        assert!(String::from_utf8_lossy(&said.stdout).starts_with(&format!("Cameo Craft {version}")), "{said:?}");
        install::tidy(&exe);
        let left: Vec<_> = fs::read_dir(exe.parent().unwrap()).unwrap().flatten().map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name.contains("old") || name.contains("update")).collect();
        assert!(left.is_empty(), "left behind: {left:?}");
    }
}

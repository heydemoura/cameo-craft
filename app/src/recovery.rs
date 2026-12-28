//! Window-owned local drafts. Only a project snapshot goes into a draft.

use crate::sys::fs::{self, File, TryLockError};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, atomic::{AtomicBool, Ordering}};
use crate::sys::thread::{self, JoinHandle};
use std::time::{Duration, SystemTime};
use crate::sys::Instant;

use craft::egui::{self, Ui};
use craft::i18n::AgeStyle;
use craft::ui::dialog::{DialogResult, RecoveredDocument, RecoveryAnswer, RecoveryDialog};
use craft::ui::runtime::env::Env;
use serde::{Deserialize, Serialize};

use crate::{Doc, Studio, paper::Paper, project, regmarks::RegMarks};

/// Projects the Start page remembers.
const RECENT: usize = if cfg!(target_arch = "wasm32") {
    // In a browser this list is the only way to a kept project.
    usize::MAX
} else {
    24
};
const INTERVAL: Duration = Duration::from_secs(2);

#[derive(Clone, Deserialize, Serialize)]
pub(super) struct Origin {
    pub name: String,
    pub saved: Option<SystemTime>,
}

struct Draft {
    dir: PathBuf,
    lock: Option<File>,
    retired: AtomicBool,
}

impl Draft {
    fn acquire(dir: PathBuf) -> io::Result<Option<Self>> {
        let lock = File::options().read(true).write(true).create(true).truncate(false).open(dir.join("owner.lock"))?;
        match lock.try_lock() {
            Ok(()) => Ok(Some(Self { dir, lock: Some(lock), retired: AtomicBool::new(false) })),
            Err(TryLockError::WouldBlock) => Ok(None),
            Err(TryLockError::Error(error)) => Err(error),
        }
    }

    fn create(root: &Path, origin: &Origin) -> Result<Self, String> {
        fs::create_dir_all(root).map_err(reason)?;
        let mut bytes = [0; 16];
        getrandom::fill(&mut bytes).map_err(reason)?;
        let dir = root.join(format!("{:032x}", u128::from_ne_bytes(bytes)));
        #[cfg_attr(not(unix), expect(unused_mut))]
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder.create(&dir).map_err(reason)?;
        let draft = Self::acquire(dir).map_err(reason)?.ok_or("The new draft is already in use.")?;
        let metadata = serde_json::to_vec(origin).map_err(reason)?;
        crate::sys::atomic::atomic_write(&draft.dir.join("origin.json"), &metadata).map_err(reason)?;
        Ok(draft)
    }

    fn contents(&self) -> PathBuf {
        self.dir.join("artwork.cameo")
    }

    fn available(&self) -> bool {
        !crate::sys::exists(&self.dir.join("retired")) && crate::sys::is_file(&self.contents())
    }

    fn origin(&self) -> Result<Origin, String> {
        let bytes = fs::read(self.dir.join("origin.json")).map_err(reason)?;
        serde_json::from_slice(&bytes).map_err(reason)
    }

    fn retire(&self) -> Result<(), String> {
        // A queued write may still finish. A durable marker hides the draft
        // even if the process exits before the writer makes its final cleanup.
        crate::sys::atomic::atomic_write(&self.dir.join("retired"), b"").map_err(reason)?;
        self.retired.store(true, Ordering::Release);
        Ok(())
    }
}

impl Drop for Draft {
    fn drop(&mut self) {
        if !self.retired.load(Ordering::Acquire) {
            return;
        }
        // Keep the marker if removing the contents fails.
        let gone = match fs::remove_file(self.contents()) {
            Ok(()) => true,
            Err(error) => error.kind() == io::ErrorKind::NotFound,
        };
        if gone {
            let _ = fs::remove_file(self.dir.join("origin.json"));
            let _ = fs::remove_file(self.dir.join("retired"));
            drop(self.lock.take());
            let _ = fs::remove_file(self.dir.join("owner.lock"));
            let _ = fs::remove_dir(&self.dir);
        }
    }
}

fn reason(error: impl std::fmt::Display) -> String {
    error.to_string()
}

fn draft_key(key: &str) -> bool {
    key.len() == 32 && key.bytes().all(|byte| byte.is_ascii_hexdigit())
}

#[derive(Clone)]
struct Candidate {
    key: String,
    origin: Origin,
    time: SystemTime,
}

fn candidates(root: &Path) -> Result<Vec<Candidate>, String> {
    let mut result = vec![];
    let entries = match fs::read_dir(root) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(result),
        Err(error) => return Err(reason(error)),
    };
    for entry in entries.flatten() {
        let key = entry.file_name().to_string_lossy().into_owned();
        if !draft_key(&key) || !entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            continue;
        }
        let Ok(Some(draft)) = Draft::acquire(entry.path()) else { continue };
        if crate::sys::exists(&draft.dir.join("retired")) {
            // A process interrupted after committing the discard may
            // leave its retired data. No live writer holds this lease.
            draft.retired.store(true, Ordering::Release);
            continue;
        }
        if !draft.available() { continue; }
        if let (Ok(origin), Ok(time)) = (draft.origin(), fs::metadata(&draft.contents()).and_then(|meta| meta.modified())) {
            result.push(Candidate { key, origin, time });
        }
    }
    result.sort_by(|a, b| b.time.cmp(&a.time).then_with(|| a.key.cmp(&b.key)));
    Ok(result)
}

pub(super) struct Snapshot(pub Doc, pub Paper, pub RegMarks, pub bool);

impl Snapshot {
    fn capture(s: &Studio) -> Self {
        Self(s.doc.scratch(), s.paper, s.marks, s.print_cut_lines)
    }

    fn same(&self, s: &Studio) -> bool {
        self.0.shapes == s.doc.shapes && self.0.live_layers() == s.doc.live_layers()
            && self.0.mat_photo == s.doc.mat_photo && self.0.laser == s.doc.laser
            && self.1 == s.paper && self.2 == s.marks && self.3 == s.print_cut_lines
    }
}

pub(super) struct Active {
    draft: Arc<Draft>,
    written: Option<Snapshot>,
    worker: Option<JoinHandle<Result<Snapshot, String>>>,
    next_write: Instant,
}

impl Active {
    fn new(draft: Draft, written: Option<Snapshot>) -> Self {
        Self { draft: Arc::new(draft), written, worker: None, next_write: Instant::now() }
    }

    pub(super) fn retire(&self) -> Result<(), String> {
        self.draft.retire()
    }
}

#[derive(Clone, Deserialize, Serialize)]
struct Recent {
    #[cfg(not(target_arch = "wasm32"))]
    path: std::ffi::OsString,
    // serde has no OsString for a page.
    #[cfg(target_arch = "wasm32")]
    path: String,
    saved: Option<SystemTime>,
}

fn read_recent(path: &Path) -> Result<Vec<Recent>, String> {
    match fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(reason),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(vec![]),
        Err(error) => Err(reason(error)),
    }
}

#[derive(Default)]
pub(super) struct Recovery {
    root: Option<PathBuf>,
    /// The shown design's draft. It changes places with its tab.
    pub(super) active: Option<Active>,
    offered: Vec<Candidate>,
    /// Interrupted drafts the Start page tells about: how many, and the
    /// newest one's name.
    found: Option<(usize, String)>,
    request: Option<bool>,
}

impl Recovery {
    pub fn at(root: PathBuf) -> Self {
        Self { root: Some(root), ..Self::default() }
    }

    pub fn showing(&self) -> bool {
        !self.offered.is_empty() || self.request.is_some()
    }

    pub fn retire(&mut self) -> Result<(), String> {
        if let Some(active) = &self.active {
            active.draft.retire()?;
        }
        self.active = None;
        Ok(())
    }

    pub fn record(&self, path: &Path, saved: Option<SystemTime>) -> Result<(), String> {
        let path = crate::sys::absolute(path).map_err(reason)?.into_os_string();
        #[cfg(target_arch = "wasm32")]
        let path = path.to_string_lossy().into_owned();
        self.edit_recent(|recent| {
            recent.retain(|entry| entry.path != path);
            recent.insert(0, Recent { path, saved });
            recent.truncate(RECENT);
        })
    }

    /// Take a project off the list. The file itself stays.
    pub fn forget(&self, path: &Path) -> Result<(), String> {
        self.edit_recent(|recent| recent.retain(|entry| Path::new(&entry.path) != path))
    }

    pub fn recent_files(&self) -> Result<Vec<(PathBuf, Option<SystemTime>)>, String> {
        let Some(root) = &self.root else { return Ok(vec![]) };
        Ok(read_recent(&root.join("recent.json"))?.into_iter().map(|entry| (entry.path.into(), entry.saved)).collect())
    }

    pub fn found(&self) -> Option<(usize, String)> {
        self.found.clone()
    }

    fn look_for_drafts(&mut self) {
        self.found = self.root.as_ref().and_then(|root| candidates(&root.join("drafts")).ok())
            .and_then(|list| Some((list.len(), list.first()?.origin.name.clone())));
    }

    /// Every window edits the one list, so each change reads it again.
    fn edit_recent(&self, edit: impl FnOnce(&mut Vec<Recent>)) -> Result<(), String> {
        let Some(root) = &self.root else { return Ok(()) };
        fs::create_dir_all(root).map_err(reason)?;
        let lock = File::options().read(true).write(true).create(true).truncate(false)
            .open(root.join("recent.lock")).map_err(reason)?;
        lock.lock().map_err(reason)?;
        let index = root.join("recent.json");
        let mut recent = read_recent(&index)?;
        edit(&mut recent);
        let bytes = serde_json::to_vec(&recent).map_err(reason)?;
        crate::sys::atomic::atomic_write(&index, &bytes).map_err(reason)
    }

    pub(super) fn check(&self, key: &str) -> Result<(), String> {
        let draft = self.load(key)?;
        draft.origin()?;
        project::read(&draft.contents()).map(|_| ())
    }

    fn load(&self, key: &str) -> Result<Draft, String> {
        let root = self.root.as_ref().ok_or("Local drafts are unavailable.")?;
        if !draft_key(key) {
            return Err("Invalid draft reference.".into());
        }
        let dir = root.join("drafts").join(key);
        if !fs::symlink_metadata(&dir).is_ok_and(|meta| meta.is_dir()) {
            return Err("That draft is no longer available.".into());
        }
        let draft = Draft::acquire(dir).map_err(reason)?.ok_or("That draft is open in another window.")?;
        if !draft.available() {
            return Err("That draft is no longer available.".into());
        }
        Ok(draft)
    }
}

impl Studio {
    pub(super) fn init_recovery(&mut self) {
        if let Some(root) = crate::sys::data_dir() {
            self.recovery = Recovery::at(root.join("Cameo Craft"));
            self.recovery.request = Some(true);
        }
    }

    pub(super) fn offer_drafts_for_ui(&mut self) {
        self.recovery.request = Some(false);
    }

    pub(super) fn autosave(&mut self, ctx: &egui::Context) {
        let Some(root) = &self.recovery.root else { return };
        if self.files.close { return; }
        if !self.modified() {
            if let Err(error) = self.recovery.retire() {
                self.note = format!("Couldn’t clear the draft. {error}");
            }
            return;
        }
        if self.recovery.active.is_none() {
            let origin = self.draft_origin();
            match Draft::create(&root.join("drafts"), &origin) {
                Ok(draft) => self.recovery.active = Some(Active::new(draft, None)),
                Err(error) => {
                    self.note = format!("Couldn’t start a local draft. {error}");
                    return;
                }
            }
        }
        let mut active = self.recovery.active.take().expect("dirty document owns a draft");
        if let Some(worker) = active.worker.take() {
            if worker.is_finished() {
                match worker.join() {
                    Ok(Ok(snapshot)) => active.written = Some(snapshot),
                    Ok(Err(error)) => self.note = format!("Couldn’t update the local draft. {error}"),
                    Err(_) => self.note = "The local draft could not be updated.".into(),
                }
            } else {
                active.worker = Some(worker);
            }
        }
        if active.worker.is_none() && !active.written.as_ref().is_some_and(|snapshot| snapshot.same(self)) {
            let now = Instant::now();
            if now >= active.next_write {
                let snapshot = Snapshot::capture(self);
                let draft = active.draft.clone();
                let wake = ctx.clone();
                active.next_write = now + INTERVAL;
                match thread::Builder::new().name("project-draft".into()).spawn(move || {
                    let result = project::write_checked(&draft.contents(), &snapshot.0, snapshot.1, snapshot.2, snapshot.3, None);
                    wake.request_repaint();
                    result.map(|_| snapshot)
                }) {
                    Ok(worker) => active.worker = Some(worker),
                    Err(error) => self.note = format!("Couldn’t start writing the local draft. {error}"),
                }
            }
            ctx.request_repaint_after(INTERVAL);
        }
        if active.worker.is_some() {
            ctx.request_repaint_after(Duration::from_millis(250));
        }
        self.recovery.active = Some(active);
    }

    /// Everything in the shown design is saved or in its draft on disk.
    pub(super) fn draft_settled(&self) -> bool {
        match &self.recovery.active {
            Some(active) => active.worker.is_none() && active.written.as_ref().is_some_and(|snapshot| snapshot.same(self)),
            None => !self.modified(),
        }
    }

    fn offer_drafts(&mut self, ui: &Ui, startup: bool) {
        let Some(root) = &self.recovery.root else { return };
        let list = match candidates(&root.join("drafts")) {
            Ok(list) => list,
            Err(error) => {
                self.note = format!("Couldn’t list recovery drafts. {error}");
                return;
            }
        };
        let age = |time: SystemTime| crate::sys::now().duration_since(time).unwrap_or_default();
        let env = Env::of(ui);
        let documents = list.iter().map(|item| {
            let saved = item.origin.saved.map_or_else(|| "Never saved.".to_owned(), |time| {
                format!("Last saved {}.", env.relative_age(age(time).as_secs(), AgeStyle::Long))
            });
            RecoveredDocument::new(item.key.clone(), item.origin.name.clone(), age(item.time))
                .note(format!("{saved} {}. Recover opens an unsaved copy.", crate::experimental::DRAFTS.title()))
        });
        if let Some(dialog) = RecoveryDialog::sessions(documents) {
            self.recovery.offered = list;
            self.dialogs_host.open(dialog);
            ui.ctx().request_repaint();
        } else if !startup {
            self.note = "No interrupted drafts to recover.".into();
        }
    }

    pub(super) fn recovery_ui(&mut self, ui: &mut Ui) {
        if let Some(startup) = self.recovery.request.take() {
            // The Start page has room to say it without stopping anyone.
            if startup && self.tabs.start { self.recovery.look_for_drafts(); } else { self.offer_drafts(ui, startup); }
        }
        if let Some(result) = self.dialogs_host.take::<RecoveryDialog>() {
            let list = std::mem::take(&mut self.recovery.offered);
            if let DialogResult::Ok(choice) = result && let Some(item) = list.get(choice.document) {
                match choice.answer {
                    RecoveryAnswer::Recover => self.request_recovery(item.key.clone()),
                    RecoveryAnswer::Discard => {
                        match self.recovery.load(&item.key).and_then(|draft| draft.retire()) {
                            Ok(()) => self.offer_drafts(ui, true),
                            Err(error) => self.note = error,
                        }
                    }
                    _ => {}
                }
            }
            self.recovery.look_for_drafts();
        }
    }

    pub(super) fn restore_draft(&mut self, key: &str) -> Result<(), String> {
        let draft = self.recovery.load(key)?;
        let origin = draft.origin()?;
        let data = project::read(&draft.contents())?;
        self.recovery.retire()?;
        self.accept_recovered(data, origin);
        self.recovery.active = Some(Active::new(draft, Some(Snapshot::capture(self))));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Ask, Conn, Job, chrome::Action, cut_plan::Confirmation, doc::{Kind, Shape}};

    fn design(kind: Kind) -> Doc {
        let mut doc = Doc::default();
        let id = doc.next_id();
        doc.add(Shape::drawn(id, kind, 20., 30., 15., 25.));
        doc
    }

    fn window(root: &Path) -> Studio {
        let mut studio = Studio::new();
        studio.recovery = Recovery::at(root.to_owned());
        studio
    }

    fn flush(studio: &mut Studio) {
        studio.autosave(&egui::Context::default());
        let active = studio.recovery.active.as_mut().unwrap();
        active.written = Some(active.worker.take().unwrap().join().unwrap().unwrap());
    }

    #[test]
    fn photo_only_changes_refresh_the_draft_and_keep_recovered_output_locked() {
        use crate::mat_photo::{OUTPUT_LOCK, Reference};
        use crate::trace::Picture;

        let temp = tempfile::tempdir().unwrap();
        let mut studio = window(temp.path());
        studio.doc = design(Kind::Rect);
        flush(&mut studio);

        studio.doc.mat_photo = Some(Reference {
            name: "Mat".into(),
            picture: Picture(Arc::new(craft::trace::Raster::from_fn(64, 64, |_, _| [120, 150, 170, 255]))),
            calibration: None,
        });
        studio.recovery.active.as_mut().unwrap().next_write = Instant::now();
        flush(&mut studio);
        drop(studio);

        let mut studio = window(temp.path());
        let drafts = candidates(&temp.path().join("drafts")).unwrap();
        studio.request_recovery(drafts[0].key.clone());
        assert_eq!(studio.doc.mat_photo.as_ref().unwrap().name, "Mat");
        assert_eq!(studio.blocked(Job::Design).as_deref(), Some(OUTPUT_LOCK));
        let snapshot = Snapshot::capture(&studio);
        assert!(snapshot.same(&studio));
        studio.doc.mat_photo = None;
        assert!(!snapshot.same(&studio));
    }

    #[test]
    fn laser_only_edits_refresh_the_draft_and_recover_offline() {
        use crate::laser_setup::example;
        use cameo_laser::Mode;
        let temp = tempfile::tempdir().unwrap();
        let mut studio = window(temp.path());
        studio.doc = design(Kind::Rect);
        flush(&mut studio);
        studio.doc.checkpoint();
        studio.doc.laser.ops.push(example(4, Mode::Score, vec![1]));
        studio.recovery.active.as_mut().unwrap().next_write = Instant::now();
        flush(&mut studio);
        drop(studio);

        let mut studio = window(temp.path());
        let drafts = candidates(&temp.path().join("drafts")).unwrap();
        studio.laser.active = true;
        studio.request_recovery(drafts[0].key.clone());
        assert_eq!(studio.doc.laser.ops, [example(4, Mode::Score, vec![1])]);
        assert!(studio.modified() && !studio.laser.active && !studio.auto_connect);
        let snapshot = Snapshot::capture(&studio);
        assert!(snapshot.same(&studio));
        studio.doc.laser.ops[0].passes += 1;
        assert!(!snapshot.same(&studio));
    }

    #[test]
    fn two_interrupted_windows_restore_distinct_unsaved_designs_offline() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let paths = [root.join("One.cameo"), root.join("Two.cameo")];
        for path in &paths {
            project::write(path, &design(Kind::Rect), Paper::default(), RegMarks::default(), false).unwrap();
        }
        let original = paths.each_ref().map(|path| fs::read(path).unwrap());
        let mut a = window(root);
        let mut b = window(root);
        a.open_project(paths[0].clone());
        b.open_project(paths[1].clone());
        for (studio, dx) in [(&mut a, 15.), (&mut b, 33.)] {
            studio.doc.select_all();
            studio.doc.nudge((dx, 0.));
            flush(studio);
        }
        assert!(candidates(&root.join("drafts")).unwrap().is_empty(), "live drafts are leased");
        drop((a, b));
        let mut list = candidates(&root.join("drafts")).unwrap();
        list.sort_by_key(|candidate| candidate.origin.name.clone());
        assert_eq!(list.len(), 2);
        assert!(list.iter().all(|item| item.origin.saved.is_some()));

        let mut a = window(root);
        let mut b = window(root);
        let (link, mut commands, _) = crate::machine::test_link();
        a.machine_mut().link = Some(link);
        a.machine_mut().conn = Conn::On { model: "CAMEO 5 ALPHA".into(), holders: vec![2] };
        a.confirm = Some(Confirmation::capture(&a, Job::Design));
        a.auto_connect = true;
        a.open_args.push(paths[1].clone());
        a.command = "send".into();
        a.request_recovery(list[0].key.clone());
        b.request_recovery(list[1].key.clone());
        assert_eq!(a.doc.shapes[0].x, 35.);
        assert_eq!(b.doc.shapes[0].x, 53.);
        assert_eq!(a.project_name(), "Recovered One.cameo");
        assert_eq!(b.project_name(), "Recovered Two.cameo");
        assert!(a.modified() && b.modified() && !a.agents.enabled());
        assert!(a.machine().link.is_none() && a.machine().conn == Conn::Off && a.confirm.is_none());
        assert!(!a.auto_connect && a.open_args.is_empty() && a.command.is_empty());
        assert!(commands.try_recv().is_err());
        assert!(candidates(&root.join("drafts")).unwrap().is_empty());
        a.run(Action::Save);
        assert_eq!(a.ask, Some(Ask::SaveProject));
        for (path, bytes) in paths.iter().zip(original) {
            assert_eq!(fs::read(path).unwrap(), bytes);
        }
    }

    #[test]
    fn discard_cannot_be_reversed_by_an_in_flight_write() {
        let temp = tempfile::tempdir().unwrap();
        let mut studio = window(temp.path());
        studio.doc = design(Kind::Ellipse);
        flush(&mut studio);
        let still_writing = studio.recovery.active.as_ref().unwrap().draft.clone();
        studio.run(Action::CloseTab);
        studio.answer_file_prompt(craft::ui::dialog::PromptChoice::Alternate);
        assert!(studio.doc.shapes.is_empty());
        let restarts = || candidates(&temp.path().join("drafts")).unwrap();
        // A worker that finishes after a discard cannot make its copy offered again.
        project::write(&still_writing.contents(), &design(Kind::Ellipse), Paper::default(), RegMarks::default(), false).unwrap();
        assert!(restarts().is_empty());
        let dir = still_writing.dir.clone();
        drop(still_writing);
        assert!(restarts().is_empty());
        assert!(!dir.exists());
    }

    #[test]
    fn recent_writes_from_two_windows_keep_both_projects_and_move_reopens_to_front() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().to_path_buf();
        let write = |name: &'static str| {
            let root = root.clone();
            thread::spawn(move || Recovery::at(root.clone()).record(&root.join(name), Some(SystemTime::now())).unwrap())
        };
        let a = write("One.cameo");
        let b = write("Two.cameo");
        a.join().unwrap();
        b.join().unwrap();
        Recovery::at(root.clone()).record(&root.join("One.cameo"), Some(SystemTime::now())).unwrap();
        let list = read_recent(&root.join("recent.json")).unwrap();
        assert_eq!(list.len(), 2);
        assert!(Path::new(&list[0].path).ends_with("One.cameo"));
        assert!(Path::new(&list[1].path).ends_with("Two.cameo"));
        let recovery = Recovery::at(root.clone());
        recovery.forget(&root.join("One.cameo")).unwrap();
        assert_eq!(recovery.recent_files().unwrap().into_iter().map(|(path, _)| path).collect::<Vec<_>>(), [root.join("Two.cameo")]);
    }
}

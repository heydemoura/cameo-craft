//! File actions for the one open design. Only a successful save can resume
//! an interrupted New, Open or Close. Cancelling a picker keeps the work.
use super::{Ask, Doc, Shape, Studio, Tool, View, paper::Paper, project, regmarks::RegMarks};
use craft::dialogs::Answer;
use craft::platform::watch::FileStamp;
use craft::ui::dialog::{PromptChoice, StandardPrompt};
use std::path::{Path, PathBuf};

enum Next {
    New,
    Open(PathBuf),
    Restore(String),
    Close,
}

#[derive(Default)]
struct Saved {
    shapes: Vec<Shape>,
    layers: crate::layers::Layers,
    laser: crate::laser_setup::LaserSetup,
    mat_photo: Option<crate::mat_photo::Reference>,
    paper: Paper,
    marks: RegMarks,
    print_cut_lines: bool,
}

#[derive(Default)]
pub(super) struct Files {
    path: Option<PathBuf>,
    stamp: Option<FileStamp>,
    saved: Saved,
    saved_time: Option<std::time::SystemTime>,
    recovered: Option<String>,
    pending: Option<Next>,
    after_save: Option<Next>,
    error: Option<String>,
    pub close: bool,
    #[cfg(target_os = "macos")]
    picker: Option<std::thread::JoinHandle<Answer>>,
    #[cfg(target_os = "macos")]
    laser_picker: bool,
}

pub(super) fn is_project(path: &Path) -> bool {
    path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case(project::EXT))
}

impl Studio {
    pub(super) fn project_name(&self) -> String {
        self.files.path.as_deref().and_then(Path::file_name)
            .map(|s| s.to_string_lossy().into_owned()).or_else(|| self.files.recovered.clone())
            .unwrap_or_else(|| self.windows.untitled())
    }

    pub(super) fn modified(&self) -> bool {
        // Selection, zoom and tool changes also bump Doc::revision but don't
        // change the file. Comparing the saved content handles undo as well.
        let saved = &self.files.saved;
        self.files.recovered.is_some() || self.paper != saved.paper || self.marks != saved.marks || self.print_cut_lines != saved.print_cut_lines
            || self.doc.shapes != saved.shapes || self.doc.live_layers() != saved.layers || self.doc.mat_photo != saved.mat_photo
            || self.doc.laser != saved.laser
    }

    fn remember(&mut self, path: PathBuf, stamp: FileStamp) {
        self.files.saved_time = std::fs::metadata(&path).and_then(|meta| meta.modified()).ok();
        self.files.recovered = None;
        self.files.path = Some(path);
        self.files.stamp = Some(stamp);
        self.files.saved = Saved {
            shapes: self.doc.shapes.clone(),
            layers: self.doc.live_layers(),
            laser: self.doc.laser.clone(),
            mat_photo: self.doc.mat_photo.clone(),
            paper: self.paper,
            marks: self.marks,
            print_cut_lines: self.print_cut_lines,
        };
    }

    pub(super) fn draft_origin(&self) -> crate::recovery::Origin {
        crate::recovery::Origin { name: self.project_name(), saved: self.files.saved_time }
    }

    pub(super) fn accept_recovered(
        &mut self, (doc, paper, marks, print_cut_lines): (Doc, Paper, RegMarks, bool),
        origin: crate::recovery::Origin,
    ) {
        self.doc = doc;
        self.paper = paper;
        self.marks = marks;
        self.print_cut_lines = print_cut_lines;
        self.files = Files { recovered: Some(format!("Recovered {}", origin.name)), saved_time: origin.saved, ..Files::default() };
        self.machines = Default::default();
        self.auto_connect = false;
        self.open_args.clear();
        self.checked_setup = false;
        self.progress = None;
        self.paused = false;
        self.note = "Draft restored. Save the recovered copy as a project.".into();
    }

    pub(super) fn file_busy(&self) -> bool {
        #[cfg(target_os = "macos")]
        if self.files.picker.is_some() { return true; }
        self.ask.is_some() || self.dialogs.as_ref().is_some_and(|d| d.is_open() || d.queued() > 0)
    }

    pub(super) fn file_prompt_pending(&self) -> bool {
        self.files.pending.is_some() || self.files.error.is_some()
    }

    pub(super) fn file_prompt(&self) -> Option<StandardPrompt> {
        if let Some(error) = &self.files.error {
            return Some(StandardPrompt::custom(error.clone()).title("Cameo Craft").button(PromptChoice::Proceed, "OK"));
        }
        let action = match self.files.pending.as_ref()? {
            Next::New => "starting a new design",
            Next::Open(_) | Next::Restore(_) => "opening another design",
            Next::Close => "closing",
        };
        Some(StandardPrompt::custom(format!("Save changes to “{}” before {action}?", self.project_name()))
            .title("Unsaved changes")
            .paragraph("If you don’t save, your changes will be lost.")
            .button(PromptChoice::Cancel, "Cancel")
            .button(PromptChoice::Alternate, "Don’t Save")
            .button(PromptChoice::Proceed, "Save"))
    }

    pub(super) fn answer_file_prompt(&mut self, choice: PromptChoice) {
        if self.files.error.take().is_some() { return; }
        let Some(next) = self.files.pending.take() else { return };
        match choice {
            PromptChoice::Proceed => {
                self.files.after_save = Some(next);
                self.save_project(false);
            }
            PromptChoice::Alternate => self.replace(next),
            _ => {}
        }
    }

    pub(super) fn allow_close(&mut self) -> bool {
        if self.files.close { return true; }
        if self.file_busy() || self.prompt_pending() || self.recovery.showing() { return false; }
        if self.cutting || self.laser.busy() {
            self.note = "Wait for the machine to finish or stop it before closing.".into();
            return false;
        }
        if self.modified() {
            self.files.pending = Some(Next::Close);
            return false;
        }
        self.retire_draft()
    }

    pub(super) fn new_project(&mut self) {
        self.request_replace(Next::New);
    }

    pub(super) fn open_project(&mut self, path: PathBuf) {
        self.request_replace(Next::Open(path));
    }

    pub(super) fn request_recovery(&mut self, key: String) {
        self.request_replace(Next::Restore(key));
    }

    fn request_replace(&mut self, next: Next) {
        if self.preview || self.cutting || self.file_busy() || self.prompt_pending() || self.recovery.showing() { return; }
        if self.modified() {
            self.files.pending = Some(next);
        } else {
            self.replace(next);
        }
    }

    fn retire_draft(&mut self) -> bool {
        match self.recovery.retire() {
            Ok(()) => true,
            Err(error) => {
                self.files.error = Some(format!("Couldn’t retire the local draft. {error}"));
                false
            }
        }
    }

    fn record_recent(&mut self) {
        if let Some(path) = &self.files.path
            && let Err(error) = self.recovery.record(path, self.files.saved_time)
        {
            self.note.push_str(&format!(". Couldn’t update Open recent. {error}"));
        }
    }

    fn replace(&mut self, next: Next) {
        match next {
            Next::Close => {
                self.files.close = self.retire_draft();
                return;
            }
            Next::New => {
                if !self.retire_draft() { return; }
                self.doc = Doc::default();
                self.paper = Paper::default();
                self.marks = RegMarks::default();
                self.print_cut_lines = false;
                self.files = Files::default();
                self.note.clear();
            }
            Next::Open(path) => match project::read_stamped(&path) {
                Ok((data, stamp)) => {
                    if !self.retire_draft() { return; }
                    (self.doc, self.paper, self.marks, self.print_cut_lines) = data;
                    self.remember(path, stamp);
                    self.note = format!("Opened {}", self.project_name());
                    self.record_recent();
                }
                Err(e) => {
                    self.files.error = Some(format!("Couldn’t open {}. {e}", path.display()));
                    return;
                }
            },
            Next::Restore(key) => {
                if let Err(error) = self.restore_draft(&key) {
                    self.files.error = Some(format!("Couldn’t restore the local draft. {error}"));
                    return;
                }
            }
        }
        // Sharing is limited to the design the user explicitly enabled.
        self.agents = Default::default();
        // Reset state tied to shape IDs, while keeping the clipboard, docks,
        // theme, machine connection and material settings.
        self.view = View::default();
        self.text_paths = Default::default();
        self.batch = Default::default();
        self.mat_photo = Default::default();
        self.laser = Default::default();
        self.cancel_edit_preview();
        self.other_view = View::for_cutting();
        self.show_artwork = true;
        self.cut_filter = Default::default();
        self.marks_in_inches = self.paper.inches();
        self.tool = Tool::Select;
        self.command.clear();
        self.page = Default::default();
        self.reveal = Some(super::Panel::PageSetup);
        self.expanded.clear();
        self.rep = Default::default();
        self.rep_key = None;
        self.rep_ghosts.clear();
        self.rep_added = 0;
        self.padding_gesture = None;
        self.bleed_gesture = None;
        self.trace_request = None;
        self.svg_import = None;
        self.trace_refocus = None;
        self.review = Default::default();
        self.colour_merge = Default::default();
        self.scale_readings = [None; 2];
        self.mark_read = None;
        self.confirm = None;
        self.highlighted_pass = None;
        self.machines.clear_mirror();
        self.materials.reset_panel();
    }

    pub(super) fn save_project(&mut self, save_as: bool) {
        if self.cutting || self.laser.busy() || self.file_busy() { return; }
        if !save_as && let Some((path, stamp)) = self.files.path.clone().zip(self.files.stamp) {
            self.write_project(path, Some(stamp));
        } else {
            self.ask = Some(Ask::SaveProject);
        }
    }

    pub(super) fn save_name(&self) -> String {
        let mut name = PathBuf::from(self.project_name());
        if !is_project(&name) {
            name.add_extension(project::EXT);
        }
        name.to_string_lossy().into_owned()
    }

    pub(super) fn save_answer(&mut self, answer: Answer) {
        match answer {
            Answer::Saved { path, .. } => return self.write_project(path, None),
            Answer::Paths(paths) if !paths.is_empty() => return self.write_project(paths[0].clone(), None),
            Answer::Unavailable(e) => self.files.error = Some(format!("Couldn’t open the save dialog. {e}")),
            _ => {}
        }
        self.files.after_save = None;
    }

    fn write_project(&mut self, mut path: PathBuf, expected: Option<FileStamp>) {
        let next = self.files.after_save.take();
        if !is_project(&path) {
            path.add_extension(project::EXT);
            // The picker only confirmed the exact path the user chose.
            if path.exists() {
                self.files.error = Some(format!("{} already exists. Choose that file explicitly to replace it.", path.display()));
                return;
            }
        }
        match project::write_checked(&path, &self.doc, self.paper, self.marks, self.print_cut_lines, expected) {
            Ok(stamp) => {
                self.remember(path, stamp);
                self.note = format!("Saved {}", self.project_name());
                self.record_recent();
                if !self.retire_draft() { return; }
                if let Some(next) = next { self.replace(next); }
            }
            Err(e) => self.files.error = Some(format!("Couldn’t save {}. {e}", path.display())),
        }
    }

    // The pinned Craft Save sheet requires a parent NSWindow, which ShellApp
    // doesn't expose. Use the same AppKit helper as PDF export on macOS.
    #[cfg(target_os = "macos")]
    pub(super) fn mac_save_picker(&mut self, ctx: &craft::egui::Context) {
        if matches!(self.ask, Some(Ask::SaveProject | Ask::SaveLaser)) {
            let laser = self.ask == Some(Ask::SaveLaser);
            self.files.laser_picker = laser;
            self.ask = None;
            let (name, ext, title) = if laser {
                ("FALCON.gcode".to_string(), "gcode", "Export laser job")
            } else {
                (self.save_name(), project::EXT, "Save Cameo Craft project")
            };
            self.files.picker = Some(std::thread::spawn(move || {
                let script = r#"
                    const panel = $.NSSavePanel.savePanel
                    panel.title = argv[2]
                    panel.nameFieldStringValue = argv[0]
                    panel.allowedFileTypes = [argv[1]]
                    panel.canCreateDirectories = true
                    if (Number(panel.runModal) !== 1) return ''
                    return ObjC.unwrap(panel.URL.path)
                "#;
                match crate::printing::mac_dialog(&[], script, &[name, ext.to_string(), title.to_string()]) {
                    Ok(s) if s.is_empty() => Answer::Cancelled,
                    Ok(s) => Answer::Saved { path: s.into(), filter: None },
                    Err(e) => Answer::Unavailable(e),
                }
            }));
        }
        if let Some(job) = &self.files.picker {
            if job.is_finished() {
                let reply = self.files.picker.take().unwrap().join().unwrap_or_else(|_| Answer::Unavailable("Save dialog stopped.".into()));
                if std::mem::take(&mut self.files.laser_picker) {
                    crate::laser::export::answer(self,reply);
                } else {
                    self.save_answer(reply);
                }
            } else {
                ctx.request_repaint_after(std::time::Duration::from_millis(100));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Kind, chrome::Action};
    use craft::ui::runtime::commands::EditCommands;

    fn design() -> Studio {
        let mut s = Studio::new();
        let id = s.doc.next_id();
        s.doc.add(Shape::drawn(id, Kind::Ellipse, 10., 20., 30., 40.));
        s
    }

    #[test]
    fn replacing_a_design_resets_the_session_colour_filter() {
        use crate::doc::{Channel, CutFilter};
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Sheet.cameo");
        let mut s = design();
        project::write(&path, &s.doc, s.paper, s.marks, false).unwrap();
        s.cut_filter = CutFilter::One(Channel::Line, None);
        s.replace(Next::Open(path));
        assert_eq!(s.cut_filter, CutFilter::All);
        s.cut_filter = CutFilter::One(Channel::Fill, None);
        assert!(!s.modified());
        s.replace(Next::New);
        assert_eq!(s.cut_filter, CutFilter::All);
    }

    #[test]
    fn layer_edits_participate_in_dirty_state_and_survive_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Layer.cameo");
        let mut s = design();
        s.write_project(path.clone(), None);
        let layer = crate::layers::Layer { name: Some("Border".into()), hidden: true, locked: true };
        s.doc.set_layer(1, layer.clone());
        assert!(s.modified());
        s.doc.undo();
        assert!(!s.modified());
        s.doc.redo();
        s.run(Action::Save);
        assert!(!s.modified());
        s.replace(Next::Open(path));
        assert_eq!(s.doc.layers.get(&1), Some(&layer));
        assert!(!s.modified());
    }

    #[test]
    fn laser_only_changes_are_dirty_and_reopen_without_the_previous_session() {
        use crate::laser_setup::example;
        use cameo_laser::Mode;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Key tag.cameo");
        let mut s = design();
        s.write_project(path.clone(), None);
        assert!(!s.modified());
        s.doc.checkpoint();
        s.doc.laser.ops.push(example(3, Mode::Score, vec![1]));
        assert!(s.modified());
        s.doc.undo();
        assert!(!s.modified());
        s.doc.redo();
        s.run(Action::Save);
        assert!(!s.modified());
        s.laser.active = true;
        s.replace(Next::Open(path));
        assert_eq!(s.doc.laser.ops, [example(3, Mode::Score, vec![1])]);
        assert!(!s.laser.active && !s.modified());
        s.replace(Next::New);
        assert!(s.doc.laser.ops.is_empty());
    }

    #[test]
    fn new_waits_for_a_successful_save_and_keeps_the_clipboard() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Flowers");
        let mut s = design();
        s.clip(EditCommands::Copy);
        s.marks.enabled = true;
        s.run(Action::New);
        assert!(s.file_prompt_pending());
        s.answer_file_prompt(PromptChoice::Proceed);
        assert_eq!(s.ask.take(), Some(Ask::SaveProject));
        s.save_answer(Answer::Cancelled);
        assert_eq!(s.doc.shapes.len(), 1);
        assert!(s.modified() && !s.file_prompt_pending());

        s.run(Action::New);
        s.answer_file_prompt(PromptChoice::Proceed);
        assert_eq!(s.ask.take(), Some(Ask::SaveProject));
        s.save_answer(Answer::Saved { path: path.clone(), filter: None });
        assert!(!s.modified() && s.doc.shapes.is_empty() && !s.marks.enabled);
        assert!(!s.doc.can_undo());
        s.clip(EditCommands::Paste);
        assert_eq!(s.doc.shapes.len(), 1);
        let file = path.with_extension(project::EXT);
        s.open_any(file.clone());
        assert!(s.file_prompt_pending());
        s.answer_file_prompt(PromptChoice::Alternate);
        assert_eq!(s.files.path, Some(file.clone()));
        assert!(!s.modified() && s.marks.enabled);
        s.doc.select_all();
        assert!(!s.modified());
        s.doc.delete_selected();
        assert!(s.modified());
        s.doc.undo();
        assert!(!s.modified());
        s.print_cut_lines = true;
        assert!(s.modified());
        s.run(Action::Save);
        assert!(s.ask.is_none() && !s.modified());
        assert!(project::read(&file).unwrap().3);
        s.run(Action::SaveAs);
        assert_eq!(s.ask.take(), Some(Ask::SaveProject));
        s.save_answer(Answer::Cancelled);
        assert_eq!(s.files.path, Some(file));
    }

    #[test]
    fn failed_save_and_failed_open_leave_the_current_design_intact() {
        let dir = tempfile::tempdir().unwrap();
        let bad = dir.path().join("Existing.cameo");
        std::fs::write(&bad, b"keep this").unwrap();
        let mut s = design();
        for path in [bad.with_extension(""), dir.path().join("Existing.cameo").join("file.cameo")] {
            s.run(Action::New);
            s.answer_file_prompt(PromptChoice::Proceed);
            assert_eq!(s.ask.take(), Some(Ask::SaveProject));
            s.save_answer(Answer::Paths(vec![path]));
            assert!(s.files.error.is_some());
            s.answer_file_prompt(PromptChoice::Proceed);
            assert!(s.files.after_save.is_none() && s.modified());
            assert_eq!(s.doc.shapes.len(), 1);
        }
        assert_eq!(std::fs::read(&bad).unwrap(), b"keep this");
        s.open_any(bad);
        s.answer_file_prompt(PromptChoice::Alternate);
        assert!(s.files.error.is_some() && s.files.path.is_none());
        assert_eq!(s.doc.shapes.len(), 1);
    }

    #[test]
    fn a_stale_window_keeps_both_designs_on_save_and_save_before_close() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("Shared.cameo");
        let copy = dir.path().join("Copy.cameo");
        let mut first = design();
        first.save_answer(Answer::Paths(vec![file.clone()]));
        let mut second = Studio::new();
        second.open_project(file.clone());
        assert_eq!(second.doc.shapes, first.doc.shapes);

        first.doc.duplicate_selected();
        first.run(Action::Save);
        assert_eq!(first.doc.shapes.len(), 2);
        assert!(!first.modified());
        let saved = std::fs::read(&file).unwrap();
        second.marks.enabled = true;
        second.run(Action::Save);
        assert!(second.files.error.as_deref().unwrap().contains("Save As"));
        second.answer_file_prompt(PromptChoice::Proceed);
        assert!(!second.allow_close());
        second.answer_file_prompt(PromptChoice::Proceed);
        assert!(second.files.error.is_some() && !second.files.close && second.files.after_save.is_none());
        assert!(second.modified() && second.marks.enabled && second.doc.shapes.len() == 1);
        assert_eq!(std::fs::read(&file).unwrap(), saved);

        second.answer_file_prompt(PromptChoice::Proceed);
        second.run(Action::SaveAs);
        assert_eq!(second.ask.take(), Some(Ask::SaveProject));
        second.save_answer(Answer::Paths(vec![copy.clone()]));
        assert!(!second.modified() && !second.files.close);
        assert!(project::read(&copy).unwrap().2.enabled);
        assert_eq!(std::fs::read(&file).unwrap(), saved);
    }

    #[test]
    fn a_missing_project_requires_an_explicit_destination() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("Moved.cameo");
        let mut s = design();
        s.save_answer(Answer::Paths(vec![file.clone()]));
        std::fs::remove_file(&file).unwrap();
        s.print_cut_lines = true;
        s.run(Action::Save);
        assert!(s.files.error.is_some() && s.modified() && !file.exists());
        s.answer_file_prompt(PromptChoice::Proceed);
        s.run(Action::SaveAs);
        assert_eq!(s.ask.take(), Some(Ask::SaveProject));
        s.save_answer(Answer::Paths(vec![file.clone()]));
        assert!(!s.modified() && project::read(&file).unwrap().3);
    }

    #[test]
    fn closing_respects_cancel_and_saves_changes_in_place() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("Saved.cameo");
        let mut s = design();
        assert!(!s.allow_close());
        s.answer_file_prompt(PromptChoice::Cancel);
        assert!(!s.files.close);
        s.run(Action::Save);
        assert_eq!(s.ask.take(), Some(Ask::SaveProject));
        s.save_answer(Answer::Paths(vec![file.clone()]));
        s.marks.enabled = true;
        assert!(!s.allow_close());
        s.answer_file_prompt(PromptChoice::Proceed);
        assert!(s.files.close && s.allow_close());
        assert!(project::read(&file).unwrap().2.enabled);
    }
}

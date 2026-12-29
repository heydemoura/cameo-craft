//! One window, several designs. The shown design lives in [`Studio`], where
//! every tool already looks for it. The others wait in a [`Session`] each and
//! trade places with it. Machines, materials, the clipboard and the panel
//! layout belong to the window, so they stay put.

use std::path::{Path, PathBuf};

use craft::egui;

use crate::{Doc, Studio, Tool, View, chrome::Action, regmarks::RegMarks, paper::Paper};

/// Everything that belongs to one design. The list drives the swap, so a new
/// per-design field of `Studio` only has to be named here.
macro_rules! session {
    ($($field:ident: $kind:ty = $new:expr,)*) => {
        pub(super) struct Session {
            $($field: $kind,)*
            draft: Option<crate::recovery::Active>,
            mirror: bool,
        }

        impl Session {
            fn new() -> Self {
                Self { $($field: $new,)* draft: None, mirror: false }
            }
        }

        impl Studio {
            fn trade(&mut self, other: &mut Session) {
                $(std::mem::swap(&mut self.$field, &mut other.$field);)*
                std::mem::swap(&mut self.recovery.active, &mut other.draft);
            }
        }
    };
}

session! {
    doc: Doc = Doc::default(),
    files: crate::files::Files = Default::default(),
    untitled: Option<crate::windows::Slot> = None,
    paper: Paper = Paper::default(),
    marks: RegMarks = RegMarks::default(),
    marks_in_inches: bool = false,
    print_cut_lines: bool = false,
    view: View = View::default(),
    other_view: View = View::for_cutting(),
    preview: bool = false,
    laser: crate::laser::State = Default::default(),
    show_artwork: bool = true,
    cut_filter: crate::doc::CutFilter = Default::default(),
    tool: Tool = Tool::Select,
    agents: crate::mcp::Agents = Default::default(),
    batch: crate::mat_batch::State = Default::default(),
    mat_photo: crate::mat_photo_ui::State = Default::default(),
    text_paths: crate::text_path_ui::State = Default::default(),
    review: crate::review::Review = Default::default(),
    reveal: Option<crate::Panel> = Some(crate::Panel::PageSetup),
    page: crate::inspector::Page = Default::default(),
    expanded: std::collections::HashSet<u64> = Default::default(),
    rep: crate::inspector::Replicate = Default::default(),
    rep_key: Option<(u64, crate::inspector::Replicate)> = None,
    rep_added: usize = 0,
    rep_ghosts: Vec<crate::doc::Contour> = vec![],
    edit_preview: Option<crate::edit_preview::Preview> = None,
    colour_merge: crate::merge_colours::Choice = Default::default(),
    scale_readings: [Option<f64>; 2] = [None; 2],
    trace_request: Option<crate::TraceSource> = None,
    trace_pick: Option<u64> = None,
    trace_refocus: Option<u64> = None,
    trace_gesture: Option<craft::behavior::GestureId> = None,
    padding_gesture: Option<craft::behavior::GestureId> = None,
    bleed_gesture: Option<craft::behavior::GestureId> = None,
    curve_gesture: Option<craft::behavior::GestureId> = None,
    svg_import: Option<crate::svg_io::PendingImport> = None,
    sheet_problem: Option<String> = None,
    confirm: Option<crate::cut_plan::Confirmation> = None,
    highlighted_pass: Option<crate::cut_plan::Row> = None,
    mark_read: Option<crate::MarkRead> = None,
    command: String = String::new(),
    note: String = String::new(),
}

pub(super) type TabId = u64;

/// What the strip shows for a design that is waiting.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Face {
    pub name: String,
    pub path: Option<PathBuf>,
    pub modified: bool,
}

struct Tab {
    id: TabId,
    /// Not there while the design is the shown one.
    parked: Option<Box<Session>>,
    face: Face,
    /// The document revision whose draft is already on disk.
    settled: Option<u64>,
    /// "Don't Save" while the window closes. The draft stays until every
    /// design has an answer, so Cancel still loses nothing.
    discard: bool,
}

impl Tab {
    fn shown(id: TabId) -> Self {
        Self { id, parked: None, face: Face::default(), settled: None, discard: false }
    }
}

pub(super) struct Tabs {
    list: Vec<Tab>,
    shown: usize,
    next: TabId,
    /// The window has no design yet. The blank one behind the Start page is
    /// not on the strip until something is opened or drawn in it.
    pub empty: bool,
    /// The Start page covers the design.
    pub start: bool,
    /// What the window showed last frame, twice over: commands take their
    /// state one frame later than the page does.
    seen: [(TabId, bool); 2],
}

impl Default for Tabs {
    fn default() -> Self {
        Self { list: vec![Tab::shown(0)], shown: 0, next: 1, empty: false, start: false, seen: [(0, false); 2] }
    }
}

impl Tabs {
    pub fn shown_id(&self) -> TabId {
        self.list[self.shown].id
    }

    pub fn len(&self) -> usize {
        if self.empty { 0 } else { self.list.len() }
    }

    /// Whether the shown design or page is new to one of the last two frames.
    pub fn changed(&mut self) -> bool {
        let now = (self.shown_id(), self.start);
        let changed = self.seen != [now; 2];
        self.seen = [now, self.seen[0]];
        changed
    }

    fn position(&self, id: TabId) -> Option<usize> {
        self.list.iter().position(|tab| tab.id == id)
    }

    /// The Start page takes the keyboard's commands with it: only the ones
    /// that make sense without a design in view go through.
    pub(super) fn allows_on_start(&self, action: Action) -> bool {
        match action {
            Action::New | Action::NewWindow | Action::Open | Action::RecoverDrafts | Action::Start | Action::Import
            | Action::Experiments | Action::Updates | Action::About | Action::NextTab | Action::PreviousTab => true,
            Action::Save | Action::SaveAs | Action::Print | Action::CloseTab => !self.empty,
            _ => false,
        }
    }

    /// Move a tab before another one, or to the end.
    pub fn reorder(&mut self, id: TabId, before: Option<TabId>) {
        let (shown, Some(at)) = (self.shown_id(), self.position(id)) else { return };
        if before == Some(id) { return; }
        let tab = self.list.remove(at);
        let to = before.and_then(|id| self.position(id)).unwrap_or(self.list.len());
        self.list.insert(to, tab);
        self.shown = self.position(shown).unwrap_or(0);
    }
}

fn same_file(a: &Path, b: &Path) -> bool {
    let full = |path: &Path| path.canonicalize().or_else(|_| crate::sys::absolute(path)).unwrap_or_else(|_| path.to_owned());
    a == b || full(a) == full(b)
}

impl Studio {
    /// The strip, in order. The shown design is read live.
    pub(super) fn tab_faces(&self) -> Vec<(TabId, Face)> {
        if self.tabs.empty { return vec![]; }
        self.tabs.list.iter().map(|tab| (tab.id, if tab.parked.is_some() { tab.face.clone() } else { self.face() })).collect()
    }

    fn face(&self) -> Face {
        Face { name: self.short_name(), path: self.files.path().map(Path::to_owned), modified: self.modified() }
    }

    /// Whether the shown design may step aside. A running job, an open file
    /// dialog or an unanswered question belongs to it.
    fn can_step_aside(&mut self) -> bool {
        if self.cutting || self.laser.busy() {
            self.note = "Wait for the machine to finish or stop it before leaving this design.".into();
            return false;
        }
        !(self.file_busy() || self.prompt_pending() || self.recovery.showing() || self.files.close)
    }

    /// Settle what must not outlive the moment: an armed job, a half-made
    /// gesture, a live laser link.
    fn step_aside(&mut self) {
        self.cancel_edit_preview();
        self.view.cancel_gesture();
        self.view.guide_pick = None;
        self.view.ghosts.clear();
        self.rep_key = None;
        self.mat_photo.cancel();
        self.laser.disconnect();
        self.confirm = None;
        self.highlighted_pass = None;
        self.mark_read = None;
        self.checked_setup = false;
        self.progress = None;
        self.materials.reset_panel();
    }

    /// Put `next` on screen and return the design that was there.
    fn show_session(&mut self, mut next: Session) -> Session {
        self.step_aside();
        // Mirroring turns the design over, so it goes with the design even
        // though the cutter's panel is where it is set.
        let mirror = std::mem::replace(&mut next.mirror, self.machine().setup.mirror);
        let preview = self.preview;
        self.trade(&mut next);
        self.machines.clear_mirror();
        self.machine_mut().setup.mirror = mirror;
        // The two workspaces have a panel layout each, shared by every tab.
        if self.preview != preview {
            std::mem::swap(&mut self.dock, &mut self.other_dock);
        }
        next
    }

    fn show_at(&mut self, at: usize) {
        if at != self.tabs.shown {
            let Some(next) = self.tabs.list[at].parked.take() else { return };
            let face = self.face();
            let left = self.show_session(*next);
            let tab = &mut self.tabs.list[self.tabs.shown];
            tab.face = face;
            tab.settled = None;
            tab.parked = Some(Box::new(left));
            self.tabs.shown = at;
        }
        self.tabs.start = false;
    }

    /// Show another design. Refused while the shown one is busy.
    pub(super) fn show_tab(&mut self, id: TabId) {
        let Some(at) = self.tabs.position(id) else { return };
        if at == self.tabs.shown {
            self.tabs.start = false;
        } else if self.can_step_aside() {
            self.show_at(at);
        }
    }

    pub(super) fn step_tab(&mut self, forward: bool) {
        let count = self.tabs.len();
        if count == 0 { return; }
        let at = (self.tabs.shown + if forward { 1 } else { count - 1 }) % count;
        self.show_tab(self.tabs.list[at].id);
    }

    /// A blank design on screen: the unused one when there is one, or else a
    /// new tab beside the shown one. False when the shown design is busy.
    pub(super) fn blank_tab(&mut self, reuse: bool) -> bool {
        if !self.can_step_aside() { return false; }
        if self.tabs.empty || (reuse && self.untouched()) {
            // Reset it all the same: its view or tool may have been changed.
            let slot = self.untitled.take();
            drop(self.show_session(Session::new()));
            self.untitled = slot;
        } else {
            let id = self.tabs.next;
            self.tabs.next += 1;
            let face = self.face();
            let left = self.show_session(Session::new());
            let shown = self.tabs.shown;
            self.tabs.list[shown].face = face;
            self.tabs.list[shown].settled = None;
            self.tabs.list[shown].parked = Some(Box::new(left));
            self.tabs.list.insert(shown + 1, Tab::shown(id));
            self.tabs.shown = shown + 1;
        }
        if self.untitled.is_none() {
            self.untitled = self.windows.number();
        }
        self.tabs.empty = false;
        self.tabs.start = false;
        true
    }

    /// A new design nobody has touched, so opening a file may take its place.
    fn untouched(&self) -> bool {
        self.files.path().is_none() && !self.modified() && !self.doc.can_undo() && !self.doc.can_redo() && !self.agents.enabled()
    }

    pub(super) fn tab_with_file(&self, path: &Path) -> Option<TabId> {
        self.tabs.list.iter().find(|tab| {
            let open = if tab.parked.is_some() { tab.face.path.as_deref() } else { self.files.path() };
            open.is_some_and(|open| same_file(open, path))
        }).map(|tab| tab.id)
    }

    /// Take the shown design off the strip. The caller has settled its work.
    pub(super) fn drop_tab(&mut self) {
        if self.tabs.list.len() == 1 {
            drop(self.show_session(Session::new()));
            self.tabs.list[0] = Tab::shown(self.tabs.next);
            self.tabs.next += 1;
            self.untitled = self.windows.number();
            self.tabs.empty = true;
            self.tabs.start = true;
            return;
        }
        let gone = self.tabs.shown;
        // The neighbour that slides into the gap, as browsers do.
        let at = if gone + 1 < self.tabs.list.len() { gone + 1 } else { gone - 1 };
        let start = self.tabs.start;
        self.show_at(at);
        self.tabs.start = start;
        drop(self.tabs.list.remove(gone));
        if at > gone { self.tabs.shown -= 1; }
    }

    /// Close one design, asking about unsaved work with it in view.
    pub(super) fn close_tab(&mut self, id: TabId) {
        if self.tabs.empty { return; }
        let Some(at) = self.tabs.position(id) else { return };
        if !self.can_step_aside() { return; }
        let (start, back) = (self.tabs.start, self.tabs.shown_id());
        self.show_at(at);
        if self.modified() {
            self.files.ask_before_closing_tab();
            return;
        }
        if !self.retire_draft() { return; }
        self.drop_tab();
        if back != id && let Some(at) = self.tabs.position(back) {
            self.show_at(at);
        }
        self.tabs.start |= start;
    }

    /// The next design with unsaved work, shown and asked about. False when
    /// every design has an answer and the window may close.
    pub(super) fn ask_about_next_unsaved(&mut self) -> bool {
        // Ask about the shown design first, then the rest in order.
        let order = std::iter::once(self.tabs.shown).chain(0..self.tabs.list.len()).collect::<Vec<_>>();
        for at in order {
            let tab = &self.tabs.list[at];
            let modified = if tab.parked.is_some() { tab.face.modified } else { self.modified() };
            if modified && !tab.discard {
                self.show_at(at);
                return true;
            }
        }
        false
    }

    pub(super) fn discard_shown(&mut self) {
        let shown = self.tabs.shown;
        self.tabs.list[shown].discard = true;
    }

    pub(super) fn keep_everything(&mut self) {
        for tab in &mut self.tabs.list { tab.discard = false; }
    }

    /// Give up the drafts of all designs, once the window is really closing.
    pub(super) fn retire_all_drafts(&mut self) -> bool {
        if !self.retire_draft() { return false; }
        for at in 0..self.tabs.list.len() {
            let Some(session) = &mut self.tabs.list[at].parked else { continue };
            if let Some(draft) = session.draft.take() && let Err(error) = draft.retire() {
                self.files.report(format!("Couldn’t retire the local draft. {error}"));
                return false;
            }
        }
        true
    }

    /// Whether any open design has changes a save would keep.
    #[cfg(target_arch = "wasm32")]
    pub(super) fn any_unsaved(&self) -> bool {
        self.modified() || self.tabs.list.iter().any(|tab| tab.parked.is_some() && tab.face.modified)
    }

    /// Designs off screen still write their drafts and answer their agents.
    pub(super) fn tend_parked(&mut self, ctx: &egui::Context) {
        if self.files.close { return; }
        for at in 0..self.tabs.list.len() {
            let tab = &self.tabs.list[at];
            let Some(session) = &tab.parked else { continue };
            let revision = session.doc.revision;
            if !session.agents.enabled() && tab.settled == Some(revision) { continue; }
            let Some(mut session) = self.tabs.list[at].parked.take() else { continue };
            self.trade(&mut session);
            self.agent_events(ctx);
            self.autosave(ctx);
            let settled = self.draft_settled().then_some(self.doc.revision);
            // Reading the face compares the whole design, so only after a change.
            let face = (settled.is_none() || self.doc.revision != revision).then(|| self.face());
            self.trade(&mut session);
            let tab = &mut self.tabs.list[at];
            tab.parked = Some(session);
            tab.settled = settled;
            if let Some(face) = face { tab.face = face; }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Ask, Shape, doc::Kind, project};
    use craft::dialogs::Answer;
    use craft::ui::dialog::PromptChoice;
    use craft::ui::runtime::commands::EditCommands;

    fn draw(s: &mut Studio, kind: Kind) {
        let id = s.doc.next_id();
        s.doc.add(Shape::drawn(id, kind, 10., 20., 30., 40.));
    }

    fn names(s: &Studio) -> Vec<String> {
        s.tab_faces().into_iter().map(|(_, face)| face.name).collect()
    }

    fn save_as(s: &mut Studio, path: PathBuf) {
        s.run(Action::SaveAs);
        assert_eq!(s.ask.take(), Some(Ask::SaveProject));
        s.save_answer(Answer::Paths(vec![path]));
    }

    #[test]
    fn designs_keep_their_own_page_tool_undo_and_workspace() {
        let mut s = Studio::new();
        draw(&mut s, Kind::Star(5));
        s.paper = Paper::restore("Custom", (200., 100.), false).unwrap();
        let paper = s.paper;
        s.marks.enabled = true;
        s.view.zoom_by(2.0);
        let zoom = s.view.zoom();
        s.choose_tool(Tool::Rect);
        s.set_preview(true);
        s.machine_mut().setup.mirror = true;
        let first = s.tabs.shown_id();

        s.run(Action::New);
        assert_eq!(s.tabs.len(), 2);
        assert!(s.doc.shapes.is_empty() && !s.doc.can_undo() && !s.preview && !s.marks.enabled);
        assert!(!s.machine().setup.mirror, "mirroring stays with the design that asked for it");
        assert_eq!((s.paper, s.tool), (Paper::default(), Tool::Select));
        draw(&mut s, Kind::Ellipse);
        draw(&mut s, Kind::Ellipse);

        s.show_tab(first);
        assert!(s.preview && s.machine().setup.mirror && s.marks.enabled);
        assert_eq!((s.doc.shapes.len(), s.paper), (1, paper));
        s.set_preview(false);
        assert_eq!((s.view.zoom(), s.tool), (zoom, Tool::Rect));
        s.doc.undo();
        assert!(s.doc.shapes.is_empty());
        s.step_tab(true);
        assert_eq!(s.doc.shapes.len(), 2);
        s.step_tab(true);
        assert_eq!(s.tabs.shown_id(), first);
    }

    #[test]
    fn the_clipboard_and_the_machine_serve_every_design() {
        let mut s = Studio::new();
        draw(&mut s, Kind::Rect);
        s.clip(EditCommands::Copy);
        s.machine_mut().setup.force = 21.0;
        s.run(Action::New);
        s.clip(EditCommands::Paste);
        assert_eq!(s.doc.shapes.len(), 1);
        assert_eq!(s.machine().setup.force, 21.0);
    }

    #[test]
    fn a_project_opens_beside_the_others_and_only_once() {
        let dir = tempfile::tempdir().unwrap();
        let (a, b) = (dir.path().join("A.cameo"), dir.path().join("B.cameo"));
        for path in [&a, &b] {
            let mut doc = Doc::default();
            let id = doc.next_id();
            doc.add(Shape::drawn(id, Kind::Rect, 1., 2., 3., 4.));
            project::write(path, &doc, Paper::default(), RegMarks::default(), false).unwrap();
        }
        let mut s = Studio::new();
        s.open_project(a.clone());
        assert_eq!(names(&s), ["A"], "an untouched blank design gives up its place");
        s.open_project(b.clone());
        s.run(Action::New);
        assert_eq!(names(&s), ["A", "B", "Untitled"]);
        draw(&mut s, Kind::Rect);
        s.open_project(dir.path().join(".").join("A.cameo"));
        assert_eq!((s.tabs.len(), s.files.path()), (3, Some(a.as_path())));
        assert_eq!(s.tab_faces().iter().map(|(_, face)| face.modified).collect::<Vec<_>>(), [false, false, true]);

        // A file that cannot be read adds no tab.
        std::fs::write(dir.path().join("Bad.cameo"), b"no").unwrap();
        s.open_project(dir.path().join("Bad.cameo"));
        assert!(s.file_prompt_pending());
        s.answer_file_prompt(PromptChoice::Proceed);
        assert_eq!((s.tabs.len(), s.files.path()), (3, Some(a.as_path())));
    }

    #[test]
    fn closing_a_tab_asks_first_and_the_last_one_leaves_the_start_page() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Studio::new();
        let first = s.tabs.shown_id();
        save_as(&mut s, dir.path().join("One.cameo"));
        s.run(Action::New);
        draw(&mut s, Kind::Rect);
        let second = s.tabs.shown_id();
        s.show_tab(first);

        s.close_tab(second);
        assert!(s.file_prompt_pending() && s.tabs.shown_id() == second, "the question is asked over its own design");
        s.answer_file_prompt(PromptChoice::Cancel);
        assert_eq!((s.tabs.len(), s.doc.shapes.len()), (2, 1));

        s.close_tab(second);
        s.answer_file_prompt(PromptChoice::Proceed);
        assert_eq!(s.ask.take(), Some(Ask::SaveProject));
        let saved = dir.path().join("Two.cameo");
        s.save_answer(Answer::Paths(vec![saved.clone()]));
        assert!(project::read(&saved).is_ok());
        assert_eq!(names(&s), ["One"]);

        s.run(Action::CloseTab);
        assert!(s.tabs.start && s.tabs.empty && s.tab_faces().is_empty() && !s.files.close);
        s.run(Action::New);
        assert!(!s.tabs.start && s.tabs.len() == 1 && s.doc.shapes.is_empty());
    }

    #[test]
    fn closing_the_window_asks_about_every_design_and_cancel_keeps_them_all() {
        let mut s = Studio::new();
        for kind in [Kind::Rect, Kind::Ellipse, Kind::Star(5)] {
            if s.modified() { s.run(Action::New); }
            draw(&mut s, kind);
        }
        assert_eq!(s.tabs.len(), 3);
        assert!(!s.allow_close());
        s.answer_file_prompt(PromptChoice::Alternate);
        assert!(s.file_prompt_pending() && !s.files.close, "the next design has its own question");
        s.answer_file_prompt(PromptChoice::Cancel);
        assert!(!s.files.close && s.tabs.len() == 3);

        assert!(!s.allow_close());
        for answered in 0..3 {
            assert!(!s.files.close, "closed after {answered} of 3 answers");
            s.answer_file_prompt(PromptChoice::Alternate);
        }
        assert!(s.files.close && s.allow_close());
    }

    #[test]
    fn a_running_job_an_open_dialog_or_a_question_holds_the_tab() {
        let mut s = Studio::new();
        draw(&mut s, Kind::Rect);
        s.run(Action::New);
        let held = s.tabs.shown_id();
        draw(&mut s, Kind::Rect);
        s.cutting = true;
        s.step_tab(true);
        s.run(Action::New);
        s.close_tab(held);
        assert_eq!((s.tabs.shown_id(), s.tabs.len()), (held, 2));
        assert!(!s.note.is_empty() && !s.file_prompt_pending());
        s.cutting = false;
        s.ask = Some(Ask::Open);
        s.step_tab(true);
        assert_eq!(s.tabs.shown_id(), held);
        s.ask = None;
        s.close_tab(held);
        assert!(s.file_prompt_pending());
        s.step_tab(true);
        assert_eq!(s.tabs.shown_id(), held);
    }

    #[test]
    fn an_armed_job_never_survives_a_trip_to_another_tab() {
        let mut s = Studio::new();
        draw(&mut s, Kind::Rect);
        let first = s.tabs.shown_id();
        s.confirm = Some(crate::cut_plan::Confirmation::capture(&s, crate::Job::Design));
        s.checked_setup = true;
        s.run(Action::New);
        assert!(s.confirm.is_none() && !s.checked_setup);
        s.show_tab(first);
        assert!(s.confirm.is_none() && !s.checked_setup);
    }

    #[test]
    fn designs_off_screen_keep_writing_their_drafts() {
        let dir = tempfile::tempdir().unwrap();
        let ctx = egui::Context::default();
        let mut s = Studio::new();
        s.recovery = crate::recovery::Recovery::at(dir.path().to_owned());
        draw(&mut s, Kind::Rect);
        s.run(Action::New);
        draw(&mut s, Kind::Ellipse);
        for _ in 0..200 {
            s.autosave(&ctx);
            s.tend_parked(&ctx);
            if s.draft_settled() && s.tabs.list[0].settled.is_some() { break; }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(s.draft_settled() && s.tabs.list[0].settled.is_some());
        assert_eq!(std::fs::read_dir(dir.path().join("drafts")).unwrap().count(), 2);
        assert!(!s.allow_close());
        s.answer_file_prompt(PromptChoice::Alternate);
        assert_eq!(std::fs::read_dir(dir.path().join("drafts")).unwrap().count(), 2, "nothing is given up before the last answer");
        s.answer_file_prompt(PromptChoice::Alternate);
        assert!(s.files.close);
        drop(s);
        assert_eq!(std::fs::read_dir(dir.path().join("drafts")).unwrap().count(), 0);
    }

    #[test]
    fn tabs_move_without_changing_the_design_in_view() {
        let mut s = Studio::new();
        draw(&mut s, Kind::Rect);
        s.run(Action::New);
        s.run(Action::New);
        let ids: Vec<_> = s.tab_faces().iter().map(|(id, _)| *id).collect();
        assert_eq!(ids.len(), 3);
        s.show_tab(ids[0]);
        s.tabs.reorder(ids[0], None);
        assert_eq!(s.tab_faces().iter().map(|(id, _)| *id).collect::<Vec<_>>(), [ids[1], ids[2], ids[0]]);
        assert!(s.tabs.shown_id() == ids[0] && s.doc.shapes.len() == 1);
        s.tabs.reorder(ids[2], Some(ids[1]));
        assert_eq!(s.tabs.shown_id(), ids[0]);
        s.step_tab(true);
        assert_eq!(s.tabs.shown_id(), ids[2]);
    }
}

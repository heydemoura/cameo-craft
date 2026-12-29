//! Window chrome and commands shared by the menus, tool buttons and command line.

use super::{Ask, Conn, Job, Studio, Tool, TraceSource, icon, look, status_words};
use craft::egui::{self, Ui};
use craft::menu::CommandRef;
use craft::menu::ribbon::{Ribbon, RibbonBody, RibbonFit, RibbonGroup, RibbonLook, RibbonRow, RibbonTab};
use craft::theme::{Mode, ModeChoice, Variant};
use craft::ui::bars::{Bar, BarKind};
use craft::ui::buttons::{Arrangement, Button, IconButton, ToggleButton};
use craft::ui::contract::{Bind, CommandSet, Gap, Pad, Props as _, Show as _, ShowContainer as _, Sizing};
use craft::ui::choice::Switch;
use craft::ui::display::{Divider, Elide, Picture, Shade, Text};
use craft::ui::layout_components::{Row, Stack};
use craft::ui::primitives::{AppIcons, register_app_icons};
use craft::ui::runtime::commands::{CommandInput, CommandState, EditCommands};
use craft::ui::shell::{Title, TitleBar};
use craft::ui::style::TypeRole;
use craft::ui::tabs::{DocumentTab, DocumentTabs, DocumentTabsEvent};
use craft::ui::text::TextField;

// The pinned Craft catalog lacks these glyphs. Register paths in the
// same 24-unit grid as the line icons so Craft handles tint, weight and scale.
pub(super) fn register_icons() {
    static ICONS: AppIcons = AppIcons::new("cameo", Some(2.0), &[
        ("cameo_bluetooth", br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
            <path d="M6 7l12 10-6 5V2l6 5L6 17"/>
        </svg>"#),
        ("cameo_usb", br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
            <path d="M12 18V2m-3 3 3-3 3 3m-3 11-6-4v-2m6 3 6-4V7"/><circle cx="12" cy="20" r="2"/><circle cx="6" cy="9" r="1"/><rect x="17" y="5" width="2" height="2"/>
        </svg>"#),
        ("cameo_paste", br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linejoin="round">
            <path d="M8 5H6a2 2 0 0 0-2 2v13a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V7a2 2 0 0 0-2-2h-2"/>
            <rect x="8" y="2" width="8" height="5" rx="1.5"/>
        </svg>"#),
        ("cameo_deselect", br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
            <path d="M3 3l18 18M10 3h4m4 0h1q2 0 2 2v1m0 4v4M14 21h-4m-4 0H5q-2 0-2-2v-1m0-4v-4"/>
        </svg>"#),
        ("cameo_print", br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
            <path d="M6 8V3h12v5m0 10h2q2 0 2-2v-6q0-2-2-2H4q-2 0-2 2v6q0 2 2 2h2m0-4h12v8H6zM18 11h.1"/>
        </svg>"#),
    ]);
    register_app_icons(&ICONS);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, CommandSet)]
#[command(prefix = "cameo")]
// Browsers keep some shortcuts for their own windows and tabs.
pub(super) enum Action {
    #[command(label = "New", icon = "new_file")]
    #[cfg_attr(not(target_arch = "wasm32"), command(default = "Cmd+N"))]
    New,
    #[command(label = "New window", icon = "app_window")]
    #[cfg_attr(not(target_arch = "wasm32"), command(default = "Cmd+Shift+N"))]
    NewWindow,
    #[command(label = "Open…", icon = "folder_open", default = "Cmd+O")]
    Open,
    #[command(label = "Start page", icon = "home")]
    Start,
    #[command(label = "Close tab")]
    #[cfg_attr(not(target_arch = "wasm32"), command(default = "Cmd+W"))]
    CloseTab,
    #[command(label = "Next tab")]
    #[cfg_attr(not(target_arch = "wasm32"), command(default = "Ctrl+Tab"))]
    NextTab,
    #[command(label = "Previous tab")]
    #[cfg_attr(not(target_arch = "wasm32"), command(default = "Ctrl+Shift+Tab"))]
    PreviousTab,
    #[command(label = "Recover drafts…")]
    RecoverDrafts,
    #[command(label = "Save", icon = "save", default = "Cmd+S")]
    Save,
    #[command(label = "Save As…", default = "Cmd+Shift+S")]
    SaveAs,
    #[command(label = "Trace Canvas", icon = "scan_line")]
    Trace,
    #[command(label = "Trace for cutting")]
    TraceSelected,
    #[command(label = "Add image or PDF…", icon = "image")]
    Place,
    #[command(label = "Import SVG or DXF…")]
    Import,
    #[command(label = "Page Setup")]
    Setup,
    #[command(label = "Design")]
    Design,
    #[command(label = "Cut Preview")]
    Preview,
    #[command(label = "Laser")]
    Laser,
    #[command(label = "Print…", icon = "cameo_print", default = "Cmd+P")]
    Print,
    #[command(label = "Save print sheet as PDF…")]
    SaveSheet,
    #[command(label = "Export SVG paths…")]
    SaveSvg,
    #[command(label = "Duplicate", icon = "square_plus", default = "Cmd+D")]
    Duplicate,
    #[command(label = "Mirror horizontally", icon = "flip_horizontal")]
    FlipX,
    #[command(label = "Mirror vertically", icon = "flip_vertical")]
    FlipY,
    #[command(label = "Zoom in", icon = "zoom_in")]
    ZoomIn,
    #[command(label = "Zoom out", icon = "zoom_out")]
    ZoomOut,
    #[command(label = "Fit to window", icon = "maximize_2")]
    Fit,
    #[command(label = "Show grid", kind = "toggle")]
    Grid,
    #[command(label = "Snap to 1 mm", kind = "toggle")]
    Snap,
    #[command(label = "Reset workspace")]
    Reset,
    #[command(label = "AI agents (MCP)")]
    Agents,
    #[command(label = "Experimental features…")]
    Experiments,
    #[command(label = "Check for updates…")]
    Updates,
    #[command(label = "About Cameo Craft")]
    About,
    #[command(label = "Redo", edit = "redo", default = "Cmd+Y")]
    Redo,
    #[command(label = "Paste in front", default = "Cmd+Shift+V")]
    PasteInFront,
    #[command(label = "Deselect all", icon = "cameo_deselect", default = "Cmd+Shift+A")]
    DeselectAll,
    #[command(label = "Select by colour…", icon = "palette")]
    SelectByColor,
    #[command(label = "Bring to front", default = "Cmd+Shift+]")]
    Front,
    #[command(label = "Bring forward", default = "Cmd+]")]
    Forward,
    #[command(label = "Send backward", default = "Cmd+[")]
    Backward,
    #[command(label = "Send to back", default = "Cmd+Shift+[")]
    Back,
    #[command(label = "Group", icon = "layers", default = "Cmd+G")]
    Group,
    #[command(label = "Ungroup", default = "Cmd+Shift+G")]
    Ungroup,
    #[command(label = "Edit group")]
    EditGroup,
    #[command(label = "Parent group")]
    LeaveGroup,
}

/// Commands on a design that are otherwise always there.
const ALWAYS: [Action; 8] = [Action::ZoomIn, Action::ZoomOut, Action::Fit, Action::Reset, Action::Agents, Action::Place, Action::TraceSelected,
    Action::Redo];

/// Commands whose state follows the design, set one by one below.
const STATED: [Action; 30] = [
    Action::Experiments, Action::Save, Action::SaveAs, Action::Setup, Action::Trace, Action::Print, Action::SaveSheet, Action::SaveSvg,
    Action::PasteInFront, Action::DeselectAll, Action::SelectByColor, Action::Duplicate, Action::FlipX, Action::FlipY, Action::Front,
    Action::Forward, Action::Backward, Action::Back, Action::Group, Action::Ungroup, Action::EditGroup, Action::LeaveGroup,
    Action::Design, Action::Preview, Action::Laser, Action::Grid, Action::Snap, Action::CloseTab, Action::NextTab, Action::PreviousTab,
];

impl Studio {
    /// Share document availability across buttons, menus and shortcuts.
    /// Focused text fields can still supply their own edit state.
    pub(super) fn command_input(&mut self) -> CommandInput {
        let selected = !self.doc.selected.is_empty();
        let mut set = |command: craft::menu::CommandRef, state: CommandState| {
            if self.command_states.get(&command) != Some(&state) {
                self.command_states.set(command, state);
            }
        };
        for action in ALWAYS {
            set(action.into(), CommandState::new().enabled(!self.tabs.start));
        }
        if self.tabs.start {
            // Nothing in view to edit. Undo and the rest wait for the design.
            for command in [EditCommands::Cut, EditCommands::Copy, EditCommands::Paste, EditCommands::SelectAll, EditCommands::Delete, EditCommands::Undo, EditCommands::Redo] {
                set(command.into(), CommandState::new().enabled(false));
            }
            for action in STATED {
                set(action.into(), CommandState::new().enabled(self.tabs.allows_on_start(action)));
            }
            for tool in Tool::ALL {
                set(tool.into(), CommandState::new().enabled(false));
            }
            set(Action::Start.into(), CommandState::new().checked(true));
            return CommandInput::new().states(&self.command_states);
        }
        for (command, enabled) in [
            (EditCommands::Cut, selected),
            (EditCommands::Copy, selected),
            (EditCommands::Paste, self.clipboard.can_paste()),
            (EditCommands::SelectAll, !self.doc.shapes.is_empty()),
            (EditCommands::Delete, if self.tool == Tool::Points { self.view.points.can_delete(&self.doc) } else { selected }),
            (EditCommands::Undo, self.doc.can_undo()),
            (EditCommands::Redo, self.doc.can_redo()),
        ] {
            set(command.into(), CommandState::new().enabled(!self.preview && enabled));
        }
        let depth = self.doc.scope.len();
        let mut selection = self.doc.selection();
        let can_group = self.doc.selected.len() > 1 && selection.next().is_some_and(|first| {
            first.group.len() == depth || selection.any(|shape| shape.group.get(depth) != first.group.get(depth))
        });
        for (action, enabled) in [
            (Action::CloseTab, !self.tabs.empty), (Action::NextTab, self.tabs.len() > 1), (Action::PreviousTab, self.tabs.len() > 1),
            (Action::Experiments, !self.cutting && !self.laser.busy()),
            (Action::Save, !self.cutting && !self.laser.busy()), (Action::SaveAs, !self.cutting && !self.laser.busy()), (Action::Setup, !self.cutting && !self.laser.busy()),
            (Action::Trace, !self.preview && crate::trace_canvas::has_artwork(&self.doc)),
            (Action::Print, self.print_job.is_none()), (Action::SaveSheet, self.print_job.is_none()),
            (Action::SaveSvg, !self.preview && crate::svg_io::can_export(&self.doc)),
            (Action::PasteInFront, self.clipboard.can_paste()), (Action::DeselectAll, selected),
            (Action::SelectByColor, !self.doc.shapes.is_empty()), (Action::Duplicate, selected),
            (Action::FlipX, selected), (Action::FlipY, selected), (Action::Front, selected),
            (Action::Forward, selected), (Action::Backward, selected), (Action::Back, selected),
            (Action::Group, can_group),
            (Action::Ungroup, selected && self.doc.selection().any(|x| x.group.len() > depth)),
            (Action::EditGroup, !self.preview && self.doc.selected_group().is_some()),
            (Action::LeaveGroup, !self.preview && depth > 0),
        ] {
            set(action.into(), CommandState::new().enabled(enabled));
        }
        set(Action::Start.into(), CommandState::new().checked(false));
        set(Action::Design.into(), CommandState::new().enabled(!self.cutting && !self.laser.busy()).checked(!self.preview));
        set(Action::Preview.into(), CommandState::new().enabled(!self.cutting && !self.laser.busy()).checked(self.preview && !self.laser.active));
        set(Action::Laser.into(), CommandState::new().enabled(!self.cutting && !self.laser.busy()).checked(self.laser.active));
        set(Action::Grid.into(), CommandState::new().checked(self.view.show_grid));
        set(Action::Snap.into(), CommandState::new().checked(self.view.snap > 0.0));
        for tool in Tool::ALL {
            set(tool.into(), CommandState::new().checked(self.tool == tool));
        }
        CommandInput::new().states(&self.command_states)
    }

    pub(super) fn run(&mut self, action: Action) {
        if self.tabs.start && !self.tabs.allows_on_start(action) { return; }
        if self.laser.busy() && !matches!(action, Action::ZoomIn | Action::ZoomOut | Action::Fit | Action::Grid) { return; }
        if self.preview && !matches!(action, Action::New | Action::Open | Action::RecoverDrafts | Action::Start | Action::CloseTab | Action::NextTab | Action::PreviousTab
            | Action::NewWindow | Action::About | Action::Experiments | Action::Updates | Action::Design | Action::Preview | Action::Laser | Action::Setup
            | Action::ZoomIn | Action::ZoomOut | Action::Fit | Action::Grid | Action::Reset | Action::Print | Action::SaveSheet | Action::Save | Action::SaveAs) {
            return;
        }
        match action {
            Action::NewWindow => {
                self.windows.requested = true;
                return;
            }
            Action::New => return self.new_project(),
            Action::Open => self.ask = Some(Ask::Open),
            Action::Start => {
                self.tabs.start = !self.tabs.start || self.tabs.empty;
                self.start.refresh();
                return;
            }
            Action::CloseTab => return self.close_tab(self.tabs.shown_id()),
            Action::NextTab | Action::PreviousTab => return self.step_tab(action == Action::NextTab),
            Action::RecoverDrafts => self.offer_drafts_for_ui(),
            Action::Save | Action::SaveAs => return self.save_project(action == Action::SaveAs),
            Action::TraceSelected => {
                self.trace_request = self.selected_picture().map(|p| TraceSource::Placed(p.id));
                return;
            }
            Action::Trace => {
                return self.trace_canvas();
            }
            Action::Place => self.ask = Some(Ask::PlacePicture),
            Action::Import => self.ask = Some(Ask::Import),
            Action::Setup => {
                self.set_preview(false);
                if !self.preview {
                    self.reveal = Some(super::Panel::PageSetup);
                }
            }
            Action::Design => self.set_preview(false),
            Action::Preview => self.set_preview(true),
            Action::Laser => self.set_workspace(true, true),
            Action::Print => self.output_sheet(false),
            Action::SaveSheet => self.output_sheet(true),
            Action::SaveSvg => {
                if crate::svg_io::can_export(&self.doc) {
                    self.ask = Some(Ask::SaveSvg);
                }
            }
            Action::Duplicate => self.doc.duplicate_selected(),
            Action::FlipX => self.doc.mirror_selected(true),
            Action::FlipY => self.doc.mirror_selected(false),
            Action::ZoomIn => self.view.zoom_by(1.25),
            Action::ZoomOut => self.view.zoom_by(1.0 / 1.25),
            Action::Fit => self.view.refit(),
            Action::Grid => self.view.show_grid = !self.view.show_grid,
            Action::Snap => self.view.snap = if self.view.snap > 0.0 { 0.0 } else { 1.0 },
            Action::Agents => self.reveal = Some(super::Panel::Agents),
            Action::Experiments => self.experiments.open = !self.cutting && !self.laser.busy(),
            Action::Updates => self.check_for_updates(),
            Action::About => {
                self.dialogs_host.open(crate::about::dialog());
            }
            Action::Reset => {
                self.dock = None;
                self.view.refit();
            }
            Action::Redo => self.doc.redo(),
            Action::PasteInFront => {
                if let Err(e) = self.clipboard.paste_in_front(&mut self.doc, None) {
                    self.note = e;
                }
            }
            Action::DeselectAll => {
                self.doc.selected.clear();
                self.note.clear();
            }
            Action::SelectByColor => {
                use crate::doc::Channel;
                let other = if self.channel == Channel::Fill { Channel::Line } else { Channel::Fill };
                let mut shapes = self.doc.shapes.iter().filter(|shape| self.doc.in_scope(shape));
                if !shapes.clone().any(|shape| shape.color(self.channel).is_some())
                    && shapes.any(|shape| shape.color(other).is_some())
                {
                    self.channel = other;
                }
                self.reveal = Some(super::Panel::Design);
                self.page = super::inspector::Page::Style;
                self.note = "Choose a swatch under Select by colour. Shift adds to the selection.".into();
            }
            Action::Front => self.doc.bring_to_front(),
            Action::Forward => self.doc.step(true),
            Action::Backward => self.doc.step(false),
            Action::Back => self.doc.send_to_back(),
            Action::Group => {
                if !self.doc.group_selected() {
                    self.note = "Select two or more objects to group.".into();
                }
            }
            Action::EditGroup => {
                if self.doc.enter_group() {
                    self.began_group_edit();
                }
            }
            Action::LeaveGroup => {
                if self.doc.leave_group() {
                    self.view.cancel_gesture();
                    self.choose_tool(Tool::Select);
                    self.note = if self.doc.scope.is_empty() { "Editing the full design.".into() } else { "Editing parent group.".into() };
                }
            }
            Action::Ungroup => {
                if !self.doc.ungroup_selected() {
                    self.note = "The selection has no group to undo.".into();
                }
            }
        }
        self.doc.touched();
    }

    pub(super) fn began_group_edit(&mut self) {
        self.view.cancel_gesture();
        self.choose_tool(Tool::Select);
        self.note = "Editing group. Press Escape for its parent.".into();
    }

    /// The Edit menu's clipboard commands (they reach fields first; these run
    /// when no field takes them).
    pub(super) fn clip(&mut self, cmd: EditCommands) {
        let r = match cmd {
            EditCommands::Cut => self.clipboard.cut(&mut self.doc),
            EditCommands::Copy => self.clipboard.copy(&self.doc),
            EditCommands::Paste => self.clipboard.paste(&mut self.doc),
            _ => Ok(()),
        };
        self.note = r.err().unwrap_or_default();
        self.doc.touched();
    }

    fn machine_state(&self) -> String {
        match &self.machine().conn {
            Conn::On { .. } => status_words(self).0,
            Conn::Connecting => "Connecting…".into(),
            Conn::Off => "Not connected".into(),
        }
    }
}

/// The whole window in one line: the Start page, menus, the open designs.
/// It stays dark in the light theme, so the tabs read as the window's frame.
pub(super) fn title_bar(ui: &mut Ui, s: &mut Studio) {
    let dark = s.env.mode == ModeChoice::Dark;
    let mut toggle = false;
    let mut update = false;
    let mut run = None;
    let mut events = vec![];
    let faces = s.tab_faces();
    let tabs: Vec<_> = faces.iter().map(|(id, face)| {
        let place = face.path.as_ref().map_or_else(|| "Not saved yet".to_owned(), |path| crate::sys::shown(path));
        DocumentTab::new(*id, face.name.clone()).modified(face.modified).closable(true).tooltip(place)
    }).collect();
    let width = ui.available_width();
    let mut close = false;
    Stack::new().id_salt("title bar").theme(look::title(dark)).pad(Pad::None).fill_width().show(ui, |ui, _| {
        let bar = TitleBar::new().title_when_native().show_titled(
            ui,
            // The tabs name the designs. The window's own title still does too.
            Title::new(""),
            |ui, _| {
                Picture::svg("", include_bytes!("../assets/icon/icon.svg")).show(ui);
                if width >= 1200.0 { Text::new("Cameo Craft").role(TypeRole::BodyStrong).show(ui); }
                IconButton::command(icon("home"), Action::Start).selected(s.tabs.start).show(ui);
                s.menus.show_in_window(ui);
                if !s.tabs.start && width >= 1100.0 {
                    IconButton::command(icon("save"), Action::Save).show(ui);
                    IconButton::command(icon("undo"), EditCommands::Undo).show(ui);
                    IconButton::command(icon("redo"), EditCommands::Redo).show(ui);
                }
                if !tabs.is_empty() {
                    let mut strip = DocumentTabs::new("Open designs", &tabs).reorderable(true).keeps_focus(true);
                    if !s.tabs.start { strip = strip.selected(s.tabs.shown_id()); }
                    events = strip.sizing(Sizing::Content).trailing(|ui| {
                        if IconButton::new(icon("plus")).label("New design").tooltip("New design in a tab").show(ui).clicked() {
                            run = Some(Action::New);
                        }
                    }).show(ui).events;
                }
            },
            |ui, _| {
                if let Some(alert) = s.updates.alert() {
                    update = if width >= 900.0 {
                        Button::new(alert).icon(icon("import")).variant(Variant::PRIMARY).size(craft::theme::ControlSize::Sm).show(ui).clicked()
                    } else {
                        IconButton::new(icon("import")).label(alert).tooltip(alert).show(ui).clicked()
                    };
                }
                let (glyph, label) = if dark { ("sun", "Use light theme") } else { ("moon", "Use dark theme") };
                toggle |= IconButton::new(icon(glyph)).label(label).tooltip(label).show(ui).clicked();
            },
        );
        close = bar.close_requested;
    });
    // A question or a dialog belongs to the design it was asked about.
    let busy = s.prompt_pending() || s.file_busy() || s.recovery.showing();
    for event in events {
        match event {
            DocumentTabsEvent::Reordered { documents, before, .. } => {
                for id in documents { s.tabs.reorder(id, before); }
            }
            _ if busy => {}
            DocumentTabsEvent::Selected(id) | DocumentTabsEvent::Activated(id) | DocumentTabsEvent::Picked(id) => s.show_tab(id),
            DocumentTabsEvent::CloseRequested(id) => s.close_tab(id),
            DocumentTabsEvent::EmptyDoubleClick => run = Some(Action::New),
            _ => {}
        }
        ui.ctx().request_repaint();
    }
    if let Some(action) = run && !busy {
        s.run(action);
        ui.ctx().request_repaint();
    }
    if update && !busy && s.dialogs_host.is_empty() {
        s.show_update();
        ui.ctx().request_repaint();
    }
    if toggle {
        s.env = look::appearance(if dark { Mode::Light } else { Mode::Dark });
        ui.ctx().request_repaint();
    }
    if close {
        if s.allow_close() {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
        } else {
            ui.ctx().request_repaint();
        }
    }
}

fn tool(ui: &mut Ui, command: impl Into<CommandRef>, glyph: &'static str, label: &'static str) {
    Button::command(command).icon(icon(glyph)).arrangement(Arrangement::Stacked).variant(Variant::GHOST).painted(label).show(ui);
}

fn press(ui: &mut Ui, glyph: &'static str, label: &'static str, enabled: bool) -> bool {
    Button::new(label).icon(icon(glyph)).arrangement(Arrangement::Stacked).variant(Variant::GHOST).enabled(enabled).show(ui).clicked()
}

fn group(row: &mut RibbonRow<'_>, title: &'static str, glyph: &'static str, add: impl FnMut(&mut Ui)) {
    row.group(RibbonGroup::new(title, title, icon(glyph).into()), add);
}

pub(super) fn ribbon(ui: &mut Ui, s: &mut Studio) {
    let current = if s.laser.active { 2_u8 } else { u8::from(s.preview) };
    let dark = s.env.mode == ModeChoice::Dark;
    let mut switch = None;
    let mut find = false;
    let mut job = None;
    let can_switch = !s.cutting && !s.laser.busy() && !s.file_busy();
    let tabs: [RibbonTab<u8>; 0] = [];
    let look = RibbonLook::new(20, 16).body(RibbonBody::Card).one_line(14).row(17).fit(RibbonFit::Reduce);
    let _ = Ribbon::new("Tools", &tabs, Bind::given(current)).look(look).show(ui, |row, _| {
        group(row, "Workspace", "pencil", |ui| {
            for (key, glyph, label) in [(0, "pencil", "Design"), (1, "scissors", "Cut Preview"), (2, "flame", "Laser")] {
                // The shown workspace stays pressed, whatever is clicked.
                let button = |ui: &mut Ui| {
                    let mut on = current == key;
                    ToggleButton::new(label, Bind::bound(&mut on)).icon(icon(glyph)).arrangement(Arrangement::Stacked)
                        .variant(Variant::GHOST).enabled(can_switch).show(ui);
                    on != (current == key)
                };
                // Orange belongs to the blade.
                let pressed = if key == 1 && current == 1 {
                    let mut pressed = false;
                    Stack::new().id_salt("blade").theme(look::blade(dark)).pad(Pad::None).show(ui, |ui, _| pressed = button(ui));
                    pressed
                } else {
                    button(ui)
                };
                if pressed && current != key { switch = Some(key); }
            }
        });
        if s.laser.active {
            group(row, "Laser", "flame", |ui| super::laser::toolbar(ui, s));
        } else if s.preview {
            group(row, "Cutter", "scissors", |ui| {
                find |= press(ui, "refresh", "Find cutter", !s.cutting && !s.machines.working());
                if matches!(s.machine().conn, Conn::On { .. }) && (!s.machine().usb() || s.cutting) {
                    super::stop_button(ui, s);
                }
            });
            group(row, "Check", "sampler", |ui| {
                let idle = !s.cutting && s.confirm.is_none();
                if press(ui, "sampler", "Read marks", idle && s.marks.enabled && s.blocked(Job::ReadMarks).is_none()) { job = Some(Job::ReadMarks); }
                if press(ui, "square", "Test cut", idle && s.blocked(Job::Test).is_none()) { job = Some(Job::Test); }
            });
            group(row, "Page", "file", |ui| {
                tool(ui, Action::Setup, "ruler", "Page Setup");
                tool(ui, Action::Print, "cameo_print", "Print");
            });
        } else {
            group(row, "Insert", "image", |ui| {
                tool(ui, Action::Place, "image", "Image");
                tool(ui, Action::Import, "import", "SVG or DXF");
            });
            group(row, "Trace", "scan_line", |ui| tool(ui, Action::Trace, "scan_line", "Trace Canvas"));
            group(row, "Clipboard", "copy", |ui| {
                tool(ui, EditCommands::Cut, "scissors", "Cut");
                tool(ui, EditCommands::Copy, "copy", "Copy");
                tool(ui, EditCommands::Paste, "cameo_paste", "Paste");
            });
            group(row, "Arrange", "layers", |ui| {
                tool(ui, Action::Group, "layers", "Group");
                tool(ui, Action::Duplicate, "square_plus", "Duplicate");
                tool(ui, Action::FlipX, "flip_horizontal", "Mirror H");
                tool(ui, Action::FlipY, "flip_vertical", "Mirror V");
                tool(ui, EditCommands::Delete, "trash", "Delete");
            });
            group(row, "Page", "file", |ui| {
                tool(ui, Action::Setup, "ruler", "Page Setup");
                tool(ui, Action::Print, "cameo_print", "Print");
            });
            group(row, "Select", "rect_dashed", |ui| {
                tool(ui, EditCommands::SelectAll, "rect_dashed", "All");
                tool(ui, Action::DeselectAll, "cameo_deselect", "None");
                tool(ui, Action::SelectByColor, "palette", "By colour");
            });
        }
    });
    if find { s.find_machines(ui.ctx(), false); }
    if let Some(job) = job { s.review_job(job); }
    if let Some(to) = switch {
        s.set_workspace(to != 0, to == 2);
    }
    if find || job.is_some() || switch.is_some() { ui.ctx().request_repaint(); }
}

/// Zoom and the two drawing aids, over the foot of the canvas.
pub(super) fn view_bar(ui: &mut Ui, s: &mut Studio) {
    let zoom = s.view.zoom() as f64 / crate::canvas::POINTS_PER_MM * 100.0;
    Row::new().gap(Gap::Inline).show(ui, |ui, _| {
        IconButton::command(icon("zoom_out"), Action::ZoomOut).show(ui);
        Text::new(format!("{zoom:.0}%")).role(TypeRole::Mono).show(ui);
        IconButton::command(icon("zoom_in"), Action::ZoomIn).show(ui);
        IconButton::command(icon("maximize_2"), Action::Fit).show(ui);
        IconButton::command(icon("grid"), Action::Grid).selected(s.view.show_grid).show(ui);
        if !s.preview { IconButton::command(icon("snap"), Action::Snap).selected(s.view.snap > 0.0).show(ui); }
    });
}

// This prompt is limited to the editor. Sending a cut stays in the Send panel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Command {
    Tool(Tool),
    View(Action),
    Undo,
    Redo,
}

fn parse(input: &str) -> Option<Command> {
    let name = input.trim();
    if let Some(tool) = Tool::ALL.into_iter().find(|t| t.label().eq_ignore_ascii_case(name)) {
        return Some(Command::Tool(tool));
    }
    Some(match name.to_ascii_lowercase().as_str() {
        "rect" => Command::Tool(Tool::Rect),
        "new" => Command::View(Action::New),
        "open" => Command::View(Action::Open),
        "start" | "home" => Command::View(Action::Start),
        "close" | "close tab" => Command::View(Action::CloseTab),
        "new window" => Command::View(Action::NewWindow),
        "design" => Command::View(Action::Design),
        "laser" => Command::View(Action::Laser),
        "cut preview" | "preview" => Command::View(Action::Preview),
        "experimental" | "experiments" => Command::View(Action::Experiments),
        "agents" | "mcp" => Command::View(Action::Agents),
        "trace" | "trace canvas" => Command::View(Action::Trace),
        "page setup" => Command::View(Action::Setup),
        "print" => Command::View(Action::Print),
        "fit" => Command::View(Action::Fit),
        "zoom in" | "+" => Command::View(Action::ZoomIn),
        "zoom out" | "-" => Command::View(Action::ZoomOut),
        "grid" => Command::View(Action::Grid),
        "snap" => Command::View(Action::Snap),
        "front" => Command::View(Action::Front),
        "forward" => Command::View(Action::Forward),
        "backward" => Command::View(Action::Backward),
        "back" => Command::View(Action::Back),
        "group" => Command::View(Action::Group),
        "ungroup" => Command::View(Action::Ungroup),
        "undo" => Command::Undo,
        "redo" => Command::Redo,
        _ => return None,
    })
}

/// Words typed here run the editor's own commands. Notes and hints sit beside
/// them, so the window needs only one line at its foot.
pub(super) fn bottom_bar(ui: &mut Ui, s: &mut Studio) {
    let mut submit = false;
    let (w, h) = s.mat_area();
    let count = if s.preview && !s.laser.active { s.cut_filter.shapes(&s.doc).count() } else { s.doc.shapes.len() };
    let (subject, hint) = if s.laser.active {
        ("Laser".to_owned(), "381 × 305 mm bed. Select shapes, Shift adds more.".to_owned())
    } else if s.preview {
        ("Cut Preview".to_owned(), format!("{w:.1} × {h:.1} mm cut area. Red lines show cut paths."))
    } else {
        (s.tool.label().to_owned(), match s.tool {
            Tool::Select => "Click a shape or drag to select. Shift adds to the selection.",
            Tool::Pan => "Drag to pan. Scroll to zoom.",
            Tool::Points => "Drag a point to move it. Click an edge to add a point. Press V to select.",
            Tool::Text => "Click on the page to place text.",
            Tool::Freehand => "Drag to draw. Hold Shift to close the path. Press V to select.",
            _ => "Drag on the page to draw. Hold Shift for equal sides.",
        }.to_owned())
    };
    let info = if !s.note.is_empty() && s.note != s.machine_state() { s.note.clone() } else { hint };
    let mut entry_text = std::mem::take(&mut s.command);
    let mut clear = false;
    let state = &*s;
    let mut travel = s.laser.travel;
    Bar::new("Status", BarKind::Options)
        .trailing(|ui, _| {
            if state.agents.enabled() && !state.preview {
                Button::command(Action::Agents).painted(state.agents.status()).variant(Variant::GHOST).show(ui);
                Divider::vertical().show(ui);
            }
            if state.preview && !state.laser.active {
                Text::new(format!("{}  ·  {}", state.machine().name(), state.machine_state())).shade(Shade::Muted).show(ui);
                Divider::vertical().show(ui);
            }
            Text::new(if count == 1 { "1 shape".into() } else { format!("{count} shapes") }).shade(Shade::Muted).show(ui);
            if let Some((x, y)) = state.view.pointer {
                let cursor = if !state.preview && state.paper.inches() {
                    format!("X {:.3}   Y {:.3} in", x / 25.4, y / 25.4)
                } else {
                    format!("X {x:.1}   Y {y:.1} mm")
                };
                Divider::vertical().show(ui);
                Text::new(cursor).role(TypeRole::Mono).show(ui);
            }
        })
        .show(ui, |ui, _| {
            let entry = TextField::new("Command", Bind::bound(&mut entry_text))
                .placeholder("Type a command")
                .tooltip("Tool name, design, cut preview, laser, trace, fit, zoom in, zoom out, grid, snap, front, forward, backward, back, group, ungroup, undo or redo")
                .width_chars(22)
                .submits()
                .show(ui);
            submit |= entry.submitted;
            clear |= entry.escaped;
            if state.laser.active {
                Switch::new(Bind::bound(&mut travel)).label("Travel").show(ui);
            }
            Text::new(subject.clone()).role(TypeRole::BodyStrong).show(ui);
            Text::new(info.clone()).elide(Elide::End).shade(Shade::Muted).show(ui);
        });
    s.laser.travel = travel;
    s.command = if clear { String::new() } else { entry_text };
    if submit && !s.command.trim().is_empty() {
        let entered = std::mem::take(&mut s.command);
        s.note.clear();
        match parse(&entered) {
            // Drawing and undo belong to Design, as their menus do.
            Some(Command::Tool(_) | Command::Undo | Command::Redo) if s.preview => s.note = "Switch to Design to use that command.".into(),
            Some(Command::Tool(tool)) => s.choose_tool(tool),
            Some(Command::View(action)) => s.run(action),
            Some(Command::Undo) => s.doc.undo(),
            Some(Command::Redo) => s.doc.redo(),
            None => s.note = "Enter a tool name, trace, fit, zoom, grid, snap, front, forward, backward, back, group, ungroup, undo or redo.".into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toolbar_icons_are_registered() {
        register_icons();
        for name in [
            "new_file", "app_window", "folder_open", "save", "cameo_print", "scissors", "copy", "cameo_paste", "undo", "redo",
            "rect_dashed", "cameo_deselect", "palette", "zoom_out", "zoom_in", "maximize_2", "square_plus", "trash",
            "flip_horizontal", "flip_vertical", "image", "scan_line", "ruler", "home", "plus", "pencil", "flame", "import", "layers",
            "refresh", "sampler", "square", "file", "grid", "snap", "sun", "moon", "chevron_left", "close",
        ] {
            assert!(craft::ui::primitives::has_icon(&icon(name)), "{name}");
        }
    }

    #[test]
    fn selection_and_clipboard_availability_follow_the_design() {
        let mut s = Studio::new();
        let enabled = |s: &mut Studio, command: EditCommands| {
            s.command_input();
            s.command_states.get(&command.into()).unwrap().is_enabled()
        };
        assert!(!enabled(&mut s, EditCommands::SelectAll));
        assert!(!enabled(&mut s, EditCommands::Paste));
        s.doc.add(crate::Shape::drawn(1, crate::Kind::Rect, 0., 0., 10., 10.));
        assert!(enabled(&mut s, EditCommands::Copy));
        s.clip(EditCommands::Copy);
        s.run(Action::DeselectAll);
        assert!(s.doc.selected.is_empty());
        assert!(!enabled(&mut s, EditCommands::Cut));
        assert!(enabled(&mut s, EditCommands::SelectAll));
        assert!(enabled(&mut s, EditCommands::Paste));
        s.run(Action::SelectByColor);
        assert_eq!(s.channel, crate::doc::Channel::Line);
        assert_eq!(s.page, crate::inspector::Page::Style);
        assert_eq!(s.reveal, Some(crate::Panel::Design));
        s.clip(EditCommands::Paste);
        s.doc.select_all();
        assert!(enabled(&mut s, EditCommands::Cut));
        s.clip(EditCommands::Cut);
        assert!(s.doc.shapes.is_empty());
        s.doc.undo();
        assert_eq!(s.doc.shapes.len(), 2);
        s.preview = true;
        assert!(!enabled(&mut s, EditCommands::Cut));
        assert!(!enabled(&mut s, EditCommands::Paste));
        s.run(Action::New);
        assert!(!s.file_prompt_pending() && s.tabs.len() == 2 && s.doc.shapes.is_empty());
    }

    #[test]
    fn command_line_recognizes_every_tool_and_view_commands() {
        for tool in Tool::ALL {
            assert_eq!(parse(tool.label()), Some(Command::Tool(tool)));
        }
        assert_eq!(parse("  fIt "), Some(Command::View(Action::Fit)));
        assert_eq!(parse("New window"), Some(Command::View(Action::NewWindow)));
        assert_eq!(parse("zoom in"), Some(Command::View(Action::ZoomIn)));
        assert_eq!(parse("UNDO"), Some(Command::Undo));
        for (word, action) in [
            ("front", Action::Front),
            ("Forward", Action::Forward),
            ("backward", Action::Backward),
            ("back", Action::Back),
            ("group", Action::Group),
            ("ungroup", Action::Ungroup),
        ] {
            assert_eq!(parse(word), Some(Command::View(action)));
        }
        assert_eq!(parse("send"), None);
        assert_eq!(parse(""), None);
    }
}

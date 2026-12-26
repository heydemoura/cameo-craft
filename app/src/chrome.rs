//! Window chrome and commands shared by the menus, tool buttons and command line.

use super::{Ask, Conn, JobMat, Studio, Tool, TraceSource, icon, status_words};
use craft::egui::{self, Ui};
use craft::theme::{Mode, ModeChoice, Size, ThemeId, Variant};
use craft::ui::bars::{Bar, BarKind};
use craft::ui::buttons::{Button, IconButton, ToggleButton};
use craft::ui::choice::Segmented;
use craft::ui::contract::Entry;
use craft::ui::contract::{Bind, CommandSet, Props as _, Show as _, ShowContainer as _};
use craft::ui::display::{Divider, Elide, Shade, Text};
use craft::ui::primitives::{AppIcons, register_app_icons};
use craft::ui::runtime::commands::{CommandInput, CommandState, EditCommands};
use craft::ui::runtime::env::{Env, RootEnv};
use craft::ui::shell::{Title, TitleBar};
use craft::ui::style::TypeRole;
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
pub(super) enum Action {
    #[command(label = "New", icon = "new_file", default = "Cmd+N")]
    New,
    #[command(label = "New window", icon = "app_window", default = "Cmd+Shift+N")]
    NewWindow,
    #[command(label = "Open…", icon = "folder_open", default = "Cmd+O")]
    Open,
    #[command(label = "Open recent…")]
    OpenRecent,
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

pub(super) fn appearance(mode: Mode) -> RootEnv {
    // Nord only ships a dark variant. Breeze supplies a light, cool-neutral counterpart.
    let id = if mode == Mode::Dark { "craft.nord" } else { "craft.breeze" };
    let mut env = RootEnv::new().theme(ThemeId::parse(id).unwrap()).mode(mode).density(Size::Compact);
    env.escape_leaves_fields = true;
    env
}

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
        if self.laser.busy() && !matches!(action, Action::ZoomIn | Action::ZoomOut | Action::Fit | Action::Grid) { return; }
        if self.preview && !matches!(action, Action::NewWindow | Action::About | Action::Experiments | Action::Design | Action::Preview | Action::Laser | Action::Setup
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
            Action::OpenRecent => self.open_recent(),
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

    fn mat_name(&self) -> &'static str {
        match self.machine().setup.mat {
            JobMat::M12x12 => "12 × 12 in",
            JobMat::M12x24 => "12 × 24 in",
        }
    }

    fn machine_state(&self) -> String {
        match &self.machine().conn {
            Conn::On { .. } => status_words(self).0,
            Conn::Connecting => "Connecting…".into(),
            Conn::Off => "Not connected".into(),
        }
    }
}

pub(super) fn title_bar(ui: &mut Ui, s: &mut Studio) {
    let dark = s.env.mode == ModeChoice::Dark;
    let mut toggle = false;
    let context = if s.laser.active { "Falcon A1".into() } else if s.preview { format!("{} mat", s.mat_name()) } else { s.paper.label() };
    let name = format!("Cameo Craft    ·    {}    ·    {context}", s.project_name());
    let title = if s.modified() { Title::unsaved(name) } else { Title::new(name) };
    let bar = TitleBar::new().title_when_native().show_titled(
        ui,
        title,
        |ui, _| s.menus.show_in_window(ui),
        |ui, _| {
            let (glyph, label) = if dark { ("sun", "Use light theme") } else { ("moon", "Use dark theme") };
            toggle |= IconButton::new(icon(glyph)).label(label).tooltip(label).show(ui).clicked();
        },
    );
    if toggle {
        s.env = appearance(if dark { Mode::Light } else { Mode::Dark });
        ui.ctx().request_repaint();
    }
    if bar.close_requested {
        if s.allow_close() {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
        } else {
            ui.ctx().request_repaint();
        }
    }
}

pub(super) fn options_bar(ui: &mut Ui, s: &mut Studio) {
    let current = if s.laser.active { 2 } else { u8::from(s.preview) };
    let mut preview = current;
    let can_switch = !s.cutting && !s.laser.busy() && !s.file_busy();
    // Keep the image label and workspace switch readable at the minimum width.
    let room = ui.available_width() / Env::of(ui).tokens.size.button;
    Bar::new(if s.preview { "Preview tools" } else { "Design tools" }, BarKind::Tool)
        .trailing(|ui, _| {
            let modes = [Entry::new(0, "Design"), Entry::new(1, "Cut Preview"), Entry::new(2, "Laser")];
            Segmented::new("Workspace", Bind::bound(&mut preview), &modes).enabled(can_switch).show(ui);
        })
        .show(ui, |ui, _| {
            if s.laser.active {
                super::laser::toolbar(ui, s);
            } else if s.preview {
                Text::new(s.machine().name()).role(TypeRole::BodyStrong).show(ui);
                Divider::vertical().show(ui);
                Text::new(s.machine_state()).shade(Shade::Muted).show(ui);
                if matches!(s.machine().conn, Conn::On { .. }) && (!s.machine().usb() || s.cutting) {
                    super::stop_button(ui, s);
                }
            } else {
                IconButton::command(icon("new_file"), Action::New).show(ui);
                IconButton::command(icon("folder_open"), Action::Open).show(ui);
                Button::command(Action::Place).icon(icon("image")).painted("Add image").variant(Variant::GHOST).show(ui);
                IconButton::command(icon("save"), Action::Save).show(ui);
                IconButton::command(icon("cameo_print"), Action::Print).show(ui);
                Divider::vertical().show(ui);
                IconButton::command(icon("scissors"), EditCommands::Cut).show(ui);
                IconButton::command(icon("copy"), EditCommands::Copy).show(ui);
                IconButton::command(icon("cameo_paste"), EditCommands::Paste).show(ui);
                Divider::vertical().show(ui);
                IconButton::command(icon("undo"), EditCommands::Undo).show(ui);
                IconButton::command(icon("redo"), EditCommands::Redo).show(ui);
                Divider::vertical().show(ui);
                IconButton::command(icon("rect_dashed"), EditCommands::SelectAll).show(ui);
                IconButton::command(icon("cameo_deselect"), Action::DeselectAll).show(ui);
                IconButton::command(icon("palette"), Action::SelectByColor).show(ui);
            }
            Divider::vertical().show(ui);
            IconButton::command(icon("zoom_out"), Action::ZoomOut).show(ui);
            IconButton::command(icon("zoom_in"), Action::ZoomIn).show(ui);
            IconButton::command(icon("maximize_2"), Action::Fit).show(ui);
            if !s.preview {
                Divider::vertical().show(ui);
                IconButton::command(icon("square_plus"), Action::Duplicate).show(ui);
                IconButton::command(icon("trash"), EditCommands::Delete).show(ui);
                IconButton::command(icon("flip_horizontal"), Action::FlipX).show(ui);
                IconButton::command(icon("flip_vertical"), Action::FlipY).show(ui);
                Divider::vertical().show(ui);
                if room < 44.0 {
                    IconButton::command(icon("scan_line"), Action::Trace).show(ui);
                } else {
                    Button::command(Action::Trace).variant(Variant::GHOST).show(ui);
                }
                if room < 40.0 {
                    IconButton::command(icon("ruler"), Action::Setup).show(ui);
                } else {
                    Button::command(Action::Setup).variant(Variant::GHOST).show(ui);
                }
            }
        });
    if preview != current {
        s.set_workspace(preview != 0, preview == 2);
        ui.ctx().request_repaint();
    }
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

pub(super) fn command_bar(ui: &mut Ui, s: &mut Studio) {
    if s.laser.active {
        Bar::new("Laser legend", BarKind::Options).show(ui, |ui, _| super::laser::legend(ui, s));
        return;
    }
    if s.preview {
        Bar::new("Cut preview legend", BarKind::Options).show(ui, |ui, _| {
            Text::new("Cut Preview").role(TypeRole::BodyStrong).show(ui);
            Divider::vertical().show(ui);
            Text::new("Red lines show cut paths. Drag to pan or scroll to zoom.").elide(Elide::End).show(ui);
        });
        return;
    }
    let mut submit = false;
    Bar::new("Command line", BarKind::Options).show(ui, |ui, _| {
        let entry = TextField::new("Command", Bind::bound(&mut s.command))
            .mono()
            .prefix("> ")
            .placeholder("Type a command")
            .tooltip("Tool name, trace, fit, zoom in, zoom out, grid, snap, front, forward, backward, back, group, ungroup, undo or redo")
            .width_chars(34)
            .submits()
            .show(ui);
        submit |= entry.submitted;
        if entry.escaped {
            s.command.clear();
        }
        Divider::vertical().show(ui);
        Text::new(s.tool.label()).role(TypeRole::BodyStrong).show(ui);
        let hint = match s.tool {
            Tool::Select => "Click a shape or drag to select. Shift adds to the selection.",
            Tool::Pan => "Drag to pan. Scroll to zoom.",
            Tool::Points => "Drag a point to move it. Click an edge to add a point. Press V to select.",
            Tool::Text => "Click on the page to place text.",
            Tool::Freehand => "Drag to draw. Hold Shift to close the path. Press V to select.",
            _ => "Drag on the page to draw. Hold Shift for equal sides.",
        };
        Text::new(hint).elide(Elide::End).shade(Shade::Muted).show(ui);
    });
    if submit && !s.command.trim().is_empty() {
        let entered = std::mem::take(&mut s.command);
        s.note.clear();
        match parse(&entered) {
            Some(Command::Tool(tool)) => s.choose_tool(tool),
            Some(Command::View(action)) => s.run(action),
            Some(Command::Undo) => s.doc.undo(),
            Some(Command::Redo) => s.doc.redo(),
            None => {
                s.note = "Enter a tool name, trace, fit, zoom, grid, snap, front, forward, backward, back, group, ungroup, undo or redo.".into();
                return;
            }
        }

    }
}

pub(super) fn status_bar(ui: &mut Ui, s: &mut Studio) {
    let count = if s.laser.active { s.doc.shapes.len() } else if s.preview { s.cut_filter.shapes(&s.doc).count() } else { s.doc.shapes.len() };
    let zoom = s.view.zoom() as f64 / crate::canvas::POINTS_PER_MM * 100.0;
    let (w, h) = s.mat_area();
    let mut snap = s.view.snap > 0.0;
    let info = if !s.note.is_empty() && s.note != s.machine_state() {
        s.note.clone()
    } else if s.laser.active {
        "381 × 305 mm  ·  Select on the bed. Shift adds shapes.".into()
    } else if s.preview {
        format!("{w:.1} × {h:.1} mm cut area")
    } else {
        format!("{}    {}", s.paper.label(), s.paper.summary())
    };
    Bar::new("Status", BarKind::Status)
        .trailing(|ui, _| {
            if s.agents.enabled() && !s.preview {
                Button::command(Action::Agents).painted(s.agents.status()).variant(Variant::GHOST).show(ui);
                Divider::vertical().show(ui);
            }
            if let Some((x, y)) = s.view.pointer {
                let cursor = if !s.preview && s.paper.inches() {
                    format!("X {:.3}   Y {:.3} in", x / 25.4, y / 25.4)
                } else {
                    format!("X {x:.1}   Y {y:.1} mm")
                };
                Text::new(cursor).role(TypeRole::Mono).show(ui);
                Divider::vertical().show(ui);
            }
            ToggleButton::new("Grid", Bind::bound(&mut s.view.show_grid)).variant(Variant::GHOST).show(ui);
            if !s.preview { ToggleButton::new("Snap 1 mm", Bind::bound(&mut snap)).variant(Variant::GHOST).show(ui); }
            Divider::vertical().show(ui);
            Text::new(format!("{zoom:.0}%")).role(TypeRole::Mono).show(ui);
        })
        .show(ui, |ui, _| {
            Text::new(if count == 1 { "1 shape".into() } else { format!("{count} shapes") }).show(ui);
            Divider::vertical().show(ui);
            Text::new(info.clone()).shade(Shade::Muted).elide(Elide::End).show(ui);
        });
    s.view.snap = if snap { 1.0 } else { 0.0 };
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
            "flip_horizontal", "flip_vertical", "image", "scan_line", "ruler",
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
        assert!(!s.file_prompt_pending());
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

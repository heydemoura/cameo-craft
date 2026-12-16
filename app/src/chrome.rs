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
use craft::ui::menu::{MenuBar, MenuItem, MenuTitle};
use craft::ui::runtime::commands::EditCommands;
use craft::ui::runtime::env::RootEnv;
use craft::ui::shell::{Title, TitleBar};
use craft::ui::style::TypeRole;
use craft::ui::text::TextField;

#[derive(Clone, Copy, Debug, PartialEq, Eq, CommandSet)]
#[command(prefix = "cameo")]
pub(super) enum Action {
    #[command(label = "Open SVG…", icon = "folder_open", default = "Cmd+O")]
    Open,
    #[command(label = "Trace image…", icon = "image")]
    Trace,
    #[command(label = "Trace for cutting")]
    TraceSelected,
    #[command(label = "Place picture or PDF for printing…", icon = "image")]
    Place,
    #[command(label = "Page Setup")]
    Setup,
    #[command(label = "Design")]
    Design,
    #[command(label = "Cut Preview")]
    Preview,
    #[command(label = "Print…", default = "Cmd+P")]
    Print,
    #[command(label = "Save print sheet as PDF…")]
    SaveSheet,
    #[command(label = "Duplicate", icon = "copy", default = "Cmd+D")]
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
    #[command(label = "Redo", edit = "redo", default = "Cmd+Y")]
    Redo,
    #[command(label = "Paste in front", default = "Cmd+Shift+V")]
    PasteInFront,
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
}

pub(super) fn appearance(mode: Mode) -> RootEnv {
    // Nord only ships a dark variant. Breeze supplies a light, cool-neutral counterpart.
    let id = if mode == Mode::Dark { "craft.nord" } else { "craft.breeze" };
    let mut env = RootEnv::new().theme(ThemeId::parse(id).unwrap()).mode(mode).density(Size::Compact);
    env.escape_leaves_fields = true;
    env
}

impl Studio {
    pub(super) fn run(&mut self, action: Action) {
        if self.preview && !matches!(action, Action::Design | Action::Preview | Action::Setup | Action::ZoomIn | Action::ZoomOut
            | Action::Fit | Action::Grid | Action::Reset | Action::Print | Action::SaveSheet) {
            return;
        }
        match action {
            Action::Open => self.ask = Some(Ask::OpenSvg),
            Action::TraceSelected => {
                self.trace_request = self.selected_picture().map(|p| TraceSource::Placed(p.id));
                return;
            }
            Action::Trace => {
                self.trace_request = Some(TraceSource::File);
                return;
            }
            Action::Place => self.ask = Some(Ask::PlacePicture),
            Action::Setup => {
                self.set_preview(false);
                if !self.preview {
                    self.reveal = Some(super::Panel::PageSetup);
                }
            }
            Action::Design => self.set_preview(false),
            Action::Preview => self.set_preview(true),
            Action::Print => self.output_sheet(false),
            Action::SaveSheet => self.output_sheet(true),
            Action::Duplicate => self.doc.duplicate_selected(),
            Action::FlipX => self.doc.mirror_selected(true),
            Action::FlipY => self.doc.mirror_selected(false),
            Action::ZoomIn => self.view.zoom_by(1.25),
            Action::ZoomOut => self.view.zoom_by(1.0 / 1.25),
            Action::Fit => self.view.refit(),
            Action::Grid => self.view.show_grid = !self.view.show_grid,
            Action::Snap => self.view.snap = if self.view.snap > 0.0 { 0.0 } else { 1.0 },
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
            Action::SelectByColor => {
                self.reveal = Some(super::Panel::Design);
                self.page = super::inspector::Page::Style;
                self.note = "Choose Fill or Line, then a colour under Select by colour.".into();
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
            Action::Ungroup => {
                if !self.doc.ungroup_selected() {
                    self.note = "The selection has no group to undo.".into();
                }
            }
        }
        self.doc.touched();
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
        if let Err(e) = r {
            self.note = e;
        }
        self.doc.touched();
    }

    fn mat_name(&self) -> &'static str {
        match self.mat {
            JobMat::M12x12 => "12 × 12 in",
            JobMat::M12x24 => "12 × 24 in",
        }
    }

    fn machine_state(&self) -> String {
        match &self.conn {
            Conn::On { .. } => status_words(self.status).0,
            Conn::Connecting => "Connecting…".into(),
            Conn::Off => "Not connected".into(),
        }
    }
}

pub(super) fn title_bar(ui: &mut Ui, s: &mut Studio) {
    let selected = !s.doc.selected.is_empty();
    let dark = s.env.mode == ModeChoice::Dark;
    let mut toggle = false;
    let context = if s.preview { format!("{} mat", s.mat_name()) } else { s.paper.label() };
    let title = Title::new(format!("Cameo Craft    ·    {context}"));
    let bar = TitleBar::new().title_when_native().show_titled(
        ui,
        title,
        |ui, _| {
            let mut menus = vec![MenuTitle::new("&File", |ui| {
                if !s.preview {
                    MenuItem::command(Action::Open).show(ui);
                    MenuItem::command(Action::Trace).show(ui);
                    MenuItem::command(Action::Place).show(ui);
                    Divider::horizontal().show(ui);
                }
                MenuItem::command(Action::Setup).enabled(!s.cutting).show(ui);
                MenuItem::command(Action::Print).enabled(s.print_job.is_none()).show(ui);
                MenuItem::command(Action::SaveSheet).enabled(s.print_job.is_none()).show(ui);
            })];
            if !s.preview {
                menus.extend([
                    MenuTitle::new("&Edit", |ui| {
                        MenuItem::command(EditCommands::Undo).enabled(s.doc.can_undo()).show(ui);
                        MenuItem::command(EditCommands::Redo).enabled(s.doc.can_redo()).show(ui);
                        Divider::horizontal().show(ui);
                        MenuItem::command(EditCommands::Cut).enabled(selected).show(ui);
                        MenuItem::command(EditCommands::Copy).enabled(selected).show(ui);
                        MenuItem::command(EditCommands::Paste).enabled(s.clipboard.can_paste()).show(ui);
                        MenuItem::command(Action::PasteInFront).enabled(s.clipboard.can_paste()).show(ui);
                        Divider::horizontal().show(ui);
                        MenuItem::command(EditCommands::SelectAll).show(ui);
                        MenuItem::command(Action::SelectByColor).show(ui);
                        MenuItem::command(Action::Duplicate).enabled(selected).show(ui);
                        MenuItem::command(EditCommands::Delete).enabled(selected).show(ui);
                        MenuItem::command(Action::FlipX).enabled(selected).show(ui);
                        MenuItem::command(Action::FlipY).enabled(selected).show(ui);
                    }),
                    MenuTitle::new("&Draw", |ui| {
                        for tool in Tool::ALL {
                            MenuItem::command(tool).check(s.tool == tool).show(ui);
                        }
                    }),
                    MenuTitle::new("&Object", |ui| {
                        for action in [Action::Front, Action::Forward, Action::Backward, Action::Back] {
                            MenuItem::command(action).enabled(selected).show(ui);
                        }
                        Divider::horizontal().show(ui);
                        MenuItem::command(Action::Group).enabled(s.doc.units().len() >= 2).show(ui);
                        MenuItem::command(Action::Ungroup).enabled(s.doc.selection().any(|x| !x.group.is_empty())).show(ui);
                    }),
                ]);
            }
            menus.push(MenuTitle::new("&View", |ui| {
                MenuItem::command(Action::Design).enabled(!s.cutting).check(!s.preview).show(ui);
                MenuItem::command(Action::Preview).check(s.preview).show(ui);
                Divider::horizontal().show(ui);
                for action in [Action::ZoomIn, Action::ZoomOut, Action::Fit] {
                    MenuItem::command(action).show(ui);
                }
                Divider::horizontal().show(ui);
                MenuItem::command(Action::Grid).check(s.view.show_grid).show(ui);
                if !s.preview { MenuItem::command(Action::Snap).check(s.view.snap > 0.0).show(ui); }
                Divider::horizontal().show(ui);
                MenuItem::command(Action::Reset).show(ui);
            }));
            MenuBar::new("Menu", menus).show(ui);
        },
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
        ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
    }
}

pub(super) fn options_bar(ui: &mut Ui, s: &mut Studio) {
    let selected = !s.doc.selected.is_empty();
    let (undo, redo) = (s.doc.can_undo(), s.doc.can_redo());
    let mut preview = s.preview;
    let can_switch = !s.cutting;
    Bar::new(if s.preview { "Preview tools" } else { "Design tools" }, BarKind::Tool)
        .trailing(|ui, _| {
            let modes = [Entry::new(false, "Design"), Entry::new(true, "Cut Preview")];
            Segmented::new("Workspace", Bind::bound(&mut preview), &modes).enabled(can_switch).show(ui);
        })
        .show(ui, |ui, _| {
            if s.preview {
                Text::new("CAMEO 5 Alpha").role(TypeRole::BodyStrong).show(ui);
                Divider::vertical().show(ui);
                Text::new(s.machine_state()).shade(Shade::Muted).show(ui);
                if matches!(s.conn, Conn::On { .. }) {
                    super::stop_button(ui, s);
                }
            } else {
                IconButton::command(icon("folder_open"), Action::Open).show(ui);
                IconButton::command(icon("image"), Action::Place).show(ui);
                let trace = if s.selected_picture().is_some() { Action::TraceSelected } else { Action::Trace };
                Button::command(trace).variant(Variant::GHOST).show(ui);
                Divider::vertical().show(ui);
                IconButton::command(icon("undo"), EditCommands::Undo).enabled(undo).show(ui);
                IconButton::command(icon("redo"), EditCommands::Redo).enabled(redo).show(ui);
                Divider::vertical().show(ui);
                IconButton::command(icon("copy"), Action::Duplicate).enabled(selected).show(ui);
                IconButton::command(icon("trash"), EditCommands::Delete).enabled(selected).show(ui);
                IconButton::command(icon("flip_horizontal"), Action::FlipX).enabled(selected).show(ui);
                IconButton::command(icon("flip_vertical"), Action::FlipY).enabled(selected).show(ui);
            }
            Divider::vertical().show(ui);
            IconButton::command(icon("zoom_out"), Action::ZoomOut).show(ui);
            IconButton::command(icon("zoom_in"), Action::ZoomIn).show(ui);
            IconButton::command(icon("maximize_2"), Action::Fit).show(ui);
            if !s.preview {
                Divider::vertical().show(ui);
                Button::command(Action::Setup).variant(Variant::GHOST).show(ui);
                Button::command(Action::Print).enabled(s.print_job.is_none()).show(ui);
            }
        });
    if preview != s.preview {
        s.set_preview(preview);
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
        "design" => Command::View(Action::Design),
        "cut preview" | "preview" => Command::View(Action::Preview),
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
            .tooltip("Tool name, fit, zoom in, zoom out, grid, snap, front, forward, backward, back, group, ungroup, undo or redo")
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
            Tool::Text => "Click on the page to place text.",
            _ => "Drag on the page to draw. Hold Shift for equal sides.",
        };
        Text::new(hint).elide(Elide::End).shade(Shade::Muted).show(ui);
    });
    if submit && !s.command.trim().is_empty() {
        let entered = std::mem::take(&mut s.command);
        s.note.clear();
        match parse(&entered) {
            Some(Command::Tool(tool)) => s.tool = tool,
            Some(Command::View(action)) => s.run(action),
            Some(Command::Undo) => s.doc.undo(),
            Some(Command::Redo) => s.doc.redo(),
            None => {
                s.note = "Enter a tool name, fit, zoom, grid, snap, front, forward, backward, back, group, ungroup, undo or redo.".into();
                return;
            }
        }

    }
}

pub(super) fn status_bar(ui: &mut Ui, s: &mut Studio) {
    let count = s.doc.shapes.len();
    let zoom = s.view.zoom() as f64 / crate::canvas::POINTS_PER_MM * 100.0;
    let (w, h) = s.mat_area();
    let mut snap = s.view.snap > 0.0;
    let info = if !s.note.is_empty() && s.note != s.machine_state() {
        s.note.clone()
    } else if s.preview {
        format!("{w:.1} × {h:.1} mm cut area")
    } else {
        format!("{}    {}", s.paper.label(), s.paper.summary())
    };
    Bar::new("Status", BarKind::Status)
        .trailing(|ui, _| {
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
    fn command_line_recognizes_every_tool_and_view_commands() {
        for tool in Tool::ALL {
            assert_eq!(parse(tool.label()), Some(Command::Tool(tool)));
        }
        assert_eq!(parse("  fIt "), Some(Command::View(Action::Fit)));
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

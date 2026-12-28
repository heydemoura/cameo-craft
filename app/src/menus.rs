//! One command tree for the macOS menu bar and the menus in the window.
use super::{Studio, Tool, about, chrome::Action};
use craft::egui::{Context, Ui};
use craft::menu::{self, CommandRef, Item, ItemKind, ItemRole, LayoutOptions, Menu, MenuBar, MenuRole, NativeMenu, Node};
use craft::ui::contract::Show as _;
use craft::ui::menu::{MenuBar as WindowBar, MenuTitle};
use craft::ui::runtime::commands::{self, EditCommands, FireSource};
use craft::ui::runtime::windows::WindowHost;

// The runtime supplies labels and shortcuts, including platform-specific bindings.
fn item(command: impl Into<CommandRef>) -> Node {
    Item::new(command, "").into()
}

fn model(preview: bool) -> MenuBar {
    use Node::Separator;
    let mut file = vec![item(Action::New), item(Action::NewWindow), item(Action::Open), item(Action::Start), item(Action::RecoverDrafts), Separator];
    if !preview { file.extend([item(Action::Import), item(Action::Place), Separator]); }
    file.extend([item(Action::Save), item(Action::SaveAs), Separator, item(Action::Setup), item(Action::Print), item(Action::SaveSheet)]);
    if !preview { file.push(item(Action::SaveSvg)); }
    file.extend([Separator, item(Action::CloseTab)]);
    let mut menus = vec![Menu::new("File", file).role(MenuRole::File)];
    if !preview {
        menus.push(
            Menu::new(
                "Edit",
                vec![
                    item(EditCommands::Undo),
                    item(EditCommands::Redo),
                    Separator,
                    item(EditCommands::Cut),
                    item(EditCommands::Copy),
                    item(EditCommands::Paste),
                    item(Action::PasteInFront),
                    Separator,
                    item(EditCommands::SelectAll),
                    item(Action::DeselectAll),
                    item(Action::SelectByColor),
                    item(Action::Duplicate),
                    item(EditCommands::Delete),
                    item(Action::FlipX),
                    item(Action::FlipY),
                ],
            )
            .role(MenuRole::Edit),
        );
        menus.push(Menu::new("Draw", Tool::ALL.into_iter().map(item).collect()));
        menus.push(Menu::new(
            "Object",
            vec![
                item(Action::Front),
                item(Action::Forward),
                item(Action::Backward),
                item(Action::Back),
                Separator,
                item(Action::Group),
                item(Action::Ungroup),
                item(Action::EditGroup),
                item(Action::LeaveGroup),
                Separator,
                item(Action::Trace),
            ],
        ));
    }
    let mut view = vec![
        item(Action::Design),
        item(Action::Preview),
        item(Action::Laser),
        Separator,
        item(Action::ZoomIn),
        item(Action::ZoomOut),
        item(Action::Fit),
        Separator,
        item(Action::Grid),
    ];
    if !preview {
        view.push(item(Action::Snap));
    }
    view.extend([Separator, item(Action::NextTab), item(Action::PreviousTab), Separator, item(Action::Reset)]);
    if !preview { view.extend([Separator, item(Action::Agents)]); }
    menus.push(Menu::new("View", view).role(MenuRole::View));
    menus.push(Menu::new("Help", vec![item(Action::Experiments), item(Action::Updates), Separator, item(Action::About).role(ItemRole::About)]).role(MenuRole::Help));
    MenuBar::new(menus)
}

fn mac_layout(bar: &MenuBar) -> menu::Layout {
    menu::mac_layout(bar, &LayoutOptions::new(about::APP_NAME))
}

#[derive(Default)]
pub(super) struct Menus {
    bar: MenuBar,
    preview: bool,
    native: Option<NativeMenu>,
}

impl Menus {
    // Called in the app creator, after winit has installed its default menu.
    pub(super) fn install(&mut self, ctx: &Context) {
        self.refresh(ctx, false);
        if cfg!(target_os = "macos") {
            self.native = menu::mac::install(ctx, &mac_layout(&self.bar).bar);
        }
    }

    fn refresh(&mut self, ctx: &Context, preview: bool) {
        if self.bar.menus.is_empty() || preview != self.preview {
            self.bar = model(preview);
            self.preview = preview;
        }
        for node in self.bar.menus.iter_mut().flat_map(|m| &mut m.children) {
            if let Node::Item(it) = node {
                let resolved = commands::resolve(ctx, it.command.clone());
                if it.label != resolved.label.as_ref() {
                    it.label = resolved.label.to_string();
                }
                it.shortcut = resolved.chord;
                it.enabled = resolved.enabled;
                it.kind = resolved.checked.map_or(ItemKind::Plain, ItemKind::Check);
            }
        }
    }

    pub(super) fn show_in_window(&self, ui: &mut Ui) {
        if self.native.is_some() {
            return;
        }
        // If AppKit declined installation, override Craft's default of hiding the
        // in-window menu on macOS. An app must always have one working menu bar.
        let titles = self.bar.menus.iter().map(|m| MenuTitle::new(format!("&{}", m.title), |ui| menu::context::rows(ui, &m.children))).collect();
        WindowBar::new("Menu", titles).in_view(true).show(ui);
    }
}

impl Studio {
    pub(super) fn poll_menus(&mut self, ctx: &Context) {
        let modal = self.file_busy() || self.prompt_pending() || self.recovery.showing() || !self.dialogs_host.is_empty();
        if let Some(native) = &mut self.menus.native {
            native.poll(ctx);
            native.set_gate(menu::Gate::default().modal(modal).text_editing(WindowHost::of(ctx).typing()));
            for command in native.take_clicks(ctx) {
                // A focused field gets first refusal, just as with an in-window menu.
                commands::fire(ctx, command, FireSource::Menu);
            }
        }
        self.menus.refresh(ctx, self.preview);
        let Menus { bar, native, .. } = &mut self.menus;
        if let Some(native) = native {
            native.sync_with(bar, || mac_layout(bar));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Ask;

    #[test]
    fn experimental_checks_are_available_in_both_workspaces_and_menus() {
        for preview in [false, true] {
            let bar = model(preview);
            for menu in [&bar, &mac_layout(&bar).bar] {
                assert!(menu.menu(MenuRole::Help).unwrap().children.iter()
                    .any(|node| matches!(node, Node::Item(it) if it.command == Action::Experiments.into())));
            }
            let mut studio = Studio::new();
            studio.set_preview(preview);
            studio.run(Action::Experiments);
            assert!(studio.experiments.open);
            assert_eq!(studio.preview, preview);
            assert!(!studio.cutting && studio.confirm.is_none());
        }
    }

    #[test]
    fn new_window_is_in_both_file_menus_even_during_cut_preview() {
        for preview in [false, true] {
            let bar = model(preview);
            for bar in [&bar, &mac_layout(&bar).bar] {
                let file = &bar.menu(MenuRole::File).unwrap().children;
                assert!(matches!(&file[0], Node::Item(it) if it.command == Action::New.into()));
                assert!(matches!(&file[1], Node::Item(it) if it.command == Action::NewWindow.into()));
            }
        }
    }

    #[test]
    fn mac_menu_includes_design_commands_and_keeps_help_and_window() {
        let design = model(false);
        let mac = mac_layout(&design).bar;
        let titles: Vec<_> = mac.menus.iter().map(|m| m.title.as_str()).collect();
        assert_eq!(titles, ["Cameo Craft", "File", "Edit", "Draw", "Object", "View", "Window", "Help"]);
        for item in design.items() {
            assert!(mac.find(&item.command).is_some(), "missing {:?}", item.command);
        }
        assert!(
            mac.menu(MenuRole::File).unwrap().children.iter().any(|node| matches!(node, Node::Item(it) if it.command == Action::Place.into()))
        );
        assert!(
            mac.menu(MenuRole::App).unwrap().children.iter().any(|node| matches!(node, Node::Item(it) if it.command == Action::About.into()))
        );
        for tool in Tool::ALL {
            assert!(mac.find(&tool.into()).is_some());
        }
    }

    #[test]
    fn preview_hides_import_and_editing_without_losing_the_way_back() {
        let bar = mac_layout(&model(true)).bar;
        assert!(bar.menu(MenuRole::Edit).is_none());
        for action in [Action::Place, Action::Trace, Action::Import, Action::Group, Action::Snap] {
            assert!(bar.find(&action.into()).is_none());
        }
        for action in [Action::Design, Action::Print, Action::Grid, Action::About, Action::New, Action::Open, Action::Start, Action::CloseTab, Action::NextTab] {
            assert!(bar.find(&action.into()).is_some());
        }
        let mut studio = Studio::new();
        studio.set_preview(true);
        studio.run(Action::Place);
        assert!(studio.ask.is_none());
        studio.command_input();
        assert_eq!(studio.command_states.get(&Action::Preview.into()).unwrap().is_checked(), Some(true));
        studio.run(Action::Design);
        studio.run(Action::Place);
        assert_eq!(studio.ask, Some(Ask::PlacePicture));
    }
}

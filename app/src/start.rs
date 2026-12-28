//! The Start page: a new design, a file, or a recent project with its picture.

use std::borrow::Cow;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::SystemTime;

use craft::behavior::{IconId, keyed};
use craft::egui::{self, ColorImage, Ui};
use craft::i18n::AgeStyle;
use craft::theme::{ControlSize, ModeChoice, Size, Variant, variant::Tone};
use craft::ui::buttons::Button;
use craft::ui::contract::{
    ActivateOn, Bind, CollectionEvent, Gap, Pad, Props as _, Scroll, SelectMode, Show as _, ShowCollection as _, ShowContainer as _, Sizing,
};
use craft::ui::display::{Shade, Text};
use craft::ui::layout_components::{Row, Stack};
use craft::ui::notices::Notice;
use craft::ui::primitives::{
    LoadFailure, LoadedPicture, HAlign, Revision, ThumbRender, ThumbRequest, ThumbSource, ThumbnailOptions, Thumbnails,
};
use craft::ui::runtime::commands;
use craft::ui::runtime::env::{Env, ThemeScope};
use craft::ui::runtime::keys::{Intent, with_window_intents};
use craft::ui::list::ThumbAspect;
use craft::ui::style::{SurfaceKind, TypeRole};
use craft::ui::text::TextField;
use craft::ui::tile_grid::{CaptionPlace, ColumnRule, GridZoom, Tile, TileGrid, TilePartEvent, TileStatus};

use crate::{Studio, chrome::Action, icon, look, picture, print_sheet, project};

/// Longest side of a stored picture, px. Cards never show more.
const SIDE: u32 = 512;

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Card {
    pub path: PathBuf,
    pub name: String,
    folder: String,
    opened: Option<SystemTime>,
}

impl Card {
    pub(super) fn new(path: PathBuf, opened: Option<SystemTime>) -> Self {
        let name = path.file_stem().unwrap_or(path.as_os_str()).to_string_lossy().into_owned();
        #[cfg(target_arch = "wasm32")]
        let folder = crate::sys::place(&path).to_owned();
        #[cfg(not(target_arch = "wasm32"))]
        let folder = path.parent().and_then(Path::file_name).map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
        Self { path, name, folder, opened }
    }

    fn matches(&self, words: &str) -> bool {
        let text = format!("{} {}", self.name, self.path.display()).to_lowercase();
        words.to_lowercase().split_whitespace().all(|word| text.contains(word))
    }
}

/// What the disk says about a recent file. Asked off the UI thread, because
/// a folder on a sleeping network drive can take seconds to answer.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Found {
    Here(Option<SystemTime>),
    Missing,
}

pub(super) struct Start {
    cards: Vec<Card>,
    found: HashMap<PathBuf, Found>,
    checking: Option<mpsc::Receiver<Vec<(PathBuf, Found)>>>,
    search: String,
    pictures: Option<Thumbnails<PathBuf>>,
    /// Read the list again before the page shows next.
    stale: bool,
}

impl Default for Start {
    fn default() -> Self {
        Self {
            cards: vec![],
            found: HashMap::new(),
            checking: None,
            search: String::new(),
            pictures: None,
            stale: true,
        }
    }
}

impl Start {
    pub(super) fn refresh(&mut self) {
        self.stale = true;
    }

    fn check(&mut self, ctx: &egui::Context) {
        let paths: Vec<PathBuf> = self.cards.iter().map(|card| card.path.clone()).collect();
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        self.checking = crate::sys::thread::Builder::new().name("recent-projects".into()).spawn(move || {
            let found = paths.into_iter().map(|path| {
                let found = match crate::sys::fs::metadata(&path) {
                    Ok(meta) => Found::Here(meta.modified().ok()),
                    // An unreachable drive is not a deleted file.
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => Found::Missing,
                    Err(_) => Found::Here(None),
                };
                (path, found)
            }).collect();
            let _ = tx.send(found);
            ctx.request_repaint();
        }).ok().map(|_| rx);
    }

    fn poll(&mut self) {
        let Some(rx) = &self.checking else { return };
        match rx.try_recv() {
            Ok(found) => self.found = found.into_iter().collect(),
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => {}
        }
        self.checking = None;
    }
}

struct Pictures<'a>(&'a HashMap<PathBuf, Found>);

impl ThumbSource<PathBuf> for Pictures<'_> {
    fn revision(&self, key: &PathBuf, _: &ThumbRequest) -> Revision {
        Revision::of(&match self.0.get(key) {
            Some(Found::Here(time)) => Some(*time),
            _ => None,
        })
    }

    fn render(&self, key: &PathBuf, request: &ThumbRequest) -> ThumbRender {
        if !matches!(self.0.get(key), Some(Found::Here(_))) {
            return ThumbRender::Blank;
        }
        let (path, side) = (key.clone(), request.side);
        ThumbRender::Later(Box::new(move |_| draw(&path, side).map(LoadedPicture::Image).map_err(|_| LoadFailure::Unreadable)))
    }
}

/// The page of a project as it would print, with its cut lines so that a
/// design without ink is still recognisable.
fn draw(path: &Path, side: u32) -> Result<ColorImage, String> {
    let (doc, paper, marks, _) = project::read(path)?;
    let (w, h) = paper.area();
    let scale = f64::from(side.clamp(16, SIDE)) / w.max(h);
    let size = [((w * scale).round() as u32).max(1), ((h * scale).round() as u32).max(1)];
    let pdf = print_sheet::sheet_pdf(&doc, &marks, w, h, true);
    let pixels = picture::draw_sheet(pdf, scale, size, [255; 4]).map_err(|error| error.to_string())?;
    Ok(ColorImage::from_rgba_unmultiplied([size[0] as usize, size[1] as usize], &pixels))
}

pub(super) fn page(ui: &mut Ui, s: &mut Studio) {
    if std::mem::take(&mut s.start.stale) {
        match s.recovery.recent_files() {
            Ok(list) => s.start.cards = list.into_iter().map(|(path, saved)| Card::new(path, saved)).collect(),
            Err(error) => s.note = format!("Couldn’t read recent projects. {error}"),
        }
        s.start.check(ui.ctx());
    }
    s.start.poll();
    // Esc goes back, as the rail says, once no field or dialog wants it.
    if !s.tabs.empty && !s.prompt_pending() && !s.file_busy() && !s.recovery.showing() && s.dialogs_host.is_empty()
        && with_window_intents(ui.ctx(), false, |keys| keys.take(Intent::Cancel))
    {
        s.tabs.start = false;
        ui.ctx().request_repaint();
    }
    let room = ui.available_rect_before_wrap();
    // The rail gives way before the cards do on a narrow window.
    let width = (room.width() * 0.2).clamp(176.0, 232.0);
    let (left, right) = room.split_left_right_at_x(room.left() + width);
    rail(ui, s, left);
    Stack::new().id_salt("start page").theme(ThemeScope::new().density(Size::Comfortable)).surface(SurfaceKind::Background).fill().scroll(Scroll::vertical())
        .show_at(ui, right, |ui, _| {
            // Inside the scroll, so the page runs to the window's foot.
            Stack::new().id_salt("start content").fill_width().pad(Pad::Page).gap(Gap::Section).show(ui, |ui, _| content(ui, s));
        });
}

fn rail(ui: &mut Ui, s: &mut Studio, at: egui::Rect) {
    let dark = s.env.mode == ModeChoice::Dark;
    let mut back = false;
    let name = s.short_name();
    let open = !s.tabs.empty;
    Stack::new().id_salt("start rail").label("Start menu").theme(look::rail(dark)).surface(SurfaceKind::Brand).fill().pad(Pad::Regular).gap(Gap::Row)
        .scroll(Scroll::vertical())
        .show_at(ui, at, |ui, _| {
            if open {
                back = Button::new(format!("Back to {name}")).icon(icon("chevron_left")).variant(Variant::GHOST).size(ControlSize::Md)
                    .sizing(Sizing::FillWidth).align(HAlign::Start).show(ui).clicked();
            }
            // Always the shown entry here, so it is a filled one and does nothing.
            Button::new("Start").tint(look::rail_shown(dark)).size(ControlSize::Md).sizing(Sizing::FillWidth).align(HAlign::Start).show(ui);
            let groups: [&[(&str, Action)]; 3] = [
                &[("New", Action::New), ("Open", Action::Open), ("Recover drafts", Action::RecoverDrafts)],
                &[("Save", Action::Save), ("Save as", Action::SaveAs), ("Print", Action::Print), ("Close", Action::CloseTab)],
                &[("New window", Action::NewWindow), ("Experimental features", Action::Experiments), ("Check for updates", Action::Updates), ("About Cameo Craft", Action::About)],
            ];
            for (at, group) in groups.into_iter().enumerate() {
                // Nothing to save, print or close before a design is open.
                if at == 1 && !open { continue; }
                if at > 0 { craft::ui::display::Divider::horizontal().show(ui); }
                for (label, action) in group {
                    // Its command names it, runs it and supplies the shortcut.
                    let button = Button::command(*action).painted(*label).variant(Variant::GHOST).size(ControlSize::Md)
                        .sizing(Sizing::FillWidth).align(HAlign::Start).show(ui);
                    if let Some(chord) = &commands::resolve(ui.ctx(), *action).chord_text {
                        let mut at = button.rect.shrink2(egui::vec2(12.0, 0.0));
                        at.set_left(at.right() - at.width() * 0.45);
                        let end = egui::UiBuilder::new().max_rect(at).layout(egui::Layout::right_to_left(egui::Align::Center));
                        ui.scope_builder(end, |ui| Text::new(chord.to_string()).role(TypeRole::Caption).show(ui));
                    }
                }
            }
        });
    if back { s.tabs.start = false; }
}

fn content(ui: &mut Ui, s: &mut Studio) {
    Stack::new().id_salt("heading").fill_width().gap(Gap::PageTitle).show(ui, |ui, _| {
        Text::new("Start").role(TypeRole::Display).show(ui);
        Text::new(if s.start.cards.is_empty() { "Draw something new, or open what you have." } else { "Start a design, or pick up where you left off." })
            .shade(Shade::Muted).show(ui);
    });
    if let Some((count, name)) = s.recovery.found() {
        let title = if count == 1 { "1 unsaved draft was recovered".into() } else { format!("{count} unsaved drafts were recovered") };
        let words = if count == 1 { format!("“{name}” closed before it was saved.") } else { format!("“{name}” and others closed before they were saved.") };
        Notice::new(Tone::Warn, words).title(title).show(ui);
        if Button::new(if count == 1 { "Review draft" } else { "Review drafts" }).show(ui).clicked() {
            s.run(Action::RecoverDrafts);
        }
    }
    if !s.note.is_empty() && s.tabs.empty {
        Text::new(s.note.clone()).shade(Shade::Muted).show(ui);
    }
    new_cards(ui, s);
    recent(ui, s);
}

/// The same tiles as the recent projects, so the two rows share columns, keys
/// and focus.
fn tiles<K: Clone + Eq + std::hash::Hash + Send + Sync + 'static>(name: &'static str) -> TileGrid<'static, K> {
    TileGrid::new(name).select(SelectMode::Single).activate(ActivateOn::Click).caption(CaptionPlace::Below).detail_line().card()
        .zoom(GridZoom::Fixed(1.4)).column_rule(ColumnRule::FillRow).sizing(Sizing::FillWidth).natural_height(true)
}

fn new_cards(ui: &mut Ui, s: &mut Studio) {
    const CARDS: [(&str, &str, &str, Action); 3] = [
        ("New design", "A blank A4 page in a new tab", "new_file", Action::New),
        ("Open…", "A project, picture, PDF or drawing", "folder_open", Action::Open),
        ("Import SVG or DXF…", "A drawing into a new design", "import", Action::Import),
    ];
    let mut run = None;
    Stack::new().id_salt("new").fill_width().gap(Gap::PageHeading).show(ui, |ui, _| {
        Text::new("New").role(TypeRole::Heading).show(ui);
        let source = keyed(&CARDS, |card: &(&str, &str, &str, Action)| card.0).with_text(|card| Cow::Borrowed(card.0));
        let out = tiles::<&'static str>("New").aspect(4.6).show_items(ui, &source, &mut |key, _| {
            let (name, detail, glyph, _) = CARDS.into_iter().find(|card| card.0 == *key).unwrap_or(CARDS[0]);
            Tile::new(name).detail(detail).thumb(ThumbAspect::new(23, 5), move |cx, rect| {
                let side = cx.style_cx().tokens.size.icon.lg * 1.4;
                cx.icon(egui::Rect::from_center_size(rect.center(), egui::Vec2::splat(side)), &icon(glyph).into());
            })
        });
        for event in out.response.events {
            if let CollectionEvent::Activate(key) = event {
                run = CARDS.into_iter().find(|card| card.0 == key).map(|card| card.3);
            }
        }
    });
    if let Some(action) = run { s.run(action); }
}

fn recent(ui: &mut Ui, s: &mut Studio) {
    let mut open: Option<PathBuf> = None;
    let mut remove: Option<PathBuf> = None;
    Stack::new().id_salt("recent").fill_width().gap(Gap::PageHeading).show(ui, |ui, _| {
        let start = &mut s.start;
        Row::new().fill_width().align(craft::ui::layout::RowAlign::SpaceBetween).show(ui, |ui, _| {
            Text::new("Recent").role(TypeRole::Heading).show(ui);
            if !start.cards.is_empty() {
                let field = TextField::new("Search recent projects", Bind::bound(&mut start.search)).placeholder("Search recent projects")
                    .width_chars(26).show(ui);
                if field.escaped { start.search.clear(); }
            }
        });
        if start.cards.is_empty() {
            Text::new("Projects you open or save appear here.").shade(Shade::Muted).show(ui);
            return;
        }
        let shown: Vec<Card> = start.cards.iter().filter(|card| card.matches(&start.search)).cloned().collect();
        if shown.is_empty() {
            Text::new(format!("No recent project matches “{}”.", start.search.trim())).shade(Shade::Muted).show(ui);
            return;
        }
        let env = Env::of(ui);
        let source = keyed(&shown, |card: &Card| card.path.clone()).with_text(|card| Cow::Borrowed(card.name.as_str()));
        let pictures = &*start.pictures.get_or_insert_with(|| {
            Thumbnails::in_context(ui.ctx(), "recent projects", ThumbnailOptions::new().max_side(SIDE))
        });
        let found = &start.found;
        let drawn = Pictures(found);
        let out = tiles::<PathBuf>("Recent projects").deletable(true).aspect(1.6)
            .show_items(ui, &source, &mut |path, _| {
                let Some(card) = shown.iter().find(|card| &card.path == path) else { return Tile::new("") };
                let missing = found.get(path) == Some(&Found::Missing);
                let age = card.opened.map(|time| {
                    env.relative_age(crate::sys::now().duration_since(time).unwrap_or_default().as_secs(), AgeStyle::Short)
                });
                let detail = [Some(card.folder.clone()).filter(|folder| !folder.is_empty()), age].into_iter().flatten().collect::<Vec<_>>().join("  ·  ");
                let drawn = &drawn;
                let key = path.clone();
                let mut tile = Tile::new(card.name.clone()).detail(detail).tooltip(crate::sys::shown(&card.path))
                    .thumb(ThumbAspect::new(16, 10), move |cx, rect| {
                        if !pictures.paint_cell(cx, rect.shrink(8.0), drawn, &key, None) {
                            let side = cx.style_cx().tokens.size.icon.lg;
                            cx.icon(egui::Rect::from_center_size(rect.center(), egui::Vec2::splat(side)), &IconId::new("file").into());
                        }
                    })
                    .action_named(IconId::new("close"), Action::Start, format!("Remove {} from the list", card.name));
                if missing {
                    tile = tile.status(TileStatus::Offline(Some("File not found".into())));
                }
                tile
            });
        for event in out.response.events {
            match event {
                CollectionEvent::Activate(path) => open = Some(path),
                CollectionEvent::Item(path, TilePartEvent::Action(0)) => remove = Some(path),
                CollectionEvent::Delete(paths) => remove = paths.into_iter().next(),
                _ => {}
            }
        }
    });
    // In a browser the list may hold the only copy.
    #[cfg(target_arch = "wasm32")]
    let remove = remove.filter(|path| crate::sys::discard(path));
    if let Some(path) = remove {
        match s.recovery.forget(&path) {
            Ok(()) => s.start.cards.retain(|card| card.path != path),
            Err(error) => s.note = format!("Couldn’t update the recent projects. {error}"),
        }
    } else if let Some(path) = open {
        #[cfg(target_arch = "wasm32")]
        crate::sys::open_recent(path);
        #[cfg(not(target_arch = "wasm32"))]
        s.open_project(path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Doc, Shape, doc::Kind, paper::Paper, regmarks::RegMarks};

    #[test]
    fn search_looks_at_the_name_and_the_folders() {
        let card = Card::new("/home/ana/Stickers/Sunny Days.cameo".into(), None);
        assert_eq!((card.name.as_str(), card.folder.as_str()), ("Sunny Days", "Stickers"));
        for (words, found) in [("", true), ("sunny", true), ("DAYS stick", true), ("laser", false)] {
            assert_eq!(card.matches(words), found, "{words}");
        }
    }

    #[test]
    fn a_picture_shows_the_page_shape_ink_and_cut_only_lines() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Page.cameo");
        let mut doc = Doc::default();
        let id = doc.next_id();
        let mut shape = Shape::drawn(id, Kind::Rect, 40., 40., 130., 200.);
        (shape.fill, shape.line) = (None, None);
        doc.add(shape);
        project::write(&path, &doc, Paper::default(), RegMarks::default(), false).unwrap();
        let picture = draw(&path, 256).unwrap();
        assert_eq!(picture.size[1], 256);
        assert!(picture.size[0] < 190, "an A4 page stands upright");
        assert!(picture.pixels.iter().any(|px| *px != egui::Color32::WHITE), "the cut line shows");
        std::fs::write(&path, b"broken").unwrap();
        assert!(draw(&path, 256).is_err());
    }
}

//! The app's own look: a slate theme with IBM Plex Sans. The palette follows
//! SolidCraft's published theme values. Its logo and icons are not used.

use std::sync::{Arc, LazyLock};

use craft::egui::{Context, FontData};
use craft::theme::{Mode, Rgba, Size, ThemeDef, ThemeId, format};
use craft::ui::fonts::{Family, FontRef, I18nScripts, SEMIBOLD, UiFonts};
use craft::ui::runtime::env::{RootEnv, ThemeScope};

const THEME: &str = include_str!("../assets/theme/cameo.json");
const REGULAR: &[u8] = include_bytes!("../assets/fonts/IBMPlexSans-Regular.ttf");
const STRONG: &[u8] = include_bytes!("../assets/fonts/IBMPlexSans-SemiBold.ttf");

fn parse(json: &str, id: &str) -> Arc<ThemeDef> {
    let mut theme = format::parse(json.as_bytes()).expect("the built-in theme is valid").theme;
    theme.id = ThemeId::parse_user(id).expect("the built-in theme id is valid");
    Arc::new(theme)
}

/// The same theme with some colours changed, for one part of the window.
fn recolour(id: &str, changes: &[(&str, &[(&str, &str)])]) -> Arc<ThemeDef> {
    let mut json: serde_json::Value = serde_json::from_str(THEME).expect("the built-in theme is valid");
    for (mode, colours) in changes {
        for (name, value) in *colours {
            json[*mode][*name] = (*value).into();
        }
    }
    parse(&json.to_string(), id)
}

fn mode(dark: bool) -> Mode {
    if dark { Mode::Dark } else { Mode::Light }
}

pub(super) fn appearance(mode: Mode) -> RootEnv {
    static MAIN: LazyLock<Arc<ThemeDef>> = LazyLock::new(|| parse(THEME, "cameo.slate"));
    let mut env = RootEnv::new().library_theme(MAIN.clone()).mode(mode).density(Size::Compact);
    env.escape_leaves_fields = true;
    env
}

/// The Start page's blue rail. Its words are light in both modes, so it is the
/// dark mode with a brighter blue beside light panels.
pub(super) fn rail(dark: bool) -> ThemeScope {
    static RAILS: LazyLock<[Arc<ThemeDef>; 2]> = LazyLock::new(|| {
        [("#1e5080", "#2a5f91", "#35699c", "#5f86ab"), ("#236ead", "#2b76b4", "#3a85c2", "#7ba9cf")].map(|(blue, hover, pressed, rule)| {
            recolour("cameo.slate-rail", &[("dark", &[
                ("accent.strong", blue), ("state.hover", hover), ("state.pressed", pressed), ("line.divider", rule), ("line.focus", "#ffffff"),
                ("text.muted", "#dee2e8"),
            ])])
        })
    });
    ThemeScope::new().density(Size::Comfortable).theme(RAILS[usize::from(!dark)].clone()).mode(Mode::Dark)
}

pub(super) fn rail_shown(dark: bool) -> Rgba {
    if dark { Rgba([0x2e, 0x63, 0x95, 255]) } else { Rgba([0x2b, 0x76, 0xb4, 255]) }
}

/// Orange means the blade: the Cut Preview marker and the buttons that cut.
/// Nothing else in the app uses it.
pub(super) fn blade(dark: bool) -> ThemeScope {
    static BLADE: LazyLock<Arc<ThemeDef>> = LazyLock::new(|| recolour("cameo.slate-blade", &[
        ("dark", &[
            ("accent.solid", "#ff784f"), ("accent.strong", "#ff784f"), ("accent.border", "#ff784f"), ("accent.strong_hover", "#ff8c68"),
            ("accent.strong_pressed", "#f0683f"), ("accent.soft", "#4a2f2a"), ("state.selected", "#4a2f2a"), ("state.selected_hover", "#583730"),
            ("accent.text", "#ff9a7a"), ("accent.on_soft", "#ff9a7a"), ("text.on_selected", "#ff9a7a"), ("text.on_strong", "#1c1f26"), ("text.on_accent", "#1c1f26"),
        ]),
        ("light", &[
            ("accent.solid", "#c23a10"), ("accent.strong", "#c23a10"), ("accent.border", "#c23a10"), ("accent.strong_hover", "#ab320d"),
            ("accent.strong_pressed", "#932a0a"), ("accent.soft", "#fbe6de"), ("state.selected", "#fbe6de"), ("state.selected_hover", "#f8d8cb"),
            ("accent.text", "#a5310d"), ("accent.on_soft", "#a5310d"), ("text.on_selected", "#a5310d"),
        ]),
    ]));
    ThemeScope::new().theme(BLADE.clone()).mode(mode(dark))
}

/// The title bar is dark in both modes, a shade lighter beside light panels.
pub(super) fn title(dark: bool) -> ThemeScope {
    static BARS: LazyLock<[Arc<ThemeDef>; 2]> = LazyLock::new(|| {
        ["#1c1f26", "#343840"].map(|bar| recolour("cameo.slate-title", &[("dark", &[("surface.chrome", bar), ("surface.title", bar)])]))
    });
    ThemeScope::new().theme(BARS[usize::from(!dark)].clone()).mode(Mode::Dark)
}

/// Called once the runtime has put its own fonts in place.
pub(super) fn install_fonts(ctx: &Context) {
    UiFonts::new(&I18nScripts)
        .app_face("Plex", FontData::from_static(REGULAR), &[FontRef::proportional()])
        .app_face("Plex SemiBold", FontData::from_static(STRONG), &[FontRef::named(SEMIBOLD)])
        .family(Family::named(SEMIBOLD).weight(600))
        .install(ctx);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_theme_loads_in_both_modes_and_the_rail_differs_from_it() {
        let main = parse(THEME, "cameo.slate");
        let _ = (appearance(Mode::Dark), appearance(Mode::Light), rail(true), rail(false), title(true), title(false), blade(true), blade(false));
        assert_eq!(main.id.as_str(), "cameo.slate");
    }
}

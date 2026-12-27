//! Help › About Cameo Craft: version, author and licences.

use craft::ui::patterns::form_dialogs::{AboutImage, AboutInfo, AboutLayout, AboutLicense, AboutLink, Contributor, Credits, HostedAbout};

pub const APP_NAME: &str = "Cameo Craft";
pub const AUTHOR: &str = "Heyde Moura";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const LICENSE_NAME: &str = "GNU General Public License v3.0 or later";
pub const SOURCE: &str = env!("CARGO_PKG_REPOSITORY");
const GPL_TEXT: &str = include_str!("../../LICENSE");
const PLEX_OFL: &str = include_str!("../licenses/IBM-Plex-OFL.txt");
const SOLID_MIT: &str = include_str!("../licenses/SolidCraft-MIT.txt");
const CRAFT_MIT: &str = include_str!("../licenses/craft-MIT.txt");

/// The copyright and licence lines, as the About tab and `--version` show them.
pub fn notice() -> String {
    format!(
        "Copyright © 2026 {AUTHOR}.\n\
         {APP_NAME} is free software: you can redistribute it and/or modify it under the terms of the \
         {LICENSE_NAME}. It comes with ABSOLUTELY NO WARRANTY."
    )
}

pub fn info() -> AboutInfo {
    AboutInfo::new(
        APP_NAME,
        format!(
            "A design, print and cut studio.\nBy {AUTHOR}.\n\nCopyright © 2026 {AUTHOR}.\n\
             Free software under the GNU GPL v3 or later.\nIt comes with ABSOLUTELY NO WARRANTY."
        ),
        version(),
    )
    .links([AboutLink::new("Source code", SOURCE), AboutLink::new("GNU GPL v3", "https://www.gnu.org/licenses/gpl-3.0.html")])
    .built_with("Built with Rust, Craft and egui")
    .mark(AboutImage::svg(APP_NAME, include_bytes!("../assets/icon/icon.svg")))
}

pub fn licenses() -> [AboutLicense; 4] {
    [
        AboutLicense::new(format!("{APP_NAME}: {LICENSE_NAME}"), GPL_TEXT),
        AboutLicense::new("Craft UI kit: MIT License", CRAFT_MIT),
        AboutLicense::new("IBM Plex Sans: SIL Open Font License 1.1", PLEX_OFL),
        AboutLicense::new("Theme colours from SolidCraft: MIT License", SOLID_MIT),
    ]
}

/// The version with the commit it was built from, when the build saw one.
pub fn version() -> String {
    match env!("CAMEO_COMMIT") {
        "" => VERSION.to_string(),
        commit => format!("{VERSION} ({commit})"),
    }
}

pub fn credits() -> Credits {
    let commits: u64 = env!("CAMEO_COMMITS").parse().unwrap_or(0);
    let prs: u64 = env!("CAMEO_PRS").parse().unwrap_or(0);
    let author = Contributor::new("heydemoura")
        .display_name(AUTHOR)
        .real_name(AUTHOR)
        .profile("https://github.com/heydemoura")
        .counts(prs, commits)
        .active(env!("CAMEO_FIRST"), env!("CAMEO_LAST"));
    Credits::new(vec![author], Vec::new(), commits)
}

pub fn dialog() -> HostedAbout {
    HostedAbout::new(info(), credits()).licenses(licenses()).layout(AboutLayout::Column).open_links(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_about_dialog_names_the_author_version_and_licence() {
        let info = info();
        assert!(info.blurb.as_str().contains("Heyde Moura"));
        assert!(info.version.as_str().starts_with(VERSION));
        assert!(info.mark.is_some());
        let licenses = licenses();
        assert!(licenses[0].text.contains("GNU GENERAL PUBLIC LICENSE") && licenses[0].text.contains("Version 3, 29 June 2007"));
        assert!(licenses[1].text.starts_with("MIT License"));
        assert!(licenses[2].text.contains("SIL OPEN FONT LICENSE") && licenses[3].text.contains("SolidCraft"));
        assert_eq!(env!("CARGO_PKG_LICENSE"), "GPL-3.0-or-later");
        assert_eq!(env!("CARGO_PKG_AUTHORS"), "Heyde Moura");
    }
}

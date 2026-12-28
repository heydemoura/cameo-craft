//! What GitHub has published, and whether this copy can use it.

use craft::update::{Http, Release, http::Fetched, release, version};

pub(super) const REPO: &str = "heydemoura/cameo-craft";

/// A release newer than the running app.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Found {
    pub version: String,
    /// The first paragraph of the release notes, without its Markdown.
    pub summary: String,
    /// The release's page on GitHub.
    pub page: String,
    /// The download for this computer. None when releases have no build for it.
    pub package: Option<release::Asset>,
}

/// The package names that `.github/workflows/release.yml` publishes.
fn package_name() -> Option<&'static str> {
    use craft::update::{Arch, Os, Platform};
    // An Intel copy under Rosetta counts as Apple silicon and moves to the native build.
    match Platform::current()? {
        Platform { os: Os::Linux, arch: Arch::X64 } => Some("Cameo-Craft-linux-x86_64.tar.gz"),
        Platform { os: Os::Windows, arch: Arch::X64 } => Some("Cameo-Craft-windows-x86_64.zip"),
        Platform { os: Os::MacOs, arch: Arch::Arm64 } => Some("Cameo-Craft-macos-arm64.zip"),
        Platform { os: Os::MacOs, arch: Arch::X64 } => Some("Cameo-Craft-macos-x86_64.zip"),
        _ => None,
    }
}

pub(super) fn client() -> Result<Http, String> {
    // Names the product and nothing about the person using it.
    Http::new(concat!("CameoCraft/", env!("CARGO_PKG_VERSION")))
}

/// The latest stable release when it is newer than `running`.
pub(super) fn latest(http: &Http, running: &str) -> Result<Option<Found>, String> {
    // The web address of the latest release names its tag. GitHub leaves drafts
    // and pre-releases out of it, and unlike its API doesn't ration requests.
    let Some(to) = http.redirect_target(&format!("https://github.com/{REPO}/releases/latest"))? else { return Ok(None) };
    let Some(tag) = release::tag_from_redirect(&to, REPO) else { return Ok(None) };
    if !is_update(version::parse(&tag).as_ref(), running) { return Ok(None); }
    // The API adds the notes and sizes. A shared network can run out of requests
    // to it, and the checksum list has all that an update needs.
    if let Ok(Fetched::Body { text, .. }) = http.get_api(&format!("https://api.github.com/repos/{REPO}/releases/tags/{tag}"), None)
        && let Ok(release) = release::parse_github_release(&text, REPO)
    {
        return Ok(offer(&release, running, package_name()));
    }
    let sums = http.get_text(&format!("{}{tag}/SHA256SUMS.txt", release::download_prefix(REPO)))?.unwrap_or_default();
    Ok(offer(&release::release_from_sums(REPO, &tag, &release::parse_sha256sums(&sums)), running, package_name()))
}

fn is_update(new: Option<&craft::update::Version>, running: &str) -> bool {
    new.zip(version::parse(running)).is_some_and(|(new, running)| version::is_stable(new) && version::offers_update(new, &running))
}

fn offer(release: &Release, running: &str, package: Option<&str>) -> Option<Found> {
    if release.prerelease || !is_update(release.version.as_ref(), running) { return None; }
    let asset = match package {
        // Packages arrive some time after the release does. Say nothing until this one can be checked.
        Some(name) => Some(release.assets.iter().find(|asset| asset.name == name && asset.sha256.is_some())?.clone()),
        None => None,
    };
    Some(Found { version: release.version_label(), summary: summary(&release.notes), page: release.html_url.clone(), package: asset })
}

fn summary(notes: &str) -> String {
    const MOST: usize = 260;
    let first = notes.replace('\r', "");
    let first = first.split("\n\n").map(str::trim).find(|part| !part.is_empty() && !part.starts_with(['#', '|', '-', '*', '<', '!'])).unwrap_or("");
    let plain = first.replace(['*', '`'], "").split_whitespace().collect::<Vec<_>>().join(" ");
    // A paragraph with links reads badly without them. The page has it in full.
    if plain.contains("](") { return String::new(); }
    if plain.chars().count() <= MOST { return plain; }
    let cut: String = plain.chars().take(MOST).collect();
    format!("{}…", cut.rsplit_once(' ').map_or(cut.as_str(), |(head, _)| head))
}

#[cfg(test)]
mod tests {
    use super::*;

    const LINUX: &str = "Cameo-Craft-linux-x86_64.tar.gz";

    fn json(tag: &str, prerelease: bool, digest: &str) -> String {
        serde_json::json!({
            "tag_name": tag, "name": "Cameo Craft", "prerelease": prerelease, "draft": false,
            "html_url": format!("https://github.com/{REPO}/releases/tag/{tag}"),
            "body": "Cameo Craft imports **DXF** drawings with `File → Import`.\n\n## What changed\n\n- More",
            "assets": [{ "name": LINUX, "size": 42, "digest": digest,
                "browser_download_url": format!("https://github.com/{REPO}/releases/download/{tag}/{LINUX}") }],
        }).to_string()
    }

    fn read(json: &str, running: &str, package: Option<&str>) -> Result<Option<Found>, String> {
        Ok(offer(&release::parse_github_release(json, REPO)?, running, package))
    }

    fn digest() -> String { format!("sha256:{}", "a".repeat(64)) }

    #[test]
    fn only_a_newer_stable_release_is_offered() {
        let found = read(&json("v0.7.0", false, &digest()), "0.6.0", Some(LINUX)).unwrap().unwrap();
        assert_eq!((found.version.as_str(), found.package.unwrap().size), ("0.7.0", 42));
        assert_eq!(found.summary, "Cameo Craft imports DXF drawings with File → Import.");
        assert!(found.page.ends_with("/releases/tag/v0.7.0"));
        for (tag, prerelease, running) in [("v0.6.0", false, "0.6.0"), ("v0.5.0", false, "0.6.0"), ("v0.7.0", true, "0.6.0"), ("v0.7.0-rc.1", false, "0.6.0")] {
            assert_eq!(read(&json(tag, prerelease, &digest()), running, Some(LINUX)), Ok(None), "{tag} for {running}");
        }
        assert!(read(&json("v0.10.0", false, &digest()), "0.9.0", Some(LINUX)).unwrap().is_some(), "versions compare as numbers");
    }

    #[test]
    fn a_release_waits_for_a_package_that_can_be_checked() {
        assert_eq!(read(&json("v0.7.0", false, ""), "0.6.0", Some(LINUX)), Ok(None), "no checksum yet");
        assert_eq!(read(&json("v0.7.0", false, &digest()), "0.6.0", Some("Cameo-Craft-windows-x86_64.zip")), Ok(None), "still building");
        let page_only = read(&json("v0.7.0", false, &digest()), "0.6.0", None).unwrap().unwrap();
        assert!(page_only.package.is_none(), "no build for this computer: the page is still worth a visit");
        let elsewhere = json("v0.7.0", false, &digest()).replace("releases/download", "releases/other");
        assert_eq!(read(&elsewhere, "0.6.0", Some(LINUX)), Ok(None), "downloads only come from the project's releases");
        assert!(read("<html>", "0.6.0", Some(LINUX)).is_err());
    }

    #[test]
    fn the_checksum_list_is_enough_when_github_rations_its_api() {
        let sums = release::parse_sha256sums(&format!("{}  {LINUX}\n", "b".repeat(64)));
        let found = offer(&release::release_from_sums(REPO, "v0.7.0", &sums), "0.6.0", Some(LINUX)).unwrap();
        let package = found.package.unwrap();
        assert_eq!((found.version.as_str(), package.sha256.unwrap()), ("0.7.0", "b".repeat(64)));
        assert_eq!(package.url, format!("https://github.com/{REPO}/releases/download/v0.7.0/{LINUX}"));
        assert!(offer(&release::release_from_sums(REPO, "v0.7.0", &[]), "0.6.0", Some(LINUX)).is_none());
    }

    #[test]
    fn long_or_linked_notes_stay_short() {
        let long = summary(&"word ".repeat(200));
        assert!(long.ends_with("word…") && long.chars().count() <= 261);
        assert_eq!(summary("See [the notes](https://example.com)."), "");
        assert_eq!(summary("## What changed\n\n- One"), "");
    }
}

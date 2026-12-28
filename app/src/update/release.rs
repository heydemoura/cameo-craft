//! What GitHub has published, and whether this copy can use it.

use craft::update::{Http, Release, http::Fetched, release, version};
use ed25519_dalek::VerifyingKey;

use super::signature;

pub(super) const REPO: &str = "heydemoura/cameo-craft";

/// Far more than a list of four packages needs.
const MOST_SUMS: usize = 64 << 10;

/// Why there is no update to offer or install.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Trouble {
    /// This newer version has no list of checksums signed by its maker. It may
    /// be waiting for one, or its files may be being replaced.
    Unconfirmed(String),
    Other(String),
}

impl From<String> for Trouble {
    fn from(why: String) -> Self { Self::Other(why) }
}

impl From<&str> for Trouble {
    fn from(why: &str) -> Self { Self::Other(why.into()) }
}

/// Where releases are, and whose signature they need.
pub(super) struct Source {
    web: String,
    api: String,
    key: VerifyingKey,
}

impl Source {
    pub fn github() -> Result<Self, String> {
        let key = signature::release_key().ok_or("This copy can’t check updates.")?;
        Ok(Self { web: format!("https://github.com/{REPO}/releases"), api: format!("https://api.github.com/repos/{REPO}/releases"), key })
    }
}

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

/// The latest stable release when it is newer than `running` and its maker signed it.
pub(super) fn latest(http: &Http, from: &Source, running: &str) -> Result<Option<Found>, Trouble> {
    // The web address of the latest release names its tag. GitHub leaves drafts
    // and pre-releases out of it, and unlike its API doesn't ration requests.
    let Some(to) = http.redirect_target(&format!("{}/latest", from.web))? else { return Ok(None) };
    let Some(tag) = release::tag_from_redirect(&to, REPO) else { return Ok(None) };
    let Some(new) = version::parse(&tag).filter(|new| is_update(Some(new), running)) else { return Ok(None) };
    let file = |name: &str| http.get_bytes(&format!("{}/download/{tag}/{name}", from.web), MOST_SUMS);
    let unconfirmed = || Trouble::Unconfirmed(new.to_string());
    let sums = file("SHA256SUMS.txt")?.ok_or_else(unconfirmed)?;
    let signature = file("SHA256SUMS.txt.sig")?.ok_or_else(unconfirmed)?;
    let sums = signature::confirmed(&tag, &sums, &signature, &from.key).ok_or_else(unconfirmed)?;
    let mut release = release::release_from_sums(REPO, &tag, &release::parse_sha256sums(sums));
    // A shared network can run out of requests to the API. An update works without it.
    if let Ok(Fetched::Body { text, .. }) = http.get_api(&format!("{}/tags/{tag}", from.api), None)
        && let Ok(told) = release::parse_github_release(&text, REPO)
    {
        describe(&mut release, told);
    }
    Ok(offer(&release, running, package_name()))
}

/// Add the notes and sizes from GitHub's API. The packages and their checksums
/// stay as the signed list has them.
fn describe(release: &mut Release, told: Release) {
    if told.tag != release.tag { return; }
    for asset in &mut release.assets {
        if let Some(same) = told.assets.iter().find(|other| other.name == asset.name) { asset.size = same.size; }
    }
    (release.notes, release.html_url, release.prerelease) = (told.notes, told.html_url, told.prerelease);
}

fn is_update(new: Option<&craft::update::Version>, running: &str) -> bool {
    new.zip(version::parse(running)).is_some_and(|(new, running)| version::is_stable(new) && version::offers_update(new, &running))
}

/// `release` has its packages from the signed list.
fn offer(release: &Release, running: &str, package: Option<&str>) -> Option<Found> {
    if release.prerelease || !is_update(release.version.as_ref(), running) { return None; }
    let asset = match package {
        // Say nothing until the list has this computer's package.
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

    /// The offer of a release whose signed list has `sums`, with the API answering `json`.
    fn read(tag: &str, sums: &str, json: Option<&str>, running: &str, package: Option<&str>) -> Option<Found> {
        let mut release = release::release_from_sums(REPO, tag, &release::parse_sha256sums(sums));
        if let Some(json) = json { describe(&mut release, release::parse_github_release(json, REPO).unwrap()); }
        offer(&release, running, package)
    }

    fn list(digit: &str) -> String { format!("{}  {LINUX}\n", digit.repeat(64)) }

    #[test]
    fn only_a_newer_stable_release_is_offered() {
        let read = |tag, prerelease, running| read(tag, &list("b"), Some(&json(tag, prerelease, "")), running, Some(LINUX));
        let found = read("v0.7.0", false, "0.6.0").unwrap();
        assert_eq!((found.version.as_str(), found.package.unwrap().size), ("0.7.0", 42));
        assert_eq!(found.summary, "Cameo Craft imports DXF drawings with File → Import.");
        assert!(found.page.ends_with("/releases/tag/v0.7.0"));
        for (tag, prerelease, running) in [("v0.6.0", false, "0.6.0"), ("v0.5.0", false, "0.6.0"), ("v0.7.0", true, "0.6.0"), ("v0.7.0-rc.1", false, "0.6.0")] {
            assert_eq!(read(tag, prerelease, running), None, "{tag} for {running}");
        }
        assert!(read("v0.10.0", false, "0.9.0").is_some(), "versions compare as numbers");
    }

    #[test]
    fn the_checksum_comes_from_the_signed_list_alone() {
        let api = json("v0.7.0", false, &format!("sha256:{}", "a".repeat(64)));
        for json in [Some(api.as_str()), None] {
            let package = read("v0.7.0", &list("b"), json, "0.6.0", Some(LINUX)).unwrap().package.unwrap();
            assert_eq!(package.sha256.unwrap(), "b".repeat(64));
            assert_eq!(package.url, format!("https://github.com/{REPO}/releases/download/v0.7.0/{LINUX}"));
        }
        let mut release = release::release_from_sums(REPO, "v0.7.0", &release::parse_sha256sums(&list("b")));
        let before = release.clone();
        describe(&mut release, release::parse_github_release(&json("v0.8.0", false, ""), REPO).unwrap());
        assert_eq!(release, before, "another release's notes and sizes");
    }

    #[test]
    fn the_list_must_name_the_package_exactly() {
        let api = json("v0.7.0", false, &format!("sha256:{}", "a".repeat(64)));
        let hash = "b".repeat(64);
        for sums in [String::new(), format!("{hash}  Cameo-Craft-windows-x86_64.zip\n"), format!("{hash}  {LINUX}.old\n"), format!("{hash}  old-{LINUX}\n"),
            format!("{hash}  cameo-craft-linux-x86_64.tar.gz\n"), format!("{}{}", list("a"), list("b"))]
        {
            assert_eq!(read("v0.7.0", &sums, Some(&api), "0.6.0", Some(LINUX)), None, "{sums}");
        }
        let page_only = read("v0.7.0", &list("b"), None, "0.6.0", None).unwrap();
        assert!(page_only.package.is_none(), "no build for this computer: the page is still worth a visit");
    }

    /// Answers `latest` as GitHub would, and notes what was asked for.
    fn serve(files: Vec<(String, Vec<u8>)>) -> (Source, std::sync::Arc<std::sync::Mutex<Vec<String>>>) {
        use std::io::{BufRead as _, BufReader, Write as _};
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", server.local_addr().unwrap());
        let asked = std::sync::Arc::<std::sync::Mutex<Vec<String>>>::default();
        let seen = asked.clone();
        std::thread::spawn(move || for stream in server.incoming() {
            let mut stream = stream.unwrap();
            let lines: Vec<_> = BufReader::new(stream.try_clone().unwrap()).lines().map_while(Result::ok).take_while(|line| !line.is_empty()).collect();
            let Some(path) = lines.first().and_then(|line| line.split(' ').nth(1)) else { continue };
            seen.lock().unwrap().push(path.to_owned());
            let (status, more, body) = match files.iter().find(|(name, _)| name == path) {
                _ if path == "/web/latest" => ("302 Found", format!("Location: https://github.com/{REPO}/releases/tag/v0.7.0\r\n"), &[][..]),
                Some((_, body)) => ("200 OK", String::new(), &body[..]),
                None => ("404 Not Found", String::new(), &[][..]),
            };
            let _ = write!(stream, "HTTP/1.1 {status}\r\n{more}Content-Length: {}\r\nConnection: close\r\n\r\n", body.len());
            let _ = stream.write_all(body);
        });
        let source = Source { web: format!("{base}/web"), api: format!("{base}/api"), key: signature::release_key().unwrap() };
        (source, asked)
    }

    #[test]
    fn nothing_is_offered_or_downloaded_without_the_makers_signature() {
        use signature::tests::{SIGNATURE, SUMS, sign, test_key};
        let Some(name) = package_name() else { return };
        let sums = "/web/download/v0.7.0/SHA256SUMS.txt";
        let hash = release::parse_sha256sums(str::from_utf8(SUMS).unwrap()).into_iter().find(|(_, file)| file == name).unwrap().0;
        // The API vouches for the very same package each time.
        let api = |digest: &str| json("v0.7.0", false, &format!("sha256:{digest}")).replace(LINUX, name).into_bytes();
        let check = |list: Option<&[u8]>, signature: Option<&[u8]>, digest: &str| {
            let mut files = vec![("/api/tags/v0.7.0".to_owned(), api(digest))];
            if let Some(list) = list { files.push((sums.into(), list.to_vec())); }
            if let Some(signature) = signature { files.push((format!("{sums}.sig"), signature.to_vec())); }
            let (source, asked) = serve(files);
            let answer = latest(&client().unwrap(), &source, "0.6.0");
            assert!(!asked.lock().unwrap().iter().any(|path| path.ends_with(name)), "looking is not downloading");
            answer
        };
        for digest in [hash.as_str(), &"a".repeat(64)] {
            let package = check(Some(SUMS), Some(SIGNATURE), digest).unwrap().unwrap().package.unwrap();
            assert_eq!((package.sha256.as_deref(), package.size), (Some(hash.as_str()), 42), "the API said {digest}");
        }
        let changed = [SUMS, b"\n"].concat();
        let refused = Err(Trouble::Unconfirmed("0.7.0".into()));
        for (what, list, signature) in [
            ("no signature", Some(SUMS), None),
            ("no list", None, Some(SIGNATURE)),
            ("malformed", Some(SUMS), Some(&b"<html>"[..])),
            ("another key's", Some(SUMS), Some(&sign(&test_key(), "v0.7.0", SUMS)[..])),
            ("another list's", Some(&changed[..]), Some(SIGNATURE)),
        ] {
            assert_eq!(check(list, signature, &hash), refused, "{what}");
        }
        let (mut source, _) = serve(vec![(sums.into(), SUMS.to_vec()), (format!("{sums}.sig"), sign(&test_key(), "v0.6.0", SUMS))]);
        source.key = test_key().verifying_key();
        assert_eq!(latest(&client().unwrap(), &source, "0.6.0"), refused, "another tag's");
        assert_eq!(latest(&client().unwrap(), &source, "0.7.0"), Ok(None), "an old release needs no signature");
    }

    #[test]
    fn long_or_linked_notes_stay_short() {
        let long = summary(&"word ".repeat(200));
        assert!(long.ends_with("word…") && long.chars().count() <= 261);
        assert_eq!(summary("See [the notes](https://example.com)."), "");
        assert_eq!(summary("## What changed\n\n- One"), "");
    }
}

//! Bakes the About dialog's build facts: the commit and the project's history.
use std::process::Command;

fn git(args: &[&str]) -> Option<String> {
    let out = Command::new("git").args(args).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

fn main() {
    println!("cargo:rerun-if-changed=../.git/HEAD");
    println!("cargo:rerun-if-changed=../.git/refs");
    let commit = git(&["rev-parse", "--short=8", "HEAD"]).unwrap_or_default();
    // Every commit of the project is its author's work, whichever agent typed it.
    let commits = git(&["rev-list", "--count", "--no-merges", "HEAD"]).unwrap_or_else(|| "0".into());
    let prs = git(&["log", "--merges", "--oneline", "--grep=^Merge pull request", "HEAD"]).map_or(0, |s| s.lines().count());
    let first = git(&["log", "--no-merges", "--reverse", "--format=%aI", "HEAD"]).and_then(|s| s.lines().next().map(str::to_string)).unwrap_or_default();
    let last = git(&["log", "--no-merges", "-1", "--format=%aI", "HEAD"]).unwrap_or_default();
    println!("cargo:rustc-env=CAMEO_COMMIT={commit}");
    println!("cargo:rustc-env=CAMEO_COMMITS={commits}");
    println!("cargo:rustc-env=CAMEO_PRS={prs}");
    println!("cargo:rustc-env=CAMEO_FIRST={first}");
    println!("cargo:rustc-env=CAMEO_LAST={last}");
}

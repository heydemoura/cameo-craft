#!/usr/bin/env python3
"""Build the browser version into one folder that any static host can serve.

    web/build.py OUT

Needs the wasm32-unknown-unknown target, wasm-bindgen at the version in
Cargo.lock and wasm-opt (binaryen).
"""
import base64, gzip, hashlib, json, os, re, shutil, subprocess, sys, tempfile
from pathlib import Path

WEB = Path(__file__).resolve().parent
ROOT = WEB.parent
TARGET = Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target"))

# What rustc uses for wasm32-unknown-unknown. All browsers since 2022 have these.
FEATURES = ["bulk-memory", "bulk-memory-opt", "call-indirect-overlong", "multivalue", "mutable-globals", "nontrapping-float-to-int", "reference-types", "sign-ext"]


def policy(page):
    """What the page may load and run: its own files, and the scripts written into it by their hashes."""
    scripts = re.findall(r"<script(?: type=\"module\")?>(.*?)</script>", page, re.S)
    hashes = " ".join(f"'sha256-{base64.b64encode(hashlib.sha256(text.encode()).digest()).decode()}'" for text in scripts)
    return "; ".join([
        "default-src 'none'", f"script-src 'self' 'wasm-unsafe-eval' {hashes}", "style-src 'self' 'unsafe-inline'", "img-src 'self' data: blob:",
        "font-src 'self' data: blob:", "connect-src 'self' data: blob:", "worker-src 'self' blob:", "frame-src blob:", "manifest-src 'self'", "base-uri 'none'", "form-action 'none'",
    ])


def run(*args, **kw):
    subprocess.run([str(a) for a in args], check=True, **kw)


def main(out):
    lock = (ROOT / "Cargo.lock").read_text()
    want = re.search(r'name = "wasm-bindgen"\nversion = "([^"]+)"', lock)[1]
    have = subprocess.run(["wasm-bindgen", "--version"], capture_output=True, text=True, check=True).stdout.split()[1]
    if want != have:
        sys.exit(f"wasm-bindgen is {have}, but Cargo.lock has {want}: cargo install wasm-bindgen-cli --version {want}")
    if "--skip-cargo" not in sys.argv:
        run("cargo", "build", "--release", "--locked", "-p", "cameo-craft", "--target", "wasm32-unknown-unknown", cwd=ROOT)
    with tempfile.TemporaryDirectory(dir=out.parent) as temp:
        made = Path(temp) / "app"
        run("wasm-bindgen", "--target", "web", "--no-typescript", "--out-name", "cameo-craft", "--out-dir", made,
            TARGET / "wasm32-unknown-unknown/release/cameo-craft.wasm")
        wasm = made / "cameo-craft_bg.wasm"
        run("wasm-opt", "-O1" if "--quick" in sys.argv else "-O3", *(f"--enable-{f}" for f in FEATURES), "--strip-debug", "--strip-producers", wasm, "-o", wasm)
        # A gzip file under a name no server takes for one and unpacks on the way.
        # Compressed here, not by the server: some hosts have a size limit for
        # one file, and the page can count what it knows the size of.
        (made / "cameo-craft.pack").write_bytes(gzip.compress(wasm.read_bytes(), 9, mtime=0))
        wasm.unlink()
        shutil.copy(WEB / "plex.woff2", made)
        digest = hashlib.sha256()
        for path in sorted(p for p in made.rglob("*") if p.is_file()):
            digest.update(str(path.relative_to(made)).encode() + b"\0" + path.read_bytes())
        app = "app-" + digest.hexdigest()[:12]
        site = Path(temp) / "site"
        (site / "icons").mkdir(parents=True)
        shutil.move(made, site / app)
        for size in (32, 256, 512):
            shutil.copy(ROOT / f"app/assets/icon/icon-{size}.png", site / "icons")
        shutil.copy(WEB / "manifest.webmanifest", site)
        (site / "licenses").mkdir()
        shutil.copy(ROOT / "LICENSE", site / "licenses/Cameo Craft.txt")
        for text in (WEB / "fonts").glob("*.txt"):
            shutil.copy(text, site / "licenses")
        size = (site / app / "cameo-craft.pack").stat().st_size
        files = ["./"] + sorted(str(p.relative_to(site)) for p in site.rglob("*") if p.is_file() and p.parent.name != "licenses")
        fill = lambda text: text.replace("@APP@", app).replace("@SIZE@", str(size)).replace("@FILES@", json.dumps(files))
        for name in ("index.html", "sw.js"):
            page = fill((WEB / name).read_text())
            (site / name).write_text(page.replace("@POLICY@", policy(page)))
        # Without it some hosts answer a missing file with index.html and a 200,
        # which the service worker would keep.
        (site / "404.html").write_text("<!doctype html><title>Not found</title><p>Not found.")
        out.mkdir(parents=True, exist_ok=True)
        for old in out.glob("app-*/"):
            shutil.rmtree(old)
        shutil.copytree(site, out, dirs_exist_ok=True)
    print(f"{out}: {app}, {size / 1e6:.1f} MB")


if __name__ == "__main__":
    main(Path(sys.argv[1]).resolve())

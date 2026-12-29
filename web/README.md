# Cameo Craft in the browser

The same app, compiled to WebAssembly and drawn on one canvas. It is a folder of
static files: no server code, no account, and designs never leave the computer.

## Build

```
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version <the version in Cargo.lock>
# wasm-opt comes with https://github.com/WebAssembly/binaryen
web/build.py OUT          # add --quick for a faster build with a larger download
python3 -m http.server -d OUT
```

Any static host will do. It needs HTTPS (or localhost) for offline use, Bluetooth
and file access.

## Publish

The app's address is <https://cameocraft.github.io/app/>, the GitHub Pages site of
the repository `cameocraft/app`. `web/publish.sh OUT` replaces what is there with a
build. Pages must be on for its `main` branch once.

Browsers keep projects per address. Moving the app to another one leaves the
projects saved in a browser behind, so keep it where it is.

## What differs from the desktop

| | Browser |
| --- | --- |
| CAMEO 5 Alpha | Bluetooth, in Chrome and Edge. The browser shows its own list of cutters, and “Show all devices…” widens it for one that was renamed. Chrome on Linux needs `chrome://flags/#enable-web-bluetooth`, and Brave needs `brave://flags/#brave-web-bluetooth-api`. |
| CAMEO 2, Cricut Maker 3, Falcon A1 over USB | Desktop app only. Laser jobs can still be saved as G-code. |
| Projects | Saved to a file where the browser allows it (Chrome and Edge on a computer). Elsewhere they stay in the browser's storage, listed under Recent, and can be downloaded. |
| Drafts | Kept in the browser's storage and offered after a crash or a closed tab. |
| Fonts | A set comes with the app (`web/fonts`). "Add a font…" takes one from the computer or a file. |
| Updates | Loading the page again. |
| AI agents (MCP) | Desktop app only. |

## How it fits together

The app asks `crate::sys` for files, threads, clocks and dialogs. On the desktop
that is the standard library (`app/src/sys.rs`). Here it is `app/src/web/sys.rs`:
files live in memory and are kept in IndexedDB, and `app/src/web/page.js` does what
only the page can. There are no threads, so `sys::thread::spawn` runs its work at
once. New code that touches the disk or the clock goes through `crate::sys`: the
standard library compiles for the browser too, but fails when it runs.

`web/sw.js` keeps the newest version for use offline.

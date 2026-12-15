#!/bin/sh
# Build both macOS bundles (Bluetooth needs an .app so TCC grants access):
#   target/cameo5a.app      — the CLI, run via macos/run.sh
#   target/CAMEO 5 Alpha.app — the desktop app (double-click, or `open`)
set -e
cd "$(dirname "$0")/.."
cargo build --release --features gui

make_app() { # $1 = bundle path, $2 = executable, $3 = bundle id, $4 = name, $5 = LSUIElement
  rm -rf "$1"
  mkdir -p "$1/Contents/MacOS"
  sed -e "s|<string>cameo5a</string><!--exe-->|<string>$2</string>|" \
      -e "s|br.app.playbot.cameo5a|$3|" \
      -e "s|<string>cameo5a</string><!--name-->|<string>$4</string>|" \
      -e "s|<true/><!--uielement-->|<$5/>|" macos/Info.plist > "$1/Contents/Info.plist"
  cp "target/release/$2" "$1/Contents/MacOS/"
  codesign --force --sign - "$1"
  echo "built $1"
}
make_app target/cameo5a.app cameo5a br.app.playbot.cameo5a.cli cameo5a true
make_app "target/CAMEO 5 Alpha.app" cameo5a-app br.app.playbot.cameo5a "CAMEO 5 Alpha" false

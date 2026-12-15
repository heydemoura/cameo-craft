#!/bin/sh
# Wrap the release binary in an .app so macOS (TCC) grants it Bluetooth.
# Usage: macos/bundle.sh && macos/run.sh info -v
set -e
cd "$(dirname "$0")/.."
cargo build --release
APP=target/cameo5a.app
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS"
cp macos/Info.plist "$APP/Contents/"
cp target/release/cameo5a "$APP/Contents/MacOS/"
codesign --force --sign - "$APP"
echo "built $APP"

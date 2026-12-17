#!/bin/sh
# Build Cameo Craft.app on macOS: target/release/Cameo Craft.app
# With --install, also replace /Applications/Cameo Craft.app (quits it first).
set -e
cd "$(dirname "$0")/../.."
cargo build --locked --release -p cameo-craft --bin cameo-craft
A="target/release/Cameo Craft.app"
rm -rf "$A"
mkdir -p "$A/Contents/MacOS" "$A/Contents/Resources"
cp app/macos/Info.plist "$A/Contents/Info.plist"
cp target/release/cameo-craft "$A/Contents/MacOS/"
cp app/assets/icon/icon.icns "$A/Contents/Resources/AppIcon.icns"
# Finder requires a numeric version. Use the same package as About.
pkg=$(cargo pkgid --locked -p cameo-craft)
version=${pkg##*@}
version=${version%%[-+]*}
plutil -replace CFBundleShortVersionString -string "$version" "$A/Contents/Info.plist"
plutil -replace CFBundleVersion -string "$version" "$A/Contents/Info.plist"
codesign --force --sign - "$A"
echo "built $A"
if [ "$1" = "--install" ]; then
  osascript -e 'quit app "Cameo Craft"' 2>/dev/null || true
  sleep 1
  rm -rf "/Applications/Cameo Craft.app"
  cp -R "$A" /Applications/
  /System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister -f "/Applications/Cameo Craft.app"
  echo "installed /Applications/Cameo Craft.app"
fi

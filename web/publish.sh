#!/bin/sh
# Put a build online at https://cameocraft.github.io/app/
#
#     web/build.py OUT && web/publish.sh OUT
#
# The address is the GitHub Pages site of the repository cameocraft/app, which
# holds nothing but the newest build: each run replaces its only commit. Set
# WEB_REPO to try another one.
set -eu
repo=${WEB_REPO:-https://github.com/cameocraft/app.git}
[ -f "$1/index.html" ] && [ -f "$1/sw.js" ] || { echo "$1 holds no build" >&2; exit 1; }
source=$(git -C "$(dirname "$0")" rev-parse --short HEAD)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cp -R "$1/." "$work"
cd "$work"
touch .nojekyll
cat > README.md <<END
# Cameo Craft in the browser

The files behind <https://cameocraft.github.io/app/>, built from
[heydemoura/cameo-craft](https://github.com/heydemoura/cameo-craft) at $source.
Change the app there. This branch is replaced with every version.
END
git init -q -b main
git add -A
git -c user.name="Cameo Craft" -c user.email="noreply@github.com" commit -q -m "Cameo Craft for the browser, from $source"
git push --force "$repo" main

#!/bin/sh
# Make the app's icons from the page's icon, web/src/icon/icon.svg; the
# output is committed, so run this again only when that icon changes.
#
#   icon.icns, *.png   the app icon, with the margin macOS gives every app
#                      icon (its body is 824 of 1024 pixels, centred)
#   tray.png           the menu bar icon: the four blades alone, in black, a
#                      template image that macOS colours for the menu bar
#
# Needs the Tauri CLI: cargo install tauri-cli --version '^2' --locked
set -eu
HERE=$(cd "$(dirname "$0")" && pwd)
SRC=$HERE/../../../web/src/icon/icon.svg
WORK=$(mktemp -d)
trap 'rm -rf "$WORK"' EXIT

# The page's hairline border is drawn with vector-effect, which the
# renderer ignores: it is given its width at 1024 pixels instead.
inner=$(sed -e 's/^<svg[^>]*>//' -e 's/<\/svg>$//' \
  -e 's/stroke-width="1" vector-effect="non-scaling-stroke"/stroke-width="0.1"/' "$SRC")
printf '<svg xmlns="http://www.w3.org/2000/svg" viewBox="-3.885 -3.885 39.77 39.77">%s</svg>\n' "$inner" >"$WORK/app.svg"
cargo tauri icon "$WORK/app.svg" -o "$WORK/app" >"$WORK/log" 2>&1 || { cat "$WORK/log"; exit 1; }
for f in icon.icns icon.png 32x32.png 128x128.png 128x128@2x.png; do
  cp "$WORK/app/$f" "$HERE/$f"
done

blades=$(grep -o '<path [^>]*/>' "$SRC" | sed 's/fill="url(#g[0-9])"/fill="#000000"/')
printf '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 32 32">%s</svg>\n' "$blades" >"$WORK/tray.svg"
cargo tauri icon "$WORK/tray.svg" -o "$WORK/tray" -p 44 >"$WORK/log" 2>&1 || { cat "$WORK/log"; exit 1; }
cp "$WORK/tray/44x44.png" "$HERE/tray.png"

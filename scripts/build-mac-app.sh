#!/bin/sh
# Build Fotela.app and its disk image (macOS arm64).
#
#   scripts/build-mac-app.sh <version>
#
# Builds the page and the release fotela, fotela-raw, fotela-faces and fotela-search, packs
# them with the helpers and face models into the folder the macos-arm64 archive ships (package-release.sh),
# and builds the app (apps/mac) around that folder with Tauri's bundler: the
# folder goes in Contents/Resources/fotela/, the app's own licences in
# Contents/Resources/licenses/.
#
# Signed ad hoc, for this Mac only, unless APPLE_SIGNING_IDENTITY names a
# certificate. With a "Developer ID Application: ..." one the app and the disk
# image are also notarised by Apple and stapled, which a copy that is
# downloaded needs; that takes an App Store Connect API key: APPLE_API_KEY (its
# id), APPLE_API_ISSUER and APPLE_API_KEY_PATH (the .p8 file).
#
# Needs what package-release.sh needs, Node 24 (the page) and python3. The
# Tauri CLI (cargo tauri) is installed with cargo when it is missing, at the
# version the app was checked with. The HEIC and video decoders are taken
# from target/release when both are there (see docs/guides/running-fotela.md),
# and built otherwise.
#
# Produces, under apps/mac/target/release/bundle/:
#   macos/Fotela.app
#   dmg/Fotela_<version>_aarch64.dmg
# and, when TAURI_SIGNING_PRIVATE_KEY holds the update key or the path of its
# file (TAURI_SIGNING_PRIVATE_KEY_PASSWORD its password, if it has one), what
# an installed app updates itself from, both attached to the release:
#   macos/Fotela.app.tar.gz
#   latest.json
set -eu

[ $# -eq 1 ] || { echo "usage: $0 <version>" >&2; exit 2; }
VERSION=$1
[ "$(uname -s) $(uname -m)" = "Darwin arm64" ] || { echo "the Mac app is built on a Mac with Apple silicon" >&2; exit 2; }
ROOT=$(cd "$(dirname "$0")/.." && pwd)
APP=$ROOT/apps/mac
# About fotela shows the app's version: it must be the fotela inside it.
CRATE=$(sed -n 's/^version = "\(.*\)"$/\1/p' "$ROOT/Cargo.toml" | head -n 1)
[ "${VERSION%%-*}" = "$CRATE" ] || { echo "the version is $VERSION, Cargo.toml says $CRATE" >&2; exit 2; }
case ${APPLE_SIGNING_IDENTITY:-} in
  "Developer ID Application: "*)
    NOTARISE=true
    for v in APPLE_API_KEY APPLE_API_ISSUER APPLE_API_KEY_PATH; do
      eval "[ -n \"\${$v:-}\" ]" || { echo "$v is not set: Apple could not notarise the app" >&2; exit 2; }
    done
    [ -f "$APPLE_API_KEY_PATH" ] || { echo "there is no $APPLE_API_KEY_PATH" >&2; exit 2; } ;;
  *) NOTARISE=false ;;
esac
STAGE=$APP/target/stage
BUNDLE=$APP/target/release/bundle

# Paths in the programs (a panic's file name) say "~", not this computer's home folder and so its
# user name: the programs ship.
export RUSTFLAGS="--remap-path-prefix=$HOME=~${RUSTFLAGS:+ $RUSTFLAGS}"

cargo tauri --version >/dev/null 2>&1 || cargo install tauri-cli --version 2.13.0 --locked
(cd "$ROOT/web" && npm ci --ignore-scripts --no-audit --no-fund && npm run build)
(cd "$ROOT" && FOTELA_REQUIRE_WEB=1 cargo build --release --locked -p fotela -p fotela-raw -p fotela-faces -p fotela-search)

rm -rf "$STAGE"
mkdir -p "$STAGE/licenses"
set --
if [ -f "$ROOT/target/release/fotela-heif/MANIFEST.txt" ] && [ -f "$ROOT/target/release/fotela-video/MANIFEST.txt" ]; then
  set -- --bundles "$ROOT/target/release"
fi
FOTELA_RESTIC_WORK=$APP/target/restic-work FOTELA_FACE_MODELS_WORK=$APP/target/face-models-work \
  sh "$ROOT/scripts/package-release.sh" "$VERSION" macos-arm64 "$STAGE" "$@" >/dev/null
FOLDER=$STAGE/fotela-$VERSION-macos-arm64
rm "$FOLDER.tar.gz"

# The app's licences: fotela's own, and the notice for the crates Tauri
# brings that are not under the licences deny.toml allows for everything.
cp "$ROOT/LICENSE" "$STAGE/licenses/LICENSE"
cargo metadata --manifest-path "$APP/Cargo.toml" --format-version 1 --locked \
  --filter-platform aarch64-apple-darwin >"$STAGE/metadata.json"
python3 -I - "$STAGE/metadata.json" "$(git -C "$ROOT" rev-parse HEAD)" >"$STAGE/licenses/NOTICE.txt" <<'EOF'
import json, pathlib, sys

# The crates deny.toml allows by name for the app (apps/mac); the order is
# the notice's. Each licence text is taken from the crate as downloaded.
CRATES = ["option-ext", "cssparser", "cssparser-macros", "selectors", "dtoa-short", "brotli"]
TEXTS = {
    "MPL-2.0": ("cssparser", ["LICENSE"]),
    "BSD-3-Clause": ("brotli", ["LICENSE.BSD-3-Clause"]),
    "MIT": ("brotli", ["LICENSE.MIT"]),
}

meta = json.load(open(sys.argv[1]))
packages = {p["name"]: p for p in meta["packages"]}
missing = [c for c in CRATES if c not in packages]
if missing:
    sys.exit(f"not in apps/mac/Cargo.lock any more: {missing}; change CRATES and deny.toml")

print(f"""Fotela.app: the Mac app that runs fotela

The app's own code is part of fotela and under the GNU Affero General Public
License, version 3 (LICENSE, beside this file). The fotela program it runs,
and the helpers fotela runs, are in ../fotela/, with their licences in
../fotela/licenses/ and beside each helper. The source this app was built
from:

  https://github.com/fotela-app/fotela/tree/{sys.argv[2]}

The app is built with Tauri. These crates that Tauri brings are under
licences whose text travels with the app; they are used unchanged, and
their source is on crates.io:
""")
for name in CRATES:
    p = packages[name]
    print(f"  {name} {p['version']}  ({p['license']})")
    print(f"    https://crates.io/crates/{name}/{p['version']}")
    if p.get("repository"):
        print(f"    {p['repository']}")
for licence, (name, files) in TEXTS.items():
    folder = pathlib.Path(packages[name]["manifest_path"]).parent
    for file in files:
        print(f"\n\n==== {licence} (the text in {name} {packages[name]['version']}) ====\n")
        print((folder / file).read_text().strip())
EOF
rm "$STAGE/metadata.json"
python3 -I "$ROOT/scripts/crate-licences.py" "$APP/Cargo.toml" aarch64-apple-darwin fotela-mac \
  >"$STAGE/licenses/rust-crates.txt"

if [ -n "${TAURI_SIGNING_PRIVATE_KEY:-}" ]; then UPDATES=true; else UPDATES=false; fi
cat >"$STAGE/tauri.json" <<EOF
{
  "version": "$VERSION",
  "bundle": {
    "createUpdaterArtifacts": $UPDATES,
    "resources": {
      "$FOLDER/": "fotela/",
      "$STAGE/licenses/": "licenses/"
    }
  }
}
EOF
rm -rf "$BUNDLE"
# CI=true: the disk image is made without asking Finder to arrange its window.
(cd "$APP" && CI=true cargo tauri build --bundles app,dmg --config "$STAGE/tauri.json" -- --locked)

codesign --verify --deep --strict "$BUNDLE/macos/Fotela.app"
if [ "$NOTARISE" = true ]; then
  # Tauri has notarised and stapled the app, and signed the disk image.
  DMG=$BUNDLE/dmg/Fotela_${VERSION}_aarch64.dmg
  xcrun notarytool submit "$DMG" --wait \
    --key "$APPLE_API_KEY_PATH" --key-id "$APPLE_API_KEY" --issuer "$APPLE_API_ISSUER"
  xcrun stapler staple "$DMG"
  # What Gatekeeper will say of a download.
  xcrun stapler validate "$BUNDLE/macos/Fotela.app"
  spctl --assess --type execute --verbose "$BUNDLE/macos/Fotela.app"
  spctl --assess --type open --context context:primary-signature --verbose "$DMG"
fi
echo "$BUNDLE/macos/Fotela.app"
ls "$BUNDLE"/dmg/*.dmg

if [ "$UPDATES" = false ]; then
  echo "TAURI_SIGNING_PRIVATE_KEY is not set: no update archive, so no installed app can update to this build" >&2
  exit 0
fi
python3 -I "$ROOT/scripts/mac-update-manifest.py" "$VERSION" "$BUNDLE/macos/Fotela.app.tar.gz" \
  "$APP/tauri.conf.json" "$BUNDLE/latest.json"
echo "$BUNDLE/macos/Fotela.app.tar.gz"
echo "$BUNDLE/latest.json"

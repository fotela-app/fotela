#!/bin/sh
# Put a built fotela and everything it runs into one folder, and archive it.
#
#   scripts/package-release.sh <version> <target> <out-dir> [--bundles <dir>]
#
# <target> is linux-x86_64, linux-arm64 or macos-arm64: the machine this runs
# on, which is the one the archive is for (nothing is cross-compiled). Needs
# `cargo build --release -p fotela -p fotela-raw -p fotela-faces -p fotela-search` done first (for
# Linux also `-p fotela-worker`), with the page built (FOTELA_REQUIRE_WEB=1). Produces
#
#   <out-dir>/fotela-<version>-<target>/
#     fotela, fotela-raw       the program and its RAW helper
#     fotela-faces             the face helper
#     fotela-search            the search helper (its model is installed by an administrator)
#     fotela-worker            the photo worker, in the Linux archives only
#     fotela-heif/             the HEIC decoder (scripts/build-heif-bundle.sh)
#     fotela-video/            the video decoder (scripts/build-video-bundle.sh)
#     fotela-backup/           restic (scripts/fetch-restic.sh)
#     fotela-face-models/      YuNet and SFace (scripts/fetch-face-models.sh --no-edgeface)
#     licenses/                fotela's own licences, fotela-raw's LGPL notice, and the texts
#                              of the Rust crates in the programs (scripts/crate-licences.py)
#     README.txt
#   <out-dir>/fotela-<version>-<target>.tar.gz
#
# With --bundles, fotela-heif/ and fotela-video/ are copied from <dir> (where
# the two scripts already put them) instead of being built here.
#
# On macOS every program is signed ad hoc, or with the Developer ID that
# APPLE_SIGNING_IDENTITY names (scripts/build-mac-app.sh).
set -eu

usage() { echo "usage: $0 <version> <target> <out-dir> [--bundles <dir>]" >&2; exit 2; }
[ $# -eq 3 ] || [ $# -eq 5 ] || usage
VERSION=$1 TARGET=$2
mkdir -p "$3"
OUTDIR=$(cd "$3" && pwd)
BUNDLES=
if [ $# -eq 5 ]; then
  [ "$4" = --bundles ] || usage
  BUNDLES=$(cd "$5" && pwd)
fi
ROOT=$(cd "$(dirname "$0")/.." && pwd)
BIN=${CARGO_TARGET_DIR:-$ROOT/target}/release

case $TARGET in
  linux-x86_64)  want="Linux x86_64";  restic=linux-amd64  triple=x86_64-unknown-linux-gnu ;;
  linux-arm64)   want="Linux aarch64"; restic=linux-arm64  triple=aarch64-unknown-linux-gnu ;;
  macos-arm64)   want="Darwin arm64";  restic=darwin-arm64 triple=aarch64-apple-darwin ;;
  *) echo "unknown target $TARGET" >&2; exit 2 ;;
esac
have="$(uname -s) $(uname -m)"
[ "$have" = "$want" ] || { echo "$TARGET is built on $want, this is $have" >&2; exit 2; }

NAME=fotela-$VERSION-$TARGET
STAGE=$OUTDIR/$NAME
rm -rf "$STAGE" "$STAGE.tar.gz"
mkdir -p "$STAGE/licenses"

# Only on Linux does a photo worker end everything a photo started (crates/fotela-worker/README.md).
PROGRAMS="fotela fotela-raw fotela-faces fotela-search"
worker=
case $TARGET in
  linux-*)
    PROGRAMS="$PROGRAMS fotela-worker"
    worker="
  fotela-worker   makes thumbnails, faces and search vectors for fotela on other computers
                  (a separate program; not needed for one computer)" ;;
esac

for exe in $PROGRAMS; do
  [ -f "$BIN/$exe" ] || { echo "$BIN/$exe is missing: build it first" >&2; exit 1; }
  cp "$BIN/$exe" "$STAGE/$exe"
  strip "$STAGE/$exe"
done

if [ -n "$BUNDLES" ]; then
  for b in fotela-heif fotela-video; do
    [ -f "$BUNDLES/$b/MANIFEST.txt" ] || { echo "$BUNDLES/$b is not a finished bundle" >&2; exit 1; }
    cp -R "$BUNDLES/$b" "$STAGE/$b"
  done
else
  sh "$ROOT/scripts/build-heif-bundle.sh" "$STAGE"
  sh "$ROOT/scripts/build-video-bundle.sh" "$STAGE"
fi
# The downloaded archive is kept outside the folder that ships.
FOTELA_RESTIC_WORK=${FOTELA_RESTIC_WORK:-$OUTDIR/.restic-work} \
  sh "$ROOT/scripts/fetch-restic.sh" "$STAGE" --target "$restic" >/dev/null
# YuNet and SFace only: EdgeFace is for personal, non-commercial use and
# does not ship in a release. The download is kept outside the folder.
FOTELA_FACE_MODELS_WORK=${FOTELA_FACE_MODELS_WORK:-$OUTDIR/.face-models-work} \
  sh "$ROOT/scripts/fetch-face-models.sh" "$STAGE" --no-edgeface >/dev/null

# AGPL-3.0 section 6: whoever gets the binaries can get the source they were
# built from. README.txt names that commit.
COMMIT=$(git -C "$ROOT" rev-parse HEAD)
cp "$ROOT/LICENSE" "$STAGE/licenses/"
cp "$ROOT/crates/fotela-raw/LICENSE-LGPL-2.1" "$STAGE/licenses/fotela-raw-LICENSE-LGPL-2.1"
cp "$ROOT/crates/fotela-raw/NOTICE" "$STAGE/licenses/fotela-raw-NOTICE"
# shellcheck disable=SC2086 # names without spaces, one argument each
python3 -I "$ROOT/scripts/crate-licences.py" "$ROOT/Cargo.toml" "$triple" \
  $PROGRAMS >"$STAGE/licenses/rust-crates.txt"

cat >"$STAGE/README.txt" <<README
fotela $VERSION for $TARGET

A file-first personal photo library. Everything it needs is in this folder;
nothing is installed and nothing is downloaded when it runs. Keep the folder
together: fotela looks for its helpers next to itself.

  fotela          the program: command line and web server
  fotela-raw      develops DNG photos (a separate program; LGPL-2.1, see licenses/)
  fotela-faces    finds faces and tells people apart (a separate program)
  fotela-search   finds photos by describing them (a separate program; its model is
                  installed by an administrator, or it runs on another computer:
                  fotela-search serve --listen)$worker
  fotela-heif/    decodes HEIC photos (see its MANIFEST.txt)
  fotela-video/   takes a frame of a video for its thumbnail (see its MANIFEST.txt)
  fotela-backup/  restic, which makes backups (see its MANIFEST.txt)
  fotela-face-models/  the models fotela-faces runs: YuNet and SFace (see its MANIFEST.txt)
  licenses/       fotela's licence (AGPL-3.0-only) and notices; the licences of the
                  Rust crates in its programs are in rust-crates.txt

First use:

  export FOTELA_DATA=~/fotela-data
  ./fotela init "\$FOTELA_DATA"
  ./fotela library create family
  ./fotela import ~/Pictures/some-folder --library family
  ./fotela serve                  # then open http://127.0.0.1:8470

To upgrade: stop fotela serve, replace this folder with the new one, start it
again.

Copyright (C) 2026 The fotela authors. fotela is free software under the GNU
Affero General Public License, version 3 (licenses/LICENSE); it comes with no
warranty. The source this build was made from:

  https://github.com/fotela-app/fotela/tree/$COMMIT
README

# A downloaded executable must be signed to run on Apple silicon; strip and
# the scripts above leave some unsigned. Apple notarises a program only with
# the hardened runtime and a timestamp, which an ad hoc signature cannot have.
if [ "$(uname -s)" = Darwin ]; then
  identity=${APPLE_SIGNING_IDENTITY:--}
  if [ "$identity" = - ]; then set --; else set -- --options runtime --timestamp; fi
  find "$STAGE" -type f \( -perm -u+x -o -name '*.dylib' \) | while read -r f; do
    if file -b "$f" | grep -q Mach-O; then codesign --force "$@" --sign "$identity" "$f"; fi
  done
fi

# No AppleDouble (._) files from macOS tar.
(cd "$OUTDIR" && COPYFILE_DISABLE=1 tar -czf "$NAME.tar.gz" "$NAME")
echo "$OUTDIR/$NAME.tar.gz"

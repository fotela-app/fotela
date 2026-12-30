#!/bin/sh
# Build the border file of place names: the administrative borders of the world
# from Overture Maps, as fotela reads them (docs/architecture/place-names.md).
# A maintainer's step: users never run it; fotela downloads the file it makes
# from a release of its own, when an administrator turns place names on.
#
#   scripts/build-places.sh <output-dir>
#
# Fetches the release named in scripts/places/pins.sh (about 5 GB read, 1.2 GB
# kept), makes the file in a virtual environment made from
# scripts/places/requirements.txt (Python 3.12, every package pinned), and
# checks the names of known places in it (scripts/places/expected.tsv). The
# same extract gives the same bytes. On success <output-dir> holds the file,
# the same gzipped, and the lines to paste into `known()` in crates/fotela-core/src/places.rs are printed.
#
# Overture keeps only its last two releases: keep the extract, in
# $FOTELA_PLACES_WORK when that is set, or else <output-dir>/.places/.
#
# Needs: uv (which fetches Python 3.12 if it is missing) and about 3 GB of disk.
# Tried on macOS 27 (arm64) only.
set -eu

HERE=$(cd "$(dirname "$0")" && pwd)
. "$HERE/places/pins.sh"

[ $# -eq 1 ] || { echo "usage: $0 <output-dir>" >&2; exit 2; }
command -v uv >/dev/null 2>&1 || { echo "uv is needed: https://docs.astral.sh/uv/" >&2; exit 1; }
mkdir -p "$1"
DEST=$(cd "$1" && pwd)
WORK=${FOTELA_PLACES_WORK:-$DEST/.places}
EXTRACT=$WORK/extract-$OVERTURE_RELEASE
mkdir -p "$EXTRACT"

VENV=$WORK/venv
if [ ! -x "$VENV/bin/python" ]; then
  uv venv --quiet --python 3.12 "$VENV"
fi
uv pip install --quiet --python "$VENV/bin/python" -r "$HERE/places/requirements.txt"

FILE=$DEST/places-$PLACES_ID.db
"$VENV/bin/python" "$HERE/places/fetch.py" "$OVERTURE_RELEASE" "$EXTRACT"
"$VENV/bin/python" "$HERE/places/build.py" "$EXTRACT" "$OVERTURE_RELEASE" "$PLACES_ID" "$FILE.part"
"$VENV/bin/python" "$HERE/places/check.py" "$FILE.part"
mv "$FILE.part" "$FILE"
mv "$FILE.part.gz" "$FILE.gz"

sha256() {
  if command -v sha256sum >/dev/null 2>&1; then sha256sum <"$1" | cut -d' ' -f1
  else shasum -a 256 <"$1" | cut -d' ' -f1; fi
}
bytes() { wc -c <"$1" | tr -d ' '; }
cat <<EOF

    id: "$PLACES_ID",
    url: "https://github.com/fotela-app/fotela/releases/download/places-$PLACES_ID/places-$PLACES_ID.db.gz",
    size: $(bytes "$FILE.gz"),
    sha256: "$(sha256 "$FILE.gz")",
    unpacked: $(bytes "$FILE"),
EOF

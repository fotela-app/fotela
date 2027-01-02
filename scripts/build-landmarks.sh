#!/bin/sh
# Build the landmark file of place names: parks, museums, monuments, peaks and
# other named places of the world from Overture Maps, as fotela reads them
# (docs/architecture/place-names.md). A maintainer's step: users never run it;
# fotela downloads the file it makes from a release of its own, when an
# administrator turns landmarks on.
#
#   scripts/build-landmarks.sh <output-dir>
#
# Fetches the release named in scripts/places/pins.sh (about 110 GB read, which
# takes hours; a run that was stopped goes on where it was), makes the file in
# a virtual environment made from scripts/places/requirements.txt (Python 3.12,
# every package pinned), and checks the known places of
# scripts/places/expected-landmarks.tsv in it. The same extract gives the same
# bytes. On success <output-dir> holds the file, the same gzipped, and the lines
# to paste into `known()` in crates/fotela-core/src/landmarks.rs are printed.
#
# Overture keeps only its last two releases: keep the extract, in
# $FOTELA_PLACES_WORK when that is set, or else <output-dir>/.places/.
#
# Needs: uv (which fetches Python 3.12 if it is missing). Tried on macOS 27
# (arm64) only.
set -eu

HERE=$(cd "$(dirname "$0")" && pwd)
. "$HERE/places/pins.sh"

[ $# -eq 1 ] || { echo "usage: $0 <output-dir>" >&2; exit 2; }
command -v uv >/dev/null 2>&1 || { echo "uv is needed: https://docs.astral.sh/uv/" >&2; exit 1; }
mkdir -p "$1"
DEST=$(cd "$1" && pwd)
WORK=${FOTELA_PLACES_WORK:-$DEST/.places}
EXTRACT=$WORK/landmarks-$OVERTURE_RELEASE
mkdir -p "$EXTRACT"

VENV=$WORK/venv
if [ ! -x "$VENV/bin/python" ]; then
  uv venv --quiet --python 3.12 "$VENV"
fi
uv pip install --quiet --python "$VENV/bin/python" -r "$HERE/places/requirements.txt"

FILE=$DEST/$LANDMARKS_ID.db
"$VENV/bin/python" "$HERE/places/fetch_landmarks.py" "$OVERTURE_RELEASE" "$EXTRACT"
"$VENV/bin/python" "$HERE/places/build_landmarks.py" "$EXTRACT" "$OVERTURE_RELEASE" "$LANDMARKS_ID" "$FILE.part"
"$VENV/bin/python" "$HERE/places/check_landmarks.py" "$FILE.part" "$LANDMARKS_AT_LEAST"
mv "$FILE.part" "$FILE"
mv "$FILE.part.gz" "$FILE.gz"

sha256() {
  if command -v sha256sum >/dev/null 2>&1; then sha256sum <"$1" | cut -d' ' -f1
  else shasum -a 256 <"$1" | cut -d' ' -f1; fi
}
bytes() { wc -c <"$1" | tr -d ' '; }
cat <<EOF

    id: "$LANDMARKS_ID",
    url: "https://github.com/fotela-app/fotela/releases/download/$LANDMARKS_ID/$LANDMARKS_ID.db.gz",
    size: $(bytes "$FILE.gz"),
    sha256: "$(sha256 "$FILE.gz")",
    unpacked: $(bytes "$FILE"),
EOF

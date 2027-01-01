#!/bin/sh
# Fetch the face models that ship next to the fotela executable.
#
#   scripts/fetch-face-models.sh <output-dir> [--no-edgeface]
#
# Produces <output-dir>/fotela-face-models/:
#
#   face_detection_yunet_2026may.onnx    YuNet: finds faces (MIT)
#   face_recognition_sface_2021dec.onnx  SFace: recognises them, the default (Apache-2.0)
#   edgeface_base.onnx                   EdgeFace-base: more accurate, for personal,
#                                        non-commercial use only (CC BY-NC-SA 4.0)
#   licenses/                            each model's licence or notice
#   MANIFEST.txt                         what each file is and where it comes from
#
# The face helper, fotela-faces (built by cargo next to fotela), runs these
# models as a separate program; nothing of them is linked into fotela.
# YuNet and SFace come from OpenCV's model zoo at a pinned commit. EdgeFace
# has no ONNX file upstream: the maintainer converted it once
# (scripts/convert-edgeface.sh) and published it, gzipped, as a release of its
# own, which this script fetches. Every file is checked against its SHA-256 in
# scripts/face-models/pins.sh; one that does not match is not installed, and
# the script fails.
#
# Should that release be gone, EdgeFace is left out with a message and the
# script still exits 0: fotela recognises faces with SFace without it.
# scripts/convert-edgeface.sh makes the file here and runs this script again.
#
# With --no-edgeface EdgeFace is never fetched, and one already in
# <output-dir>/fotela-face-models/ is removed: the release archives ship
# YuNet and SFace only (scripts/package-release.sh), and an administrator
# downloads EdgeFace on the page.
#
# Needs: curl, gzip, and sha256sum or shasum. Downloads are kept in
# $FOTELA_FACE_MODELS_WORK when that is set, or else in
# <output-dir>/.face-models/, and are not downloaded again. Tried on macOS 27
# (arm64).
set -eu

HERE=$(cd "$(dirname "$0")" && pwd)
. "$HERE/face-models/pins.sh"

NO_EDGEFACE=no
case $# in
  1) ;;
  2) [ "$2" = --no-edgeface ] || { echo "usage: $0 <output-dir> [--no-edgeface]" >&2; exit 2; }
     NO_EDGEFACE=yes ;;
  *) echo "usage: $0 <output-dir> [--no-edgeface]" >&2; exit 2 ;;
esac
mkdir -p "$1"
DEST=$(cd "$1" && pwd)
OUT=$DEST/fotela-face-models
WORK=${FOTELA_FACE_MODELS_WORK:-$DEST/.face-models}
mkdir -p "$WORK" "$OUT/licenses"

sha256() {
  # From stdin: sha256sum puts a backslash before the sum when a name has one.
  if command -v sha256sum >/dev/null 2>&1; then sha256sum <"$1" | cut -d' ' -f1
  else shasum -a 256 <"$1" | cut -d' ' -f1; fi
}

# matches <file> <sha256>: the file is there and is the pinned one.
matches() { [ -f "$1" ] && [ "$(sha256 "$1")" = "$2" ]; }

# fetch <file> <url> <sha256>: puts the checked file in $WORK. Returns 1 when
# the address answers 404; any other failure ends the script.
fetch() {
  matches "$WORK/$1" "$3" && return 0
  rm -f "$WORK/$1" "$WORK/$1.part"
  code=$(curl -sSL -o "$WORK/$1.part" -w '%{http_code}' "$2") || {
    rm -f "$WORK/$1.part"; echo "cannot download $2" >&2; exit 1; }
  if [ "$code" = 404 ]; then rm -f "$WORK/$1.part"; return 1; fi
  if [ "$code" != 200 ]; then
    rm -f "$WORK/$1.part"; echo "downloading $2 answered HTTP $code" >&2; exit 1
  fi
  got=$(sha256 "$WORK/$1.part")
  if [ "$got" != "$3" ]; then
    rm -f "$WORK/$1.part"
    echo "checksum mismatch for $2: got $got, want $3" >&2; exit 1
  fi
  mv "$WORK/$1.part" "$WORK/$1"
}

# put <file> <sha256>: from $WORK to $OUT, checked again on arrival. A half
# copy must not be taken for the model.
put() {
  matches "$OUT/$1" "$2" && return 0
  rm -f "$OUT/$1"
  cp "$WORK/$1" "$OUT/$1.part"
  matches "$OUT/$1.part" "$2" || { rm -f "$OUT/$1.part"; echo "$OUT/$1 changed while it was copied" >&2; exit 1; }
  mv "$OUT/$1.part" "$OUT/$1"
}

# Nothing unchecked stays where fotela would find it.
for pair in "$YUNET_FILE $YUNET_SHA256" "$SFACE_FILE $SFACE_SHA256" "$EDGEFACE_FILE $EDGEFACE_SHA256"; do
  file=${pair% *}
  if [ -f "$OUT/$file" ] && ! matches "$OUT/$file" "${pair#* }"; then rm -f "$OUT/$file"; fi
done

fetch "$YUNET_FILE" "$YUNET_URL" "$YUNET_SHA256"
put "$YUNET_FILE" "$YUNET_SHA256"
fetch "$SFACE_FILE" "$SFACE_URL" "$SFACE_SHA256"
put "$SFACE_FILE" "$SFACE_SHA256"
cp "$HERE/face-models/LICENSE-YuNet" "$HERE/face-models/LICENSE-SFace" "$OUT/licenses/"

EDGEFACE=yes
if [ $NO_EDGEFACE = yes ]; then
  EDGEFACE=no
  rm -f "$OUT/$EDGEFACE_FILE"
elif ! matches "$OUT/$EDGEFACE_FILE" "$EDGEFACE_SHA256"; then
  # One made here by convert-edgeface.sh is used as it is.
  if matches "$WORK/$EDGEFACE_FILE" "$EDGEFACE_SHA256"; then
    put "$EDGEFACE_FILE" "$EDGEFACE_SHA256"
  elif fetch "$EDGEFACE_FILE.gz" "$EDGEFACE_URL" "$EDGEFACE_GZ_SHA256"; then
    gzip -dc "$WORK/$EDGEFACE_FILE.gz" >"$WORK/$EDGEFACE_FILE"
    put "$EDGEFACE_FILE" "$EDGEFACE_SHA256"
  else
    EDGEFACE=no
  fi
fi
if [ $EDGEFACE = yes ]; then
  cp "$HERE/face-models/NOTICE-EdgeFace" "$OUT/licenses/"
  EDGEFACE_LINE="  $EDGEFACE_FILE   EdgeFace-base, CC BY-NC-SA 4.0: personal, non-commercial use only
    converted from $EDGEFACE_REPO
    (checkpoints/edgeface_base.pt at $EDGEFACE_COMMIT) by scripts/convert-edgeface.sh
    sha256 $EDGEFACE_SHA256
    licenses/NOTICE-EdgeFace has the authors, the licence and what was changed."
else
  rm -f "$OUT/licenses/NOTICE-EdgeFace"
  EDGEFACE_LINE="  EdgeFace-base is not included: fotela recognises faces with SFace."
  if [ $NO_EDGEFACE = no ]; then
    {
      echo "EdgeFace-base was not fetched: $EDGEFACE_URL is not there."
      echo "Make it with: scripts/convert-edgeface.sh $DEST"
    } >&2
  fi
fi

cat >"$OUT/MANIFEST.txt" <<MANIFEST
fotela-face-models: the models fotela-faces runs, as a separate program, to
find faces and tell people apart. fotela downloads no model by itself: only
EdgeFace-base, and only when an administrator chooses it.

  $YUNET_FILE   YuNet, MIT (licenses/LICENSE-YuNet)
    $YUNET_URL
    sha256 $YUNET_SHA256

  $SFACE_FILE   SFace, Apache-2.0 (licenses/LICENSE-SFace)
    $SFACE_URL
    sha256 $SFACE_SHA256

$EDGEFACE_LINE
MANIFEST
echo "$OUT"

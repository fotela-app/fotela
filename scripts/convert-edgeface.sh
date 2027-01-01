#!/bin/sh
# Convert EdgeFace-base from its PyTorch checkpoint to ONNX, for the face
# helper. A maintainer's step: users never run it, and never install PyTorch.
#
#   scripts/convert-edgeface.sh <output-dir>
#
# Downloads the authors' repository at a pinned commit, checks the
# checkpoint's SHA-256, exports it to ONNX in a virtual environment made from
# scripts/face-models/requirements.txt (Python 3.12, every package pinned),
# checks onnxruntime's output against PyTorch's, and checks the file's
# SHA-256 against the one pinned in scripts/face-models/pins.sh. The same
# inputs give the same bytes; a different result is an error, and nothing is
# installed. On success it runs scripts/fetch-face-models.sh <output-dir>,
# which puts the file in <output-dir>/fotela-face-models/ with its notice.
# Gzipped (gzip -9 -n), that is the file of the release face-edgeface-1, which
# fetch-face-models.sh and serve download.
#
# EdgeFace's weights are CC BY-NC-SA 4.0: personal, non-commercial use only
# (scripts/face-models/NOTICE-EdgeFace).
#
# Needs: curl, tar, uv (which fetches Python 3.12 if it is missing), and
# sha256sum or shasum; about 2 GB of disk for PyTorch. Work is kept in
# $FOTELA_FACE_MODELS_WORK when that is set, or else in
# <output-dir>/.face-models/. Tried on macOS 27 (arm64) only.
set -eu

HERE=$(cd "$(dirname "$0")" && pwd)
. "$HERE/face-models/pins.sh"

[ $# -eq 1 ] || { echo "usage: $0 <output-dir>" >&2; exit 2; }
command -v uv >/dev/null 2>&1 || { echo "uv is needed: https://docs.astral.sh/uv/" >&2; exit 1; }
mkdir -p "$1"
DEST=$(cd "$1" && pwd)
WORK=${FOTELA_FACE_MODELS_WORK:-$DEST/.face-models}
mkdir -p "$WORK"

sha256() {
  if command -v sha256sum >/dev/null 2>&1; then sha256sum <"$1" | cut -d' ' -f1
  else shasum -a 256 <"$1" | cut -d' ' -f1; fi
}

# The repository at the pinned commit, in a folder of its own: its code is
# run below (the model's definition), never from this script's folder.
ARCHIVE=$WORK/edgeface-$EDGEFACE_COMMIT.tar.gz
SRC=$WORK/edgeface-$EDGEFACE_COMMIT
if [ ! -f "$ARCHIVE" ]; then
  curl -fsSL -o "$ARCHIVE.part" "https://codeload.github.com/otroshi/edgeface/tar.gz/$EDGEFACE_COMMIT"
  mv "$ARCHIVE.part" "$ARCHIVE"
fi
rm -rf "$SRC"
mkdir -p "$SRC"
tar -xzf "$ARCHIVE" -C "$SRC" --strip-components 1
got=$(sha256 "$SRC/checkpoints/edgeface_base.pt")
if [ "$got" != "$EDGEFACE_CHECKPOINT_SHA256" ]; then
  echo "checksum mismatch for checkpoints/edgeface_base.pt: got $got, want $EDGEFACE_CHECKPOINT_SHA256" >&2
  exit 1
fi

VENV=$WORK/venv-edgeface
if [ ! -x "$VENV/bin/python" ]; then
  uv venv --quiet --python 3.12 "$VENV"
fi
uv pip install --quiet --python "$VENV/bin/python" -r "$HERE/face-models/requirements.txt"

rm -f "$WORK/$EDGEFACE_FILE" "$WORK/$EDGEFACE_FILE.part.onnx"
"$VENV/bin/python" -I "$HERE/face-models/export_edgeface.py" --repo "$SRC" --out "$WORK/$EDGEFACE_FILE.part.onnx"
got=$(sha256 "$WORK/$EDGEFACE_FILE.part.onnx")
if [ "$got" != "$EDGEFACE_SHA256" ]; then
  echo "the export is not the pinned file: got $got, want $EDGEFACE_SHA256" >&2
  echo "(kept as $WORK/$EDGEFACE_FILE.part.onnx to compare; nothing was installed)" >&2
  exit 1
fi
mv "$WORK/$EDGEFACE_FILE.part.onnx" "$WORK/$EDGEFACE_FILE"
FOTELA_FACE_MODELS_WORK=$WORK exec "$HERE/fetch-face-models.sh" "$DEST"

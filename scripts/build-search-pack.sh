#!/bin/sh
# Build the EmbeddingGemma 2 search pack: the files fotela's search helper
# runs. A maintainer's step: users never run it, and never install PyTorch;
# fotela downloads the files it makes from the release named in
# scripts/search-pack/pins.sh.
#
#   scripts/build-search-pack.sh <output-dir>
#
# Downloads the model and Google's published photo encoder at pinned
# revisions, makes the backbone and the token table in a virtual environment
# made from scripts/search-pack/requirements.txt (Python 3.12, every package
# pinned), and checks every file's SHA-256 against the pins: the same inputs
# give the same bytes, and a different result is an error. On success
# <output-dir>/eg2/ holds the pack's files with their licence and notice, and
# the lines to paste into fotela's list of packs are printed.
#
# Needs: curl, uv (which fetches Python 3.12 if it is missing), and sha256sum
# or shasum; about 6 GB of disk. Work is kept in $FOTELA_SEARCH_PACK_WORK when
# that is set, or else in <output-dir>/.search-pack/. Tried on macOS 27
# (arm64) only.
set -eu

HERE=$(cd "$(dirname "$0")" && pwd)
. "$HERE/search-pack/pins.sh"

[ $# -eq 1 ] || { echo "usage: $0 <output-dir>" >&2; exit 2; }
command -v uv >/dev/null 2>&1 || { echo "uv is needed: https://docs.astral.sh/uv/" >&2; exit 1; }
mkdir -p "$1"
DEST=$(cd "$1" && pwd)
WORK=${FOTELA_SEARCH_PACK_WORK:-$DEST/.search-pack}
OUT=$DEST/eg2
mkdir -p "$WORK"

sha256() {
  if command -v sha256sum >/dev/null 2>&1; then sha256sum <"$1" | cut -d' ' -f1
  else shasum -a 256 <"$1" | cut -d' ' -f1; fi
}
check() { # file want
  got=$(sha256 "$1")
  if [ "$got" != "$2" ]; then
    echo "checksum mismatch for $1: got $got, want $2 (nothing was installed)" >&2
    exit 1
  fi
}

VENV=$WORK/venv
if [ ! -x "$VENV/bin/python" ]; then
  uv venv --quiet --python 3.12 "$VENV"
fi
uv pip install --quiet --python "$VENV/bin/python" -r "$HERE/search-pack/requirements.txt"

# Both repositories at their pinned revisions, into a cache of their own.
"$VENV/bin/python" -I - "$WORK/hf" "$EG2_REPO" "$EG2_REVISION" "$EG2_ONNX_REPO" "$EG2_ONNX_REVISION" <<'PY'
import sys
from huggingface_hub import snapshot_download
cache, repo, rev, onnx_repo, onnx_rev = sys.argv[1:]
print(snapshot_download(repo, revision=rev, cache_dir=cache))
print(snapshot_download(onnx_repo, revision=onnx_rev, cache_dir=cache,
                        allow_patterns=["onnx/vision_encoder.onnx", "onnx/vision_encoder.onnx_data"]))
PY
MODEL=$WORK/hf/models--$(echo "$EG2_REPO" | sed 's|/|--|')/snapshots/$EG2_REVISION
ONNX=$WORK/hf/models--$(echo "$EG2_ONNX_REPO" | sed 's|/|--|')/snapshots/$EG2_ONNX_REVISION/onnx

PART=$WORK/eg2.part
rm -rf "$PART"
mkdir -p "$PART"
"$VENV/bin/python" -I "$HERE/search-pack/export_eg2.py" --model "$MODEL" --out "$PART"
cp "$ONNX/vision_encoder.onnx" "$ONNX/vision_encoder.onnx_data" "$PART/"
curl -fsSL -o "$PART/LICENSE-EmbeddingGemma2" "$APACHE_URL"
cp "$HERE/search-pack/NOTICE-EmbeddingGemma2" "$PART/"

check "$PART/vision_encoder.onnx" "$VISION_ENCODER_SHA256"
check "$PART/vision_encoder.onnx_data" "$VISION_ENCODER_DATA_SHA256"
check "$PART/backbone.onnx" "$BACKBONE_SHA256"
check "$PART/words.f32" "$WORDS_SHA256"
check "$PART/tokenizer.json" "$TOKENIZER_SHA256"
check "$PART/LICENSE-EmbeddingGemma2" "$APACHE_SHA256"

rm -rf "$OUT"
mv "$PART" "$OUT"
echo "the pack is in $OUT:"
for f in vision_encoder.onnx vision_encoder.onnx_data backbone.onnx words.f32 tokenizer.json LICENSE-EmbeddingGemma2 NOTICE-EmbeddingGemma2; do
  printf '  %s %s %s\n' "$f" "$(sha256 "$OUT/$f")" "$(wc -c <"$OUT/$f" | tr -d ' ')"
done

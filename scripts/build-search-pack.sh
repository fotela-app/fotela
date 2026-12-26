#!/bin/sh
# Build the two EmbeddingGemma 2 search packs, eg2 and eg2q8 (the same model with
# its weights in 8 bits): the files fotela's search helper runs. A maintainer's step: users never run it, and never install PyTorch;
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
# <output-dir>/eg2/ and <output-dir>/eg2q8/ hold the packs' files with their
# licence and notice, and the lines to paste into fotela's list of packs are
# printed.
#
# Needs: curl, cargo, uv (which fetches Python 3.12 if it is missing), and
# sha256sum or shasum; about 7 GB of disk. Work is kept in $FOTELA_SEARCH_PACK_WORK when
# that is set, or else in <output-dir>/.search-pack/. Tried on macOS 27
# (arm64) only.
set -eu

HERE=$(cd "$(dirname "$0")" && pwd)
. "$HERE/search-pack/pins.sh"

[ $# -eq 1 ] || { echo "usage: $0 <output-dir>" >&2; exit 2; }
command -v cargo >/dev/null 2>&1 || { echo "cargo is needed: https://rustup.rs/" >&2; exit 1; }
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

# The same model with its weights in 8 bits. Made by tract, which the search helper runs it with.
Q8_OUT=$DEST/eg2q8
Q8_PART=$WORK/eg2q8.part
rm -rf "$Q8_PART"
mkdir -p "$Q8_PART"
(cd "$HERE/.." && cargo run --quiet --release --locked -p fotela-search --example quantise_pack -- "$PART" "$Q8_PART")
cp "$PART/words.f32" "$PART/tokenizer.json" "$PART/LICENSE-EmbeddingGemma2" "$Q8_PART/"
cp "$HERE/search-pack/NOTICE-EmbeddingGemma2-8bit" "$Q8_PART/"

check "$Q8_PART/vision.q8.nnef.tar" "$VISION_Q8_SHA256"
check "$Q8_PART/backbone.q8.nnef.tar" "$BACKBONE_Q8_SHA256"

list() { # folder file...
  dir=$1
  shift
  echo "the pack is in $dir:"
  for f in "$@"; do
    printf '  %s %s %s\n' "$f" "$(sha256 "$dir/$f")" "$(wc -c <"$dir/$f" | tr -d ' ')"
  done
}
rm -rf "$OUT" "$Q8_OUT"
mv "$PART" "$OUT"
mv "$Q8_PART" "$Q8_OUT"
list "$OUT" vision_encoder.onnx vision_encoder.onnx_data backbone.onnx words.f32 tokenizer.json LICENSE-EmbeddingGemma2 NOTICE-EmbeddingGemma2
list "$Q8_OUT" vision.q8.nnef.tar backbone.q8.nnef.tar words.f32 tokenizer.json LICENSE-EmbeddingGemma2 NOTICE-EmbeddingGemma2-8bit

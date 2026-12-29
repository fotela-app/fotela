#!/bin/sh
# Try fotela with the programs that ship: the decoders, the RAW, face and search helpers, restic
# and, on Linux, the photo worker, each taken from an unpacked release and required to work.
#
#   scripts/test-shipped.sh <folder of the unpacked archive>
#
# Which tests: the `shipped` profile in .config/nextest.toml. This is not all of fotela's tests: those
# run on this code before a release (scripts/release-tested.sh). ci.yml has no decoders and no face
# models, so what needs them runs nowhere else.
#
# Needs cargo-nextest and a release build of the workspace's programs.
set -eu

[ $# -eq 1 ] && [ -x "$1/fotela" ] || { echo "usage: $0 <folder of the unpacked archive>" >&2; exit 2; }
shipped=$(cd "$1" && pwd)
if [ "$(uname -s)" = Linux ]; then
  export FOTELA_WORKER_DIR="$shipped" FOTELA_TEST_WORKER=works
fi
export FOTELA_HEIF_DIR="$shipped/fotela-heif" FOTELA_TEST_HEIF=included=works
export FOTELA_VIDEO_DIR="$shipped/fotela-video" FOTELA_TEST_VIDEO=included=works
export FOTELA_RAW_DIR="$shipped" FOTELA_TEST_RAW=works
export FOTELA_BACKUP_TOOL_DIR="$shipped/fotela-backup" FOTELA_TEST_BACKUP=works
export FOTELA_FACES_DIR="$shipped" FOTELA_TEST_FACES=sface=works
export FOTELA_SEARCH_DIR="$shipped"
# Only the test programs that hold them are built.
exec cargo nextest run --release --locked --profile shipped --lib --test integration \
  -p fotela -p fotela-core -p fotela-media -p fotela-store -p fotela-worker

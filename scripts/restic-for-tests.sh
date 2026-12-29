#!/bin/sh
# A restic for the tests, from the one that ships: the same program, whose new
# repositories open at once.
#
#   scripts/restic-for-tests.sh <folder of the real restic> <output-dir>
#   FOTELA_BACKUP_TOOL_DIR=<output-dir> FOTELA_TEST_BACKUP=works cargo nextest run ...
#
# restic makes a key of the password at every run, which takes half a second of
# processor time on purpose. The backup tests run it well over a thousand times on a few
# kilobytes. Here `init` alone is ours (restic-for-tests.py): it writes the
# repository restic would, with a key that costs nothing to make. Everything else
# is the real restic, and it checks such a repository before this script ends.
# What runs with the real `init`: the browser walks, the weekly macOS and
# Windows tests, and the tests of every release (scripts/test-shipped.sh).
#
# Linux and macOS. Needs: python3 with its venv module; `cryptography` is put
# in a virtual environment inside <output-dir>.
set -eu

[ $# -eq 2 ] || { echo "usage: $0 <folder of the real restic> <output-dir>" >&2; exit 2; }
HERE=$(cd "$(dirname "$0")" && pwd)
mkdir -p "$2"
OUT=$(cd "$2" && pwd)
# pip comes last: without it the environment was begun and not finished.
[ -x "$OUT/python/bin/pip" ] || python3 -m venv --clear "$OUT/python"
"$OUT/python/bin/pip" install --quiet --disable-pip-version-check cryptography==51.0.1
"$OUT/python/bin/python" "$HERE/restic-for-tests.py" setup "$1/restic" "$OUT"

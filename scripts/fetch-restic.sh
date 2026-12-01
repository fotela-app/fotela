#!/bin/sh
# Fetch the backup program that ships next to the fotela executable.
#
#   scripts/fetch-restic.sh <output-dir> [--target <os>-<arch>]
#
# Produces <output-dir>/fotela-backup/:
#
#   restic[.exe]    the official restic release, as published, unmodified
#   licenses/       every licence text and notice of what is inside it
#   MANIFEST.txt    what it is and where it and its sources come from
#
# fotela runs this restic as a separate program to make and restore backups;
# nothing of it is linked into fotela. Targets: darwin-arm64, darwin-amd64,
# linux-arm64, linux-amd64, windows-amd64; this machine's by default.
#
# Needs: curl, sha256sum or shasum, and bzip2 or python3 (Windows: unzip or python).
# The archive is kept in $FOTELA_RESTIC_WORK when that is set, or else in
# <output-dir>/.restic-<version>/, and is not downloaded again. Tried on macOS 27 (arm64).
set -eu

RESTIC=0.20.0
# From the release's SHA256SUMS as downloaded on 2026-12-01; they pin what is
# fetched, they do not vouch for it (the signature was not checked).
sum_of() {
  case $1 in
    darwin-amd64)  echo 21f0070ef2bc6f3da2e33c070628e3e026e5237ba5fcddb1f9e0e8cabdd809d5 ;;
    darwin-arm64)  echo 0962c515acd9fb6937a658e9d8505200f72a6a0c6a2d334c0290b8002377dfb7 ;;
    linux-amd64)   echo 0ccd9fa7885074a24603b051e01bf9bd8b5e45d6a1791e9d9887e9e9372107f7 ;;
    linux-arm64)   echo 1188daded239bccb5952a01d2ad33e77a0d3dc34f9d9fc1e7fdda618d44938ef ;;
    windows-amd64) echo bba9061c3dce081701ab353ec8cb73a78be73b71a538aad560f2d1067602b7fe ;;
    *) echo "no restic release is pinned for $1" >&2; return 1 ;;
  esac
}

usage() { echo "usage: $0 <output-dir> [--target <os>-<arch>]" >&2; exit 2; }
HERE=$(cd "$(dirname "$0")" && pwd)
[ $# -ge 1 ] || usage
DEST=$1; shift
TARGET=
if [ $# -gt 0 ]; then
  [ $# -eq 2 ] && [ "$1" = --target ] || usage
  TARGET=$2
fi
if [ -z "$TARGET" ]; then
  case $(uname -s) in
    Darwin) os=darwin ;;
    Linux)  os=linux ;;
    MINGW*|MSYS*|CYGWIN*) os=windows ;;
    *) echo "unknown system $(uname -s); give --target" >&2; exit 1 ;;
  esac
  case $(uname -m) in
    arm64|aarch64) arch=arm64 ;;
    x86_64|amd64)  arch=amd64 ;;
    *) echo "unknown machine $(uname -m); give --target" >&2; exit 1 ;;
  esac
  TARGET=$os-$arch
fi
WANT=$(sum_of "$TARGET") || exit 1

name=restic_${RESTIC}_$(echo "$TARGET" | tr - _)
case $TARGET in
  windows-*) ARCHIVE=$name.zip; PROGRAM=restic.exe ;;
  *)         ARCHIVE=$name.bz2; PROGRAM=restic ;;
esac
URL=https://github.com/restic/restic/releases/download/v$RESTIC/$ARCHIVE

mkdir -p "$DEST"
DEST=$(cd "$DEST" && pwd)
OUT=$DEST/fotela-backup
WORK=${FOTELA_RESTIC_WORK:-$DEST/.restic-$RESTIC}
mkdir -p "$WORK"

sha256() {
  # From stdin: sha256sum puts a backslash before the sum when a name has one.
  if command -v sha256sum >/dev/null 2>&1; then sha256sum <"$1" | cut -d' ' -f1
  else shasum -a 256 <"$1" | cut -d' ' -f1; fi
}

# A half download must not be taken for the archive.
if [ ! -f "$WORK/$ARCHIVE" ]; then
  curl -fsSL -o "$WORK/$ARCHIVE.part" "$URL"
  mv "$WORK/$ARCHIVE.part" "$WORK/$ARCHIVE"
fi
got=$(sha256 "$WORK/$ARCHIVE")
if [ "$got" != "$WANT" ]; then
  # Nothing unchecked stays where fotela would find it.
  rm -f "$OUT/restic" "$OUT/restic.exe"
  echo "checksum mismatch for $URL: got $got, want $WANT (remove $WORK/$ARCHIVE to fetch it again)" >&2
  exit 1
fi

mkdir -p "$OUT/licenses"
rm -f "$OUT/restic" "$OUT/restic.exe" "$OUT/$PROGRAM.part"
case $ARCHIVE in
  *.zip)
    # Git's bash has no unzip; a Windows machine has python3 or python, usually.
    if command -v unzip >/dev/null 2>&1; then unzip -p "$WORK/$ARCHIVE" "$name.exe" >"$OUT/$PROGRAM.part"
    else
      py=python3; command -v python3 >/dev/null 2>&1 || py=python
      "$py" -I -c 'import zipfile,sys; sys.stdout.buffer.write(zipfile.ZipFile(sys.argv[1]).read(sys.argv[2]))' "$WORK/$ARCHIVE" "$name.exe" >"$OUT/$PROGRAM.part"
    fi ;;
  *)
    if command -v bzip2 >/dev/null 2>&1; then bzip2 -dc "$WORK/$ARCHIVE" >"$OUT/$PROGRAM.part"
    else python3 -I -c 'import bz2,sys; sys.stdout.buffer.write(bz2.open(sys.argv[1]).read())' "$WORK/$ARCHIVE" >"$OUT/$PROGRAM.part"; fi ;;
esac
cp "$HERE/restic/LICENCES.txt" "$OUT/licenses/LICENCES.txt"

cat >"$OUT/MANIFEST.txt" <<MANIFEST
fotela-backup: the program fotela runs, as a separate program, to make and
restore backups.

  restic $RESTIC ($TARGET)   BSD-2-Clause, the official release, unmodified
    $URL
    sha256 $WANT

It contains one component under the Mozilla Public License 2.0,
github.com/hashicorp/golang-lru/v2 v2.0.7, unmodified. Its source:
    https://proxy.golang.org/github.com/hashicorp/golang-lru/v2/@v/v2.0.7.zip
    https://github.com/hashicorp/golang-lru/tree/v2.0.7
Everything else in it is under permissive licences. licenses/LICENCES.txt has
all the texts and notices, and names each component.
MANIFEST
# Last: the program is there only when everything beside it is.
chmod 755 "$OUT/$PROGRAM.part"
mv "$OUT/$PROGRAM.part" "$OUT/$PROGRAM"
echo "$OUT/$PROGRAM"

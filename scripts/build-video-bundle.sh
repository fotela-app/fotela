#!/bin/sh
# Build the video decoder that ships next to the fotela executable.
#
#   scripts/build-video-bundle.sh <output-dir>
#
# Produces <output-dir>/fotela-video/:
#
#   ffmpeg          a decode-only ffmpeg, LGPL-2.1-or-later, its libraries
#                   linked in statically
#   licenses/       the licence texts
#   MANIFEST.txt    what was built from what, and how
#
# fotela runs this ffmpeg as a separate program to take one frame of a video
# for its thumbnail; nothing of it is linked into fotela. It is configured
# from nothing (--disable-everything) up to exactly what that needs: three
# demuxers, the decoders for the codecs found in phone and camera videos, the
# filters that turn a frame upright, the PPM encoder, and the file and pipe
# protocols. No network protocols, no hardware decoders, no GPL or non-free
# parts, and nothing found on the build machine is picked up
# (--disable-autodetect). The configure line is in MANIFEST.txt.
#
# Needs: a C compiler, make, curl, tar with xz support, and sha256sum or
# shasum; on x86_64 also nasm. Tested on macOS 27 (arm64).
set -eu

FFMPEG=9.1
FFMPEG_SHA256=1a4d394ae63d190a526cd052eb4415c156b5c5e2df37efab41a7de0b8fde2433
# The checksum is that of the release archive as downloaded on 2026-11-25;
# it pins what is built, it does not vouch for it.

[ $# -eq 1 ] || { echo "usage: $0 <output-dir>" >&2; exit 2; }
mkdir -p "$1"
OUT=$(cd "$1" && pwd)/fotela-video
WORK=${FOTELA_VIDEO_WORK:-$(mktemp -d)}
JOBS=$(getconf _NPROCESSORS_ONLN 2>/dev/null || echo 2)
mkdir -p "$WORK/src"

sha256() {
  if command -v sha256sum >/dev/null 2>&1; then sha256sum "$1" | cut -d' ' -f1
  else shasum -a 256 "$1" | cut -d' ' -f1; fi
}

URL="https://ffmpeg.org/releases/ffmpeg-$FFMPEG.tar.xz"
ARCHIVE=$WORK/src/ffmpeg-$FFMPEG.tar.xz
[ -f "$ARCHIVE" ] || curl -fsSL -o "$ARCHIVE" "$URL"
got=$(sha256 "$ARCHIVE")
[ "$got" = "$FFMPEG_SHA256" ] || { echo "checksum mismatch for $URL: got $got, want $FFMPEG_SHA256" >&2; exit 1; }
SRC=$WORK/src/ffmpeg-$FFMPEG
rm -rf "$SRC"
tar -xJf "$ARCHIVE" -C "$WORK/src"

# What a frame needs, and nothing else. Each decoder is here for a reason:
# h264 and hevc (phones), mjpeg and mpeg4 (old cameras' AVI), h263 (old 3GP),
# vp8 and vp9 (WebM, which fotela imports).
DEMUXERS=mov,matroska,avi
DECODERS=h264,hevc,mjpeg,mpeg4,h263,vp8,vp9
PARSERS=h264,hevc,mjpeg,mpeg4video,h263,vp8,vp9
BSFS=vp9_superframe_split
# Accurate seeking trims; turning upright is transpose/hflip/vflip (rotate
# for other angles); the rest is plumbing between them.
FILTERS=buffer,buffersink,format,null,scale,trim,setpts,transpose,hflip,vflip,rotate
ASM=
case $(uname -m) in
  x86_64|amd64|i?86) command -v nasm >/dev/null 2>&1 || ASM=--disable-x86asm ;;
esac

# The program keeps its configure line and prefix, and ships: a prefix of its own, not the work
# folder, which would name this computer's user.
CONFIGURE="--prefix=/usr/local \
  --disable-everything --disable-autodetect --disable-network --disable-doc \
  --disable-debug --disable-shared --enable-static \
  --disable-programs --enable-ffmpeg \
  --disable-avdevice --disable-swresample \
  --enable-avformat --enable-avcodec --enable-avfilter --enable-swscale \
  --enable-protocol=file,pipe \
  --enable-demuxer=$DEMUXERS \
  --enable-decoder=$DECODERS \
  --enable-parser=$PARSERS \
  --enable-bsf=$BSFS \
  --enable-filter=$FILTERS \
  --enable-encoder=ppm \
  --enable-muxer=image2pipe \
  $ASM"

(cd "$SRC" && ./configure $CONFIGURE) >"$WORK/configure.log" 2>&1 || { tail -40 "$WORK/configure.log" >&2; exit 1; }
# Neither the GPL nor version 3 of the LGPL may have been switched on.
grep -q '^License: LGPL version 2.1 or later' "$WORK/configure.log" || {
  grep '^License' "$WORK/configure.log" >&2
  echo "the configured licence is not LGPL 2.1 or later" >&2
  exit 1
}
make -C "$SRC" -j "$JOBS" >"$WORK/build.log" 2>&1 || { tail -40 "$WORK/build.log" >&2; exit 1; }

# Start from an empty folder: files of an earlier build must not linger.
if [ -d "$OUT" ]; then
  find "$OUT" -type f -exec rm -f {} +
fi
mkdir -p "$OUT/licenses"
cp "$SRC/ffmpeg" "$OUT/ffmpeg"
strip "$OUT/ffmpeg" 2>/dev/null || true

# The executable may need nothing beyond the operating system's C runtime:
# a decoder that only runs where it was built is no use.
case $(uname -s) in
  Darwin) deps=$(otool -L "$OUT/ffmpeg" | tail -n +2 | awk '{print $1}') ;;
  *)      deps=$(readelf -d "$OUT/ffmpeg" | sed -n 's/.*(NEEDED).*\[\(.*\)\]/\1/p') ;;
esac
for dep in $deps; do
  case $dep in
    libc.so.*|libm.so.*|libpthread.so.*|libdl.so.*|ld-linux*|libgcc_s.so.*) ;;
    /usr/lib/libSystem.B.dylib) ;;
    # libavutil names CoreFoundation, CoreVideo and CoreMedia on macOS
    # whatever is configured; they are part of every macOS installation.
    /System/Library/Frameworks/*.framework/*) ;;
    *) echo "ffmpeg depends on $dep, which would not be on a user's machine" >&2; exit 1 ;;
  esac
done

# No way out: the only protocols are local files and pipes.
protocols=$("$OUT/ffmpeg" -hide_banner -protocols 2>/dev/null | sed -n '/^Input:/,$p' | grep -v ':' | sort -u | tr -d ' ' | tr '\n' ' ')
[ "$protocols" = "file pipe " ] || { echo "unexpected protocols: $protocols" >&2; exit 1; }

cp "$SRC/COPYING.LGPLv2.1" "$OUT/licenses/COPYING.LGPLv2.1"
cp "$SRC/LICENSE.md"       "$OUT/licenses/ffmpeg-LICENSE.md"
cp "$SRC/CREDITS"          "$OUT/licenses/ffmpeg-CREDITS"

cat >"$OUT/MANIFEST.txt" <<MANIFEST
fotela-video: the video decoder fotela runs as a separate program, to take
one frame of a video for its thumbnail.

Built by scripts/build-video-bundle.sh for $(uname -s) $(uname -m) from:

  FFmpeg $FFMPEG   LGPL-2.1-or-later (no GPL, no version 3, no non-free parts)
    $URL
    sha256 $FFMPEG_SHA256

Configured with:

  ./configure $(echo $CONFIGURE | sed "s|--prefix=[^ ]* ||")

The executable is an unmodified build of those sources with its libraries
linked in statically. To rebuild or replace it, run the script above, or
build the same FFmpeg version with your own changes and put your ffmpeg in
this folder. The licence texts are in licenses/. H.264, HEVC, MPEG-4 Part 2
and H.263 are covered by patents in some countries; whether you may use this
decoder where you live is for you to judge.
MANIFEST

echo "built $OUT"

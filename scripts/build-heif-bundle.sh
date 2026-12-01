#!/bin/sh
# Build the HEIC decoder that ships next to the fotela executable.
#
#   scripts/build-heif-bundle.sh <output-dir>
#
# Produces <output-dir>/fotela-heif/:
#
#   heif-dec              libheif's command-line decoder (MIT)
#   lib/libheif.*         LGPL-3.0, a separate shared library
#   lib/libde265.*        LGPL-3.0, a separate shared library
#   licenses/             the licence texts of everything inside
#   MANIFEST.txt          what was built from what
#
# fotela runs heif-dec as a separate program; nothing here is linked into
# fotela itself. The two LGPL libraries stay ordinary shared libraries that
# can be replaced by other builds of the same version. libjpeg-turbo (BSD
# style) is linked into heif-dec statically; it is how the decoded picture
# is handed back.
#
# No encoders and no other codecs are built: HEVC decoding only. In
# particular x265 and x264 (GPL) are switched off explicitly.
#
# Needs: a C and C++ compiler, cmake, make, curl, tar, and sha256sum or
# shasum. Tested on Debian 13 (arm64) and macOS 27 (arm64).
set -eu

LIBHEIF=1.23.6
LIBHEIF_SHA256=4484346dc5995319dbc11e3a1c35d0a2ec46511ce370900869337fd2c7033125
LIBDE265=1.1.3
LIBDE265_SHA256=554228bd17788c99a7e63b37ab5634722190e6e2bf60c1dcb01cef328e133905
JPEGTURBO=3.2.1
JPEGTURBO_SHA256=c27ad72a68da151177929aa969ae773a2da5ac2af9ce946079314fdac8cece7f
# The checksums are those of the release archives as downloaded on
# 2026-11-25; they pin what is built, they do not vouch for it.

[ $# -eq 1 ] || { echo "usage: $0 <output-dir>" >&2; exit 2; }
mkdir -p "$1"
OUT=$(cd "$1" && pwd)/fotela-heif
WORK=${FOTELA_HEIF_WORK:-$(mktemp -d)}
PREFIX=$WORK/prefix
JOBS=$(getconf _NPROCESSORS_ONLN 2>/dev/null || echo 2)
mkdir -p "$WORK/src" "$PREFIX"

case $(uname -s) in
  Darwin) ORIGIN='@loader_path'; SO='dylib' ;;
  *)      ORIGIN='$ORIGIN';      SO='so'    ;;
esac

sha256() {
  if command -v sha256sum >/dev/null 2>&1; then sha256sum "$1" | cut -d' ' -f1
  else shasum -a 256 "$1" | cut -d' ' -f1; fi
}

fetch() { # url sha256
  file=$WORK/src/$(basename "$1")
  [ -f "$file" ] || curl -fsSL -o "$file" "$1"
  got=$(sha256 "$file")
  [ "$got" = "$2" ] || { echo "checksum mismatch for $1: got $got, want $2" >&2; exit 1; }
  tar -xzf "$file" -C "$WORK/src"
}

fetch "https://github.com/libjpeg-turbo/libjpeg-turbo/releases/download/$JPEGTURBO/libjpeg-turbo-$JPEGTURBO.tar.gz" "$JPEGTURBO_SHA256"
fetch "https://github.com/strukturag/libde265/releases/download/v$LIBDE265/libde265-$LIBDE265.tar.gz" "$LIBDE265_SHA256"
fetch "https://github.com/strukturag/libheif/releases/download/v$LIBHEIF/libheif-$LIBHEIF.tar.gz" "$LIBHEIF_SHA256"

build() { # source-dir, then cmake options
  src=$1; shift
  cmake -S "$src" -B "$src/_build" \
    -DCMAKE_BUILD_TYPE=Release \
    -DCMAKE_INSTALL_PREFIX="$PREFIX" \
    -DCMAKE_INSTALL_LIBDIR=lib \
    -DCMAKE_PREFIX_PATH="$PREFIX" \
    "$@" >"$src/_configure.log" 2>&1 || { tail -40 "$src/_configure.log" >&2; exit 1; }
  cmake --build "$src/_build" -j "$JOBS" >"$src/_build.log" 2>&1 || { tail -40 "$src/_build.log" >&2; exit 1; }
  cmake --install "$src/_build" >/dev/null
}

# libjpeg-turbo: a static library only, to be absorbed by heif-dec.
build "$WORK/src/libjpeg-turbo-$JPEGTURBO" \
  -DENABLE_SHARED=OFF -DENABLE_STATIC=ON -DCMAKE_POSITION_INDEPENDENT_CODE=ON \
  -DWITH_TURBOJPEG=OFF -DWITH_TOOLS=OFF -DWITH_TESTS=OFF

# libde265: the HEVC decoder, shared.
build "$WORK/src/libde265-$LIBDE265" \
  -DBUILD_SHARED_LIBS=ON -DENABLE_SDL=OFF -DENABLE_ENCODER=OFF \
  -DENABLE_SHERLOCK265=OFF -DENABLE_INTERNAL_DEVELOPMENT_TOOLS=OFF -DWITH_FUZZERS=OFF \
  -DCMAKE_INSTALL_RPATH="$ORIGIN"

# libheif and heif-dec. Everything that could pull in another library is
# switched off by name, so that what happens to be installed on the build
# machine cannot end up as a dependency.
build "$WORK/src/libheif-$LIBHEIF" \
  -DBUILD_SHARED_LIBS=ON \
  -DWITH_LIBDE265=ON -DWITH_LIBDE265_PLUGIN=OFF \
  -DWITH_X265=OFF -DWITH_X264=OFF -DWITH_KVAZAAR=OFF -DWITH_UVG266=OFF \
  -DWITH_VVDEC=OFF -DWITH_VVENC=OFF -DWITH_OpenH264_DECODER=OFF \
  -DWITH_DAV1D=OFF -DWITH_AOM_DECODER=OFF -DWITH_AOM_ENCODER=OFF \
  -DWITH_SvtEnc=OFF -DWITH_RAV1E=OFF -DWITH_JPEG_DECODER=OFF -DWITH_JPEG_ENCODER=OFF \
  -DWITH_OpenJPEG_ENCODER=OFF -DWITH_OpenJPEG_DECODER=OFF -DWITH_FFMPEG_DECODER=OFF \
  -DWITH_OPENJPH_ENCODER=OFF -DWITH_UNCOMPRESSED_CODEC=OFF -DWITH_HEADER_COMPRESSION=OFF \
  -DWITH_LIBSHARPYUV=OFF -DENABLE_PLUGIN_LOADING=OFF \
  -DWITH_EXAMPLES=ON -DWITH_EXAMPLE_HEIF_THUMB=OFF -DWITH_EXAMPLE_HEIF_VIEW=OFF \
  -DWITH_GDK_PIXBUF=OFF -DBUILD_TESTING=OFF -DBUILD_DOCUMENTATION=OFF \
  -DCMAKE_DISABLE_FIND_PACKAGE_TIFF=ON -DCMAKE_DISABLE_FIND_PACKAGE_PNG=ON \
  -DCMAKE_DISABLE_FIND_PACKAGE_WEBP=ON -DCMAKE_DISABLE_FIND_PACKAGE_ZLIB=ON \
  -DCMAKE_DISABLE_FIND_PACKAGE_Brotli=ON -DCMAKE_DISABLE_FIND_PACKAGE_SDL2=ON \
  -DCMAKE_DISABLE_FIND_PACKAGE_Doxygen=ON \
  -DJPEG_LIBRARY="$PREFIX/lib/libjpeg.a" -DJPEG_INCLUDE_DIR="$PREFIX/include" \
  -DCMAKE_INSTALL_RPATH="$ORIGIN/lib;$ORIGIN"

# Start from an empty folder: files of an earlier build must not linger.
if [ -d "$OUT" ]; then
  find "$OUT" -type f -exec rm -f {} +
fi
mkdir -p "$OUT/lib" "$OUT/licenses"
cp "$PREFIX/bin/heif-dec" "$OUT/heif-dec"
# The versioned names the loader asks for, as real files (no symlinks, so
# the folder survives any archive format).
for lib in libheif libde265; do
  for f in "$PREFIX"/lib/$lib*.$SO* "$PREFIX"/lib/$lib.*.$SO; do
    [ -f "$f" ] || continue
    [ -L "$f" ] && continue
    case $SO in
      so)    soname=$(readelf -d "$f" | sed -n 's/.*SONAME.*\[\(.*\)\]/\1/p') ;;
      dylib) soname=$(basename "$(otool -D "$f" | tail -1)") ;;
    esac
    cp "$f" "$OUT/lib/$soname"
  done
done

# Nothing may depend on a library that is not in this folder or part of the
# operating system: a decoder that only runs where it was built is no use.
needed() {
  case $SO in
    so)    readelf -d "$1" | sed -n 's/.*(NEEDED).*\[\(.*\)\]/\1/p' ;;
    dylib) otool -L "$1" | tail -n +2 | awk '{print $1}' ;;
  esac
}
for f in "$OUT/heif-dec" "$OUT"/lib/*; do
  for dep in $(needed "$f"); do
    case $dep in
      libheif.so.*|libde265.so.*|@rpath/libheif.*|@rpath/libde265.*) ;;
      libc.so.*|libm.so.*|libstdc++.so.*|libgcc_s.so.*|libpthread.so.*|libdl.so.*|ld-linux*) ;;
      /usr/lib/libSystem.B.dylib|/usr/lib/libc++.1.dylib) ;;
      *) echo "$(basename "$f") depends on $dep, which would not be on a user's machine" >&2; exit 1 ;;
    esac
  done
done

cp "$WORK/src/libheif-$LIBHEIF/COPYING"            "$OUT/licenses/libheif-COPYING.txt"
cp "$WORK/src/libheif-$LIBHEIF/examples/COPYING"   "$OUT/licenses/heif-dec-COPYING.txt"
cp "$WORK/src/libde265-$LIBDE265/COPYING"          "$OUT/licenses/libde265-COPYING.txt"
cp "$WORK/src/libjpeg-turbo-$JPEGTURBO/LICENSE.md" "$OUT/licenses/libjpeg-turbo-LICENSE.md"
cp "$WORK/src/libjpeg-turbo-$JPEGTURBO/README.ijg" "$OUT/licenses/libjpeg-turbo-README.ijg"

cat >"$OUT/MANIFEST.txt" <<MANIFEST
fotela-heif: the HEIC decoder fotela runs as a separate program.

Built by scripts/build-heif-bundle.sh for $(uname -s) $(uname -m) from:

  libheif        $LIBHEIF   LGPL-3.0-or-later (library), MIT (heif-dec)
    https://github.com/strukturag/libheif/releases/download/v$LIBHEIF/libheif-$LIBHEIF.tar.gz
    sha256 $LIBHEIF_SHA256
  libde265       $LIBDE265    LGPL-3.0-or-later
    https://github.com/strukturag/libde265/releases/download/v$LIBDE265/libde265-$LIBDE265.tar.gz
    sha256 $LIBDE265_SHA256
  libjpeg-turbo  $JPEGTURBO    IJG, BSD-3-Clause, zlib (linked into heif-dec)
    https://github.com/libjpeg-turbo/libjpeg-turbo/releases/download/$JPEGTURBO/libjpeg-turbo-$JPEGTURBO.tar.gz
    sha256 $JPEGTURBO_SHA256

The shared libraries in lib/ are unmodified builds of those sources and may
be replaced by other builds with the same library version. The licence
texts are in licenses/. HEVC is covered by patents in some countries;
whether you may use this decoder where you live is for you to judge.
MANIFEST

echo "built $OUT"

# fotela-raw

A small separate program that develops a camera RAW file (DNG at present) into
an ordinary picture, so that fotela can make thumbnails of it. fotela never
links RAW-decoding code: the library used here, `rawler`, is LGPL-2.1, so fotela
runs this program as a child process instead.

fotela finds it next to its own executable, or in the folder named by the
`FOTELA_RAW_DIR` environment variable (and only there when that is set). It is
never looked up on `PATH`. Before using it, fotela checks it on a known
synthetic DNG and uses it only if the picture comes out right.

## Interface

- `fotela-raw develop`: reads the whole RAW file from stdin and writes the
  developed picture to stdout.
- `fotela-raw develop --max-edge <N>`: the same, scaled so that its longer side
  is at most N (N at least 1), exactly as fotela scales a picture
  (`DynamicImage::thumbnail`); a picture already that small is written as is.
- `fotela-raw --version`: prints `fotela-raw <version>` and exits 0.
- Anything else prints a usage line to stderr and exits 2.

The picture is a binary PPM (P6), 8 bits per channel, sRGB, cut to the file's
default crop. It is not turned: no orientation is applied, fotela does that
itself, exactly once. The program reads nothing but stdin and opens no network
connection.

Exit codes: 0 success, 1 the input could not be decoded or developed or the
output could not be written (one line starting `fotela-raw: ` on stderr, nothing
on stdout), 2 usage error.

## Trying it by hand

```sh
cargo build --release -p fotela-raw
target/release/fotela-raw --version
target/release/fotela-raw develop < crates/fotela-media/assets/quarters.dng > /tmp/quarters.ppm
```

## Licence

The source is AGPL-3.0-only, like the rest of fotela; the built executable
contains `rawler` under the LGPL-2.1. See `NOTICE` and `LICENSE-LGPL-2.1`.

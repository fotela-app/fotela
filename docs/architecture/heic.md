---
title: HEIC decoding
status: current
last_reviewed: 2026-12-25
applies_to: [crates/fotela-media/src/heif.rs, crates/fotela-media/src/icc.rs, scripts/build-heif-bundle.sh]
---

# HEIC decoding

HEIC is decoded by a separate program, never by code linked into fotela (`fotela-media/src/heif.rs`). Candidates in order: the bundled `fotela-heif/heif-dec` (`FOTELA_HEIF_DIR`, then beside the executable, after symbolic links), then `heif-dec`, `heif-convert` (its name before libheif 1.18) or `ffmpeg` on `PATH`. A candidate is used only after it decodes the embedded known picture (`assets/tiled-rotated.heic`) to the right size and colours: Debian's ffmpeg 7.1 returns one 512×512 tile of an iPhone photo with exit code 0. The self-check does not look at colour profiles; `assets/display-p3.heic` is the picture the profile tests use. For HEIC the decoder's rotation is final and the sidecar's EXIF orientation is not applied on top; for JPEG and the other built-in formats the sidecar orientation is applied exactly once.

## 17. HEIC decoding

A time-boxed trial on 2026-11-25 answered one question: what decodes HEIC for thumbnails.

**Conclusion (decided by the user on 2026-11-25): the decoder is shipped with fotela, and the user does not have to install anything.** The way to do it is to put a `fotela-heif/` folder next to the executable. It holds libheif's command-line decoder `heif-dec` and its two dynamic libraries, and fotela calls it as a separate program. A `heif-dec` or ffmpeg on `PATH` is only a fallback for builds without this folder (for example during development).

The user also considered another way, "download it on first run". It was not adopted: it conflicts with "zero outbound connections by default" (plan §3.12), and it needs a trusted place to host the binary.

The plan's D9 and D16 say that a separate decoder program is shipped with the package and called at run time, not that dynamic libraries are loaded at run time. The libraries are the same two and the licence handling is the same (see 17.7); they are just not loaded into this process.

### 17.1 What was tested

The samples were 40 real HEIC files from the acceptance library (iPhone 8 and iPhone XS Max; 18 need no rotation, 22 have orientation 6, one of them a 16382 × 3724 panorama), plus a few synthetic files (made with `sips`, orientations 3, 6 and 8). The reference was macOS's own decoding (`sips` and Quick Look). Similarity is measured with SSIM, after scaling both to the same size.

| Decoder | Result | Time per picture of 12 megapixels | Notes |
|---|---|---|---|
| ffmpeg 9.1 (this macOS machine) | 40/40 correct, orientation correct | about 0.10 s | SSIM 0.95–0.98 against the macOS result |
| ffmpeg 7.1.5 (shipped with Debian 13) | **wrong** | n/a | No error; it returns one 512 × 512 tile. None of the mapping options tried could put the whole picture together |
| libheif 1.23.6 + libde265 1.0.15 (Debian 13, `heif-dec`) | 40/40 correct, orientation correct | about 0.11 s (JPEG output; PNG output takes 1.7 s) | SSIM 0.999 against ffmpeg 9.1 |
| macOS ImageIO (`sips`) | correct | about 0.17 s | macOS only; `sips` does not apply the orientation |

ffmpeg 8.x was not tested. Windows was not tested. The samples come from only two iPhone models; there are no HEIC files from Samsung or other sources.

### 17.2 Four findings

1. **"ffmpeg is installed" does not mean it works.** 7.1 decodes an iPhone photo without an error and gives only the top-left piece. So the decision cannot be made from the version number or from "does it start". The decoder must first decode a picture with a known answer: `fotela-media/assets/tiled-rotated.heic` (2.6 KB, 12 tiles, with rotation, four quadrants in four colours). It is enabled only when the size and the colours of the four quadrants are right. This one check separates 7.1 from 9.1, and it also decides on 8.x, which was not tested. 
2. **The orientation of a HEIC is the rotation property in the file structure, not EXIF.** Both decoders rotate the picture upright by this property themselves. An iPhone also writes EXIF orientation 6 (a HEIC made by `sips` has both too), and rotating once more by the orientation in the sidecar would turn it too far. So for HEIC: the decoder's output is final in orientation, and the sidecar's orientation is no longer used. (JPEG and the others are still rotated by the sidecar's orientation, because those decoders do not handle orientation.)
3. **`heif-dec` "succeeds" on a truncated file.** It prints a warning, exits with 0 and writes a picture of full size with the tiles missing. The prototype collects its stderr and treats `Invalid input` as a failure. ffmpeg 9.1 reports an error and exits on the same file.
4. **Colour**: all 40 real files are Display P3. The pixels from the two external decoders are not colour-converted. The prototype's thumbnails then carried no ICC, and looked slightly paler in the browser than the original. This is solved in 17.8.

### 17.3 Why "call a separate program" and not "load a dynamic library"

| | Call a shipped separate program (adopted) | Load the dynamic library into this process |
|---|---|---|
| LGPL code in this program | none | none, but one must write the C interface bindings and `unsafe` code |
| The decoder crashes or is taken over by a malicious file | only that child process is affected | it happens inside this process |
| Speed | one more process start and one JPEG round trip per picture, measured at about 0.12–0.14 s each | faster, and it can decode straight to the reduced size |
| What the user must do | install nothing | install nothing |
| Build | fotela's own build needs no extra library; the decoder is built separately by a script | same, plus the bindings |

If fotela ever moves to in-process loading, only the layer `fotela-media/src/heif.rs` changes.

### 17.4 What the code does

- `fotela-media/src/heif.rs`: the candidates, in order, are the shipped decoder (the folder named by the environment variable `FOTELA_HEIF_DIR`, then `fotela-heif/` beside the executable), `heif-dec` on `PATH`, `heif-convert` (the old name of the same program) and `ffmpeg`. On first use each is checked against the known picture, the first that passes is taken, and the check runs only once per process. The shipped one must pass it too.
- To decode, it reads the original from the storage layer and writes it to a temporary folder (the storage layer gives out no paths), starts the decoder directly without a shell, and has the output written to a file; after a 60-second timeout it kills the decoder; the temporary folder and everything in it is deleted when the function returns.
- When the sidecar has a width and height, it checks once more: if the decoded size is neither width × height nor height × width, it refuses.
- What cannot be decoded is still not cached and returns 404, and the page draws a placeholder cell. At start, `serve` prints which decoder is used, or says that none was found.
- Only `image/heic` is enabled. `image/heif` and AVIF have no samples and are not enabled.

### 17.5 Verification

- The HEIC tests report which decoder was actually tested; the environment variable `FOTELA_TEST_HEIF` can state what is expected, and the tests fail if it does not hold, and also if a decoder named in the expectation was not tried.
  - macOS (arm64): `included=works,ffmpeg=works` passed. There was no `heif-dec` on `PATH` on that machine, so that case was not tested there.
  - Linux (arm64 Debian container): `included=works,heif-dec=works,ffmpeg=refused` passed. The shipped one is first in the order; 7.1 is indeed kept out.
  - CI has no HEIC decoder, so the HEIC tests there prove nothing; the release workflow builds the bundle on each target and runs the tests with it (see [CI and releases](../guides/ci-and-releases.md)).
- Real data (this machine, through ffmpeg 9.1): both thumbnail sizes of all 40 HEIC files are made; the 1440 size compared with Quick Look's thumbnail has SSIM 0.90–0.98, and the 22 files that need rotation have the same size as Quick Look's, with a lowest SSIM of 0.917 (compared against a reference with the wrong orientation this number is below 0.35). The truth files and the index are unchanged before and after.
- Real data (Linux container, through the shipped decoder): 40/40 decoded; compared one by one with the output of Debian's own `heif-dec`, SSIM is 1 for all, and the average is 138 ms per picture.
- Real data (this machine, the shipped decoder): 40/40 decoded; compared one by one with the output of ffmpeg 9.1, the lowest SSIM is 0.988 (the difference comes from its output being JPEG).
- The real-data checks above were numbers only; the pictures were not looked at.

### 17.6 What is not done

- **The decoder bundle for Windows has not been built**, and the script has no Windows branch. macOS x86_64 has not been built either.
- **"Shipped with fotela"**: `.github/workflows/release.yml` builds the bundle with `scripts/build-heif-bundle.sh` for `linux-x86_64`, `linux-arm64` and `macos-arm64` and puts it into each release archive (see [CI and releases](../guides/ci-and-releases.md)). Only macOS arm64 and Linux arm64 (a container) have been built and run by hand on a real machine of the author's.
- The macOS bundle has only an ad-hoc signature, with no developer signature and no notarisation.
- The Linux bundle depends on the system's C/C++ runtime libraries (`libstdc++`, `libgcc_s`, `libc`), and it cannot run on a system without them, such as Alpine.
- Colour: thumbnails now carry the original's ICC (17.8). What is not done: converting the pixels to sRGB, HEIC files that have only `nclx` code points and no ICC, HDR gain maps, wide-gamut video.
- `image/heif`, AVIF, HEIC from other makers, Windows.
- The temporary files are plaintext. For an encrypted data directory they are in a folder in memory on Linux, and on the disk on macOS; an original of its external libraries is read where it lies instead of copied ([the encrypted mode](encrypted-mode.md)).

### 17.7 The shipped decoder

`scripts/build-heif-bundle.sh <output folder>` builds from source and produces `fotela-heif/`:

```
fotela-heif/
  heif-dec               libheif's command-line decoder (MIT)
  lib/libheif.so.1       LGPL-3.0, a separate dynamic library
  lib/libde265.so.0      LGPL-3.0, a separate dynamic library
  licenses/              the full licence text of everything in it
  MANIFEST.txt           versions, download addresses, checksums
```

- **Versions**: libheif 1.23.6 (the same version tested in 17.1), libde265 1.1.3, libjpeg-turbo 3.2.1. The script checks the SHA-256 of each source package; these checksums were computed at download on 2026-11-25, so they only guarantee that later builds use the same thing, not that anyone has reviewed it.
- **HEVC decoding only.** All encoders and other codecs are turned off by name, x265 and x264 (GPL) included; plugin loading is turned off too. A library that happens to be installed on the build machine does not become a dependency.
- **Licences**: the two LGPL libraries stay ordinary dynamic libraries, which the user can replace with another build of the same version; the full licence text and the source address are included. libjpeg-turbo (a BSD-style licence) is linked statically into `heif-dec`, to hand the decoded picture back. fotela itself links none of them. The patent risk of HEVC is written in `MANIFEST.txt`, for the user to judge (plan §3.12).
- **Movable**: the library search path is relative (`$ORIGIN/lib`), so the whole folder works wherever it is put.
- **Size**: 3.8 MB on Linux arm64, 2.9 MB on macOS arm64.
- **No foreign dependencies**: at the end the script checks the libraries that each file in the bundle depends on, and fails if anything shows up other than the bundle's two libraries and the system runtime libraries. This was added after a mistake: the first build on macOS quietly linked `heif-dec` to libwebp from the local Homebrew, and it would not run on another machine.
- The output is not put into the repository; during development it is in `target/heif-bundle/`.

**Verified on macOS** (this machine, macOS 27, arm64; the build used `brew install cmake`, installed with the user's agreement): after the bundle was moved to another folder it decoded the known picture; placed in `target/release/fotela-heif/`, `serve` reported "heif-dec (included)" at start.

**Verified on a clean Linux machine** (`debian:trixie-slim`, with no decoder, libjpeg or libheif installed): fotela and `fotela-heif/` were put in the same folder, a HEIC was imported, `serve` reported "heif-dec (included)" at start, and the thumbnail route returned a JPEG; after `fotela-heif/` was moved away, it reported no decoder and showed the placeholder cell. `ldd` showed that `heif-dec` depends only on the bundle's two libraries and the system's C/C++ runtime libraries.

---

### 17.8 The colour profile goes with the thumbnail

OpenSpec change `embed-heic-colour-profile`. A thumbnail embeds the original's RGB ICC profile byte for byte in the JPEG, and the pixel values are not converted; the browser displays by it.

- **Attach, do not convert.** Converting to sRGB would lose the wide gamut, and it would also make a colour-management library a direct dependency (`moxcms` is already in the dependency tree through `image`, so "a new dependency" is not the issue; the user knew this and still chose to attach). The cost of attaching is 548 more bytes per Display P3 thumbnail. That the pixels do not change also makes it possible to compare the pixels of every picture before and after the change.
- **One path.** Decoding gives "pixels + an optional profile" (`Picture` in `thumb.rs`), scaling and rotating upright touch only the pixels, and the profile is attached when encoding. The built-in JPEG, PNG and WebP take it from their own decoders; for HEIC it is taken from the JPEG that `heif-dec` writes, and fotela does not read the `colr` box in the HEIC container itself.
- **Only an RGB profile is attached** (`icc.rs`): at least 128 bytes, `acsp` at offset 36, and the colour space at offset 16 is `RGB `. A grey or CMYK picture is decoded to RGB pixels, and the original profile does not describe those pixels, so it is not attached; one that cannot be read is not attached either, and the thumbnail is made as usual.
- **The memory limit is unchanged.** To get the profile before reading the pixels, decoding now goes through `into_decoder()`; unlike `ImageReader::decode()` it does not first check the limit against the total bytes, so the code adds that step itself, and a test guards it. Reading a JPEG's profile is inside the crash guard, and a read error is treated as "no profile".
- **A decoder that cannot carry a profile makes a thumbnail that is not kept** (decided by the user). The fallback ffmpeg hands over a PPM, which has no place for a profile. Such a thumbnail is shown all the same, but it is marked provisional (`provisional`): it is not written to `derived/`, the response is `no-store`, with no `ETag` and no 304. The decision is by the kind of decoder, not by "does this picture have a profile": a HEIC without ICC decoded through `heif-dec` is cached as usual. The cost is that on the fallback every view decodes again.
- **The self-check does not look at profiles.** The picture with the known answer has no ICC itself; the one with a profile is another synthetic picture, `assets/display-p3.heic`.
- **`THUMB_VERSION` went from 1 to 2** with this change (it is 3 now, see §18.5). The folders marked `-v1-` in `derived/` are no longer read and can be deleted.

Verification (this machine, the shipped decoder): both thumbnail sizes of the 40 HEIC files of the acceptance library, 80 thumbnails in all, all embed a profile named Display P3 of 548 bytes; the decoded pixels are the same as before the change, picture by picture (80/80). Of the 608 JPEGs, 8 carry a profile of their own (3 Display P3, 5 sRGB), and their two thumbnail sizes embed the same bytes; the other 600 have none, and their thumbnails have none. The PNG and WebP profiles can be read in `image` 0.25.10, with tests.

Linux (arm64 Debian 13 container, `FOTELA_TEST_HEIF="heif-dec=works,ffmpeg=refused"`): Debian's own `heif-dec` also writes the profile into the JPEG (536 bytes on the synthetic picture), and the thumbnail is cached normally; the ffmpeg 7.1 there fails the self-check, so the provisional-thumbnail path was not tested in the container, and was tested on this machine with ffmpeg 9.1.

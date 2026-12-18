---
title: DNG thumbnails
status: current
last_reviewed: 2026-12-17
applies_to: [crates/fotela-raw/, crates/fotela-media/src/raw.rs]
---

# DNG thumbnails

DNG thumbnails are made by a separate program, `fotela-raw` (`crates/fotela-raw`, built by `cargo build` next to `fotela`; it is the only crate allowed to depend on `rawler`, which is LGPL). `fotela-media/src/raw.rs` looks for it only in `FOTELA_RAW_DIR` when that is set, otherwise next to the executable (after symbolic links), never on `PATH`, and uses it only after it develops the embedded `assets/quarters.dng` to the right size and colours. The original goes to the helper's stdin and a binary PPM comes back on stdout, so no plaintext copy touches the disk (unlike HEIC). The sidecar's EXIF orientation is applied exactly once, as for JPEG; there is no "decoded size equals stored size" check, because the index records the full sensor and the developed picture is the default crop. The helper develops to linear sRGB and applies fotela's own tone (the file's `BaselineExposure`, a black point, the sRGB transfer function, a logistic S-curve; constants tuned against Quick Look, design §18.5), since `rawler`'s default development has no tone curve and looks washed out. The thumbnail carries no colour profile (the output is sRGB) and is never provisional. `FOTELA_TEST_RAW=works` makes the DNG tests fail when the helper is missing; CI sets it on all three platforms.

## 18. DNG thumbnails

OpenSpec change `add-dng-thumbnails` (built 2026-11-25). DNG
thumbnails are made by the helper `fotela-raw`, which ships with `fotela`.

### 18.1 What was tested

The acceptance library has 206 DNGs, all from a OnePlus 5T (model A5010), uncompressed, with no embedded
preview; 22 have orientation 1, 105 have 3, and 79 have 6.

- The size the index records is the whole sensor (4656 × 3496); the developed picture is the
  default crop (4640 × 3480).
- One development takes about 0.2 seconds; **peak memory is about 750 MB** (`rawler` uses 32-bit
  floats). `serve` decodes at most as many pictures at once as it has cores, up to 8, so one screen of DNGs could
  briefly take about 6 GB. So **at most 2 `fotela-raw` run at once in one process**
  (`MAX_DEVELOPING` in `raw.rs`), about 1.5 GB; further calls queue and wait. A queued
  DNG request still holds one of `serve`'s decoding permits, so JPEGs on the same screen are a
  little slower because of it; a browser opens only 6 connections to one host anyway. The permit is
  taken before the original is read and given back after the output is decoded, so the original
  read into memory counts as well. A test guards this
  (`no_more_than_max_developing_helpers_run_at_once`, which fails when the limit is removed).
- `rawler` does no noise reduction, and its default development has no tone curve (see 18.5).

### 18.2 What was decided

- **The helper is a workspace member**: `crates/fotela-raw`, a program with no library.
  `fotela-raw develop` reads a whole RAW file from standard input and writes a binary PPM to
  standard output (P6, 8-bit sRGB, with the default crop applied, **not turned upright**). Exit
  code 0 is success, 1 is failure (one line on stderr, stdout empty), 2 is a usage error.
  `fotela-raw --version` prints the version. It uses `rawler` 0.8.0 (LGPL-2.1). `cargo build`
  puts it next to `fotela` (`target/<profile>/`); there is no separate build step.
- **Through a pipe, not through the disk**: the original is written from memory into the
  helper's standard input, and **there is no plaintext copy on disk** (HEIC uses a temporary
  file; this is different).
- **The output is at the size asked for** (OpenSpec `dng-develop-smaller`, the user's decision of
  2026-12-17): `fotela-raw develop --max-edge <N>` scales the toned picture so that its longer side
  is at most N with `DynamicImage::thumbnail`, the very call `thumb::shown` makes, so a thumbnail
  (256, 1440) or a search picture (1440) is the same bytes as when fotela scaled the full picture
  (a test compares them; all 206 acceptance DNGs at both sizes were the same, 2026-12-17), and
  `THUMB_VERSION` did not change. The full-size JPEG copy asks for full size. The helper's check
  also compares a scaled development of the test picture with fotela's own scaling. The output is
  decoded under the same limits as other formats: at most 1 GiB of memory (`MAX_DECODE_BYTES`) and
  40,000 pixels per side (`MAX_DIMENSION`), both in `thumb.rs`.
- **Why**: on macOS fotela's own memory grew with each DNG developed one after another, about
  46 MB each, to 3.1 GB on the acceptance library's 206 (16 megapixels, 48 MB pictures), though
  nothing leaks: macOS's malloc keeps the large freed buffers in its cache (`MallocLargeCache=0`:
  94 MB for 20 DNGs). At 1440 the same 206 peak at 325 MB (44 MB for one, 128 MB for 20, level
  from 100 on): the same caching of the smaller pictures. On Linux the full-size path stayed at
  562 MB; the new one was not measured there.
- **Orientation is applied exactly once, from the sidecar**: as for JPEG, unlike HEIC.
- **No check that "the decoded size equals the recorded size"**: the index has the whole sensor
  and the developed picture is the default crop, so the two differ by nature.
- **No colour profile is embedded, and the thumbnail is never provisional**: the output is sRGB.
- **`THUMB_VERSION` was not bumped for DNG itself**: before this every DNG answered 404, and a 404 is not cached
  (checked: before the change `derived/` held no DNG thumbnail). The tone change in 18.5 did bump it, to 3, which is its current value.
- **There is only one candidate** (`crates/fotela-media/src/raw.rs`): when `FOTELA_RAW_DIR` is
  set, only that folder is looked at, with no fallback elsewhere; when it is not set, the folder
  next to the executable; **`PATH` is never searched**. (cargo's own test programs are under
  `target/<profile>/deps/` or `target/<profile>/build/<package>/<hash>/out/`; "next to" means
  `target/<profile>/`.)
- **It checks itself before use**: the first time the process needs it, the helper must develop
  `assets/quarters.dng` to exactly 120 × 80, with four quarters, blue, red, yellow and green
  (a tolerance of 48 per channel); if it fails, DNGs show a placeholder.
- **Limits**: a file over 512 MiB is refused without starting the helper; the helper is killed
  after 60 seconds.
- **Licences** (the user agreed on 2026-11-25): `deny.toml` has per-crate exceptions for
  `rawler` (LGPL-2.1) and for `alloc-no-stdlib` and `alloc-stdlib` (BSD-3-Clause, brought in by
  `jxl-oxide`), and a ban rule under which only `fotela-raw` may depend on `rawler`. This was
  checked: when `rawler` is added to `fotela-media`, `cargo deny check` fails. `ureq`, which
  `rawler`'s optional network feature brings, is not in `Cargo.lock`. `fotela-raw`'s own source
  is AGPL-3.0-only, like the rest of fotela (D24); the built executable ships together with
  `crates/fotela-raw/LICENSE-LGPL-2.1` and `crates/fotela-raw/NOTICE`.
- **`serve` prints at start** `DNG photos are developed by fotela-raw (included)`, or one line
  saying it was not found and placeholders are shown.
- **The synthetic sample** `crates/fotela-media/assets/quarters.dng` (26 KB): made by
  `testkit::raw_dng`, uncompressed 16-bit RGGB, a 136 × 96 sensor, a 120 × 80 default crop, with a
  colour matrix that makes camera space linear sRGB. A test makes sure the file in the repository
  equals the generator's output.
- **The cost**: `Cargo.lock` grew from 164 packages to 239 (75 more). On this machine (M series,
  macOS) a clean release build took 29 seconds before and 41 seconds now (CPU time 173 seconds to
  291 seconds). `fotela-raw`'s release executable is 9.3 MB.

### 18.3 Verification

- Automatic tests: `FOTELA_TEST_RAW=works` turns "no helper" into a failure. CI sets it on all
  three platforms, so RAW is the first external decoder path that CI really runs (it first ran and passed on all three platforms on 2026-11-25, Windows for the first time). Without
  that variable and without the helper, the tests print `NOT TESTED` (checked on a clean target
  folder: `cargo test -p fotela-media` on its own does not build the helper).
- Linux (arm64, in a container), `FOTELA_TEST_RAW=works`: fmt, clippy and
  all tests pass, and the DNG tests report `fotela-raw (included)`.
- The acceptance library (on this machine): both thumbnail sizes of all 206 DNGs answered 200.
  None of the 412 JPEGs has an ICC profile, the long edges are 256 and 1440, and the ones taller
  than wide are exactly the 79 with orientation 6. Filling the 256 size one request at a time:
  206 pictures in 45 seconds in all (about 0.22 seconds each); the second pass came from the cache,
  412 pictures in 0.27 seconds in all. `originals/` and `meta/` did not change (names, sizes,
  modification times), `index.db` (with -wal/-shm) was identical byte for byte, and
  `verify --full` gave 918 sidecars, 0 errors, 0 warnings.
- Compared with Quick Look's thumbnails (`qlmanage -t -s 1440`) under four rotations: **the
  rotation the file asks for scored highest on all 206**; the best wrong rotation scored at most
  0.445.
- **SSIM did not reach the 0.9 the task set.** The absolute values are lower than the prototype
  reported: with both sides scaled to 512 × 512, RGB, the lowest is 0.855 and the median 0.894
  (138 of the 206 below 0.9); at the thumbnail's own size of 1440, in grey, the lowest is 0.829,
  the median 0.875 and the highest 0.934. The orientation is clear; how close the colour and tone
  are to Apple's rendering was for the user to look at; the user looked, and 18.5 follows from it.
- Was the prototype's 0.93–0.96 due to a smaller comparison size? This was tried, and it was not.
  Both sides squashed to the same square, RGB:

  | Comparison size | Right rotation: lowest / median / highest | Below 0.9 | Wrong rotations: lowest / median / highest |
  |---|---|---|---|
  | 512 × 512 | 0.855 / 0.894 / — | 138 | — / — / 0.445 |
  | 128 × 128 | 0.864 / 0.900 / 0.934 | 102 | 0.003 / 0.138 / 0.310 |
  | 64 × 64 | 0.853 / 0.901 / 0.935 | 99 | 0.000 / 0.097 / 0.253 |
  | Prototype (6 files) | 0.93–0.96 | — | 0.67–0.81 |

  At smaller sizes the right rotation rises only to about 0.90, and the wrong rotations fall even
  lower. In the prototype the wrong rotations scored 0.67–0.81, which says its comparison could
  hardly tell whether a picture was turned; it is not the same thing as this one, and the method
  can no longer be reconstructed. At 64 × 64 ffmpeg gave no score for 22 comparisons, all of them
  wrong rotations; this does not affect the table above. Even at 64 × 64 about half are below 0.9,
  so the difference looks more like a different rendering of tone and colour than noise or
  detail. The 0.9 line comes from a method that cannot be reconstructed, and should not be used
  as a pass mark; the user has to look.

### 18.4 What was not done, and what is open

- Only one phone's DNGs were tested; DNGs from other cameras were not.
- Importing CR2 and ARW was not done (the user decided on 2026-11-25: there is only one real CR2,
  which is not enough to check permanent paths and dates). What the `.CR2`/`.ARW` files in Takeout
  really are is in item 5 of §15.
- There is no option such as `--max-edge` to have the helper output a smaller picture directly.
- **Peak memory times concurrency** is bounded by `MAX_DEVELOPING` (2 at once, about 1.5 GB; see 18.1).
- **On macOS, fotela's own memory grows with each DNG developed one after another**, though nothing
  leaks: about 46 MB more for each, 2.4 GB of footprint after 50 and 3.1 GB after the acceptance
  library's 206 (2026-12-17, M5 with 32 GB, search indexing them). macOS's malloc keeps the large
  buffers freed after each development in its cache: with `MallocLargeCache=0` the same 20 DNGs
  peaked at 94 MB, not 1,011 MB, and the memory was given back once the DNGs were done. On Linux
  (arm64 container, glibc) the peak stays at 562 MB from 1 to 206. Not changed: the user's decision.
- The user looked at the developed pictures on 2026-11-25: the colours were greyish, see 18.5. Nobody has used it on a real Windows machine.
- Release packaging must ship `fotela-raw` together with `LICENSE-LGPL-2.1` and `NOTICE` (the release workflow builds it with the rest; see [CI and releases](../guides/ci-and-releases.md)).

### 18.5 Tone (OpenSpec change `dng-tone-curve`, 2026-11-25)

The user looked at the DNG thumbnails on the web page: they were greyish. The reason:
`rawler`'s `RawDevelop::default()` does only scaling, demosaicing, white balance, the camera
matrix to sRGB and the sRGB gamma. It has **no tone curve** and does not read `BaselineExposure`.
The result is "right" colourimetrically, but looks grey in the shadows, low in contrast and pale
in colour. The 206 OnePlus 5T DNGs were written by Android: they have no embedded preview, tone
curve, `BaselineExposure` or camera profile, and they do have `OpcodeList2` (on Android usually a
GainMap for lens shading, which `rawler` does not apply).

**What it does now** (`crates/fotela-raw/src/main.rs`): it develops with the default steps but
leaves out the final `SRgb`, which gives linear sRGB. Then, for each channel separately:

1. Multiply by `2^(EXPOSURE_EV + BaselineExposure)` (a `BaselineExposure` in the file outside
   −4..4 counts as 0);
2. Subtract the black point `BLACK_POINT` and stretch back to 0..1: `(v − b) / (1 − b)`, clamped
   to 0..1;
3. The standard sRGB transfer function;
4. A normalised logistic S-curve `s(x) = (σ(k(x−p)) − σ(−kp)) / (σ(k(1−p)) − σ(−kp))`, so that 0
   stays 0 and 1 stays 1;
5. Round to 8 bits.

The constants are our own (decided by the user: do not copy the default curve of Adobe's DNG SDK,
to avoid licence questions). First they were tuned towards "close to Apple's rendering" (decided
by the user) to `EXPOSURE_EV` 0.4, `BLACK_POINT` 0.01, `CONTRAST` 4, `PIVOT` 0.35. The user looked
on the web page and **found it overexposed**, so `EXPOSURE_EV` was changed to 0 and the rest left
as it was (decided by the user on 2026-11-25). Measured, Quick Look is itself very bright: on 40
samples 15.5% of its pixels are at the top, ours 17.8% at +0.4 EV and 13.8% at 0 EV. Before the
change `rawler`'s default rendering already had 12.8%: that is the part the sensor itself
overexposed, which no curve can save, and going darker only turns an overexposed sky grey. The
black point was added during tuning: with only three constants, the darkest parts were always 5–13
levels above Quick Look, and every combination that pressed them down had a saturation above
120%.

**How it was tuned**: the 206 were sorted by path; the 103 odd ones were used for tuning and the
103 even ones only for checking. The reference was Quick Look (`qlmanage -t -s 1440`). Both were
scaled to 512 wide, and ffmpeg `signalstats` compared the brightness (YAVG), the 10% percentile
(YLOW), the darkest (YMIN) and the saturation (SATAVG); SSIM was compared in grey at 512 × 512;
the orientation was the one recorded at import (the best orientation found matched the 105 / 79 /
22 in the sidecars exactly). Two rounds of grid search, 129 combinations in all. Only numbers were
looked at; no picture entered the session.

| Compared with Quick Look | Before the change (the 103 for checking) | +0.4 EV (the 103 for checking) | **0 EV, final** (40 samples) |
|---|---|---|---|
| Median grey SSIM (lowest) | 0.904 (0.858) | 0.991 (0.964) | 0.974 (0.934) |
| Difference in average brightness | −24.5 | −1.0 | −14.4 |
| Difference at the 10% percentile | −9.7 | +0.9 | −12.0 |
| Difference at the darkest | +9.1 | −1.5 | −4.4 |
| Saturation (Quick Look = 100%) | 88% | 111% | 110% |

The last two columns are real 1440 thumbnails served by `serve`. The final version is about 0.4
stops darker than Quick Look, on purpose.

The setup used for tuning (scale the linear data down first, then apply the tone) was checked on
single pictures against the real pipeline (apply the tone at full size, then scale down, then
encode the JPEG); they differ by less than 1.5 levels. Two traps in the measuring: ffmpeg's
`lutrgb` by default turns 16-bit input into 8-bit first; and `signalstats` uses different scales
for full-range JPEG and for PNG (0–255 against 16–235), so convert both to the same format before
comparing.

- The colours of the four quarters of `assets/quarters.dng` for the self-check were measured
  again: blue [62, 62, 242], red [242, 62, 62], yellow [238, 238, 62], green [62, 229, 62] (the
  tolerance is still 48).
- `THUMB_VERSION` changed from 2 to 3 (decided by the user; it is still 3): every cached thumbnail is made again
  the first time it is viewed; the bytes of non-DNG thumbnails do not change.
- The acceptance library (the +0.4 EV version; at 0 EV it was done again, and the user looked):
  all 412 thumbnails of the 206 DNGs in both sizes are JPEG, can be cached for a long time, carry
  no ICC, and took a median of 0.4 seconds each; afterwards the file lists, sizes and modification
  times of `originals/` and `meta/` had not changed.
- Not done: lens shading (the GainMap; it must be measured on its own first), the file's own
  `ProfileToneCurve` and lookup tables, noise reduction.


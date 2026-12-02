# Design

## Context

See proposal.md for why. What is there today:

- `fotela-media/src/thumb.rs`: `thumbnail()` has two decode paths, the built-in decoders and `heif::decode`. Both return a `Picture` (pixels plus optional profile); `finish()` scales, turns by an optional orientation, flattens and encodes. `can_thumbnail("image/x-adobe-dng")` is false and a test asserts it.
- `fotela-media/src/heif.rs` is the model for an external decoder: candidates, a self-check on an embedded known picture run once per process (`OnceLock`), a timeout, stderr captured, a temp directory because the store hands out no paths.
- `Viewer::thumbnail` passes `Stored { orientation, size }` from the index. For the acceptance DNGs the index holds orientation 1 (22 files), 3 (105) and 6 (79), and size 4656 x 3496 for all.

Measured in the spike (see proposal.md): `rawler::decode_file` plus `RawDevelop::default().develop_intermediate()` gives a 4640 x 3480 picture, not turned, in sRGB, and reports the orientation separately. `rawler` can also read from memory (`RawSource::new_from_slice`).

## Goals / Non-Goals

**Goals:**

- No LGPL code in the `fotela` executable, checked by a machine and not by care.
- The helper is built, found and tested with no step beyond `cargo build` and `cargo test`.
- No plaintext copy of the original on disk on the way to the helper.

**Non-Goals:**

- A general "external decoder" abstraction shared with `heif.rs`. Two callers with different needs (one takes files, one takes a pipe); the shared part is small.
- Speed beyond "a grid fills in". Each DNG is developed once per size and then cached.

## Decisions

**1. `fotela-raw` is a member of the workspace, at `crates/fotela-raw`.**
Then `cargo build` puts it next to `fotela` in `target/<profile>/`, CI builds it on every platform, and `cargo deny` sees its dependencies. Rejected: a separate workspace built by a script like the HEIC bundle (that script exists because libheif is C++ and needs cmake; here cargo already does the whole job, and a second lock file would be checked by nothing).

**2. The main binary is kept free of `rawler` by a ban in `deny.toml`.**
`[bans] deny = [{ crate = "rawler", wrappers = ["fotela-raw"] }]`: `rawler` may appear only as a direct dependency of `fotela-raw`. No crate depends on `fotela-raw` (it has no library target), so nothing of it can be linked elsewhere. `cargo deny check` already runs in CI. The exact syntax is to be confirmed against the cargo-deny version in use when the task is done.

**3. The original goes in on stdin and the picture comes out on stdout.**
`fotela-raw develop` reads the whole RAW file from stdin, writes a binary PPM (`P6`, 8 bits per channel, sRGB, cropped as the file's default crop says, not turned) to stdout, diagnostics to stderr, and exits 0 only if it wrote a complete picture. fotela reads the original from the store and copies it to the child's stdin on a thread, reads stdout to the end, and decodes the PPM with the `pnm` decoder `image` already has enabled, under the same limits as other formats. Rejected: a temp file as in `heif.rs` (a plaintext copy on disk that P5 would have to account for, and `rawler` does not need a path).
Nothing else is on the command line, so there is no flag to get wrong. `fotela-raw --version` prints the version, for the start-up line.

**4. Full size out, scaled by the existing code.**
The helper does not scale. 16 megapixels of PPM is 48 MB through a pipe, small beside the developing. Scaling stays in `finish()`, one place for every format. If this is ever too slow, a `--max-edge` hint that reduces by whole factors is the obvious next step; not built now.

**5. Orientation: the sidecar's, applied once by `finish()`.**
As for JPEG and unlike HEIC. `rawler` does not turn the picture, and its reported orientation agreed with Quick Look on all six spike files. The cache key already carries the index's orientation. Task 5.2 checks agreement on all 206.

**6. The size check of the HEIC path is not carried over.**
The index says 4656 x 3496 (the full sensor) and the developed picture is 4640 x 3480 (the default crop). A "decoded size must equal stored size" rule would refuse every file. The helper's output is trusted for size once it has passed the known-picture check; the dimension and memory limits of the PPM decode still apply.

**7. One candidate, checked once per process.**
Looked for in the folder named by `FOTELA_RAW_DIR` when that variable is set, and only there; otherwise next to the current executable. A set variable is not a first choice with a fallback: `cargo build` always leaves the helper beside `fotela`, so a fallback would make "no helper" impossible to arrange in a test of the real binary, and pointing the variable at an empty folder is how that state is produced. Never on `PATH`: it is our own program, and a same-named stranger on `PATH` is not something to run. The check develops an embedded synthetic DNG and compares size and the dominant colour of each quarter, with loose tolerances since developing is not exact. It catches a helper that is stale, built wrongly, or not ours. The check is a method on a candidate, and the choice for the process is that method's result remembered; tests that need a working and a failing candidate in one test binary call the method on candidates they build themselves and never touch the remembered choice.

**8. The fixture is a synthetic DNG shaped like the real ones.**
Uncompressed Bayer data, one directory, no preview, with the tags `rawler` needs (colour matrix, white level, CFA pattern, as-shot neutral, default crop). Four quarters in four colours, a default crop smaller than the full area so decision 6 is exercised, a few KB to tens of KB. Built by a function in `testkit` so that variants (orientation 1, 3, 6, 8; truncated) come from one place; the embedded copy for the self-check is that function's output checked in under `assets/`, with a test that the two are equal. Never made from a real photo.

**9. Limits.**
Time: 60 s, then the child is killed, as for HEIC. Input: a file larger than 512 MiB is refused before the helper is started (every acceptance DNG is 32.6 MB; a 100-megapixel uncompressed file is about 200 MB). The helper is single-purpose and short-lived; a crash or an out-of-memory kill ends that one request with a 404.
`rawler` uses `rayon`; with `serve`'s limit of at most 8 concurrent decodes this oversubscribes cores briefly. Accepted; set `RAYON_NUM_THREADS` for the child only if measurements on the full library call for it.

**10. Tests find the helper without a new build step.**
Tests in `fotela-raw` itself use `CARGO_BIN_EXE_fotela-raw`. Those live under `crates/fotela-raw/tests/`: cargo builds a package's binary for `cargo test` only when the package has an integration test, and that is also what puts `fotela-raw` into `target/<profile>/` during `cargo test --workspace`. Tests in other crates look there (the directory above the test executable's `deps/`). All building is finished before any test runs, so it is there; `cargo test -p fotela-media` alone may not have built it. The "helper absent" state is tested in two places only: at the candidate level in `fotela-media`, and against the real binary started with `FOTELA_RAW_DIR` naming an empty folder. `fotela-core/tests/view.rs` is one process with one remembered choice and tests the working state only. So, as with HEIC: each such test prints what it exercised, prints `NOT TESTED` when the helper is absent, and fails when `FOTELA_TEST_RAW=works` is set and it is absent. CI sets `FOTELA_TEST_RAW=works` on all three platforms, which makes this the first external-decoder path CI really runs.

**11. Licences.** (User, 2026-11-25: the three exceptions are accepted.)
The source of `fotela-raw` keeps the workspace's "MIT OR Apache-2.0". What the LGPL governs is the compiled executable, because `rawler` is linked into it statically: plan 3.12's "that file is published under the LGPL" is about that file, not about our source. So the executable is distributed with the LGPL-2.1 text, a notice that it contains `rawler` and where its source is, and the means to rebuild it against a changed `rawler`, which is the published source and `cargo build`. (An earlier draft of this decision set the crate's `license` to `LGPL-2.1-only`; that confused the two and is withdrawn.) `deny.toml` gets per-crate exceptions for `rawler` (LGPL-2.1), `alloc-no-stdlib` and `alloc-stdlib` (BSD-3-Clause), each with a comment saying why, in the style of the `matchit` entry. This is a reading of the licence, not legal advice. Nothing is added to the general allow-list. The two BSD-3-Clause crates reach us through `jxl-oxide` (JPEG XL inside DNG), which `rawler` does not make optional.

## Risks / Trade-offs

- [The synthetic DNG is unproven: it is a TIFF written by hand in `testkit` (which may not use `rawler`), and `rawler` must accept it. The self-check and most tests hang on it] → Task 1.3 is done first and is verified by `rawler` developing the file. Fallback if a hand-written builder will not go through after a bounded effort: write the file once with a scratch program that uses `rawler`'s own DNG writer, check the bytes in, and make the variants by patching the orientation tag and by truncating; the builder function is then dropped.
- [Only one camera's DNG has been measured] → Other DNGs either develop or show a placeholder; neither is wrong. The spec promises no more. Colour accuracy on other cameras is unverified and said so in the docs.
- [`rawler` panics or loops on a hostile file] → It is in another process with a time limit; the server is untouched.
- [A wrong rotation scores up to 0.81 SSIM on these files, far above the "below 0.35" that HANDOFF.md gives for HEIC] → The acceptance check passes a file only when the expected rotation scores highest of the four and at least 0.9; HANDOFF.md gets the correction.
- [Clean build time and `Cargo.lock` grow] → Accepted; measured and recorded in task 1.1.
- [Developing differs from the phone's own JPEG rendering (tone curve, noise reduction)] → Expected of any RAW developer; SSIM against Quick Look is the measure, and the user looks at a few (workflow follow-up).

## Measured while building (2026-11-25)

- `Cargo.lock`: 164 → 239 packages. Clean release build on this Mac: 29 s → 41 s (CPU 173 s → 291 s). `fotela-raw` release binary 9.3 MB.
- Test programs: cargo 1.100 puts them in `target/<profile>/build/<pkg>/<hash>/out/`, older cargo in `target/<profile>/deps/`; `helper_folder` maps both to the profile folder, where `fotela-raw` is built (decision 10's "the directory above `deps/`" was incomplete).
- Acceptance library, 206 DNG: filling the 256 cache one request at a time took 45 s (≈0.22 s each). One helper run: 0.2 s, peak memory ≈750 MB; with `serve`'s up to 8 concurrent decodes that is up to ≈6 GB. Not changed; left to the user.
- Task 4.2: the expected rotation wins on all 206 (best wrong rotation ≤ 0.445), but SSIM against Quick Look is below the 0.9 bar: median 0.894 (both scaled to 512², RGB), 0.875 (own 1440 size, grey). The spike's 0.93–0.96 was not reproduced.
- Is a small comparison size the explanation? No. Both squashed to the same square, RGB:

  | Size | Right rotation min / median / max | Below 0.9 | Wrong rotations min / median / max |
  |---|---|---|---|
  | 512 | 0.855 / 0.894 / — | 138 | — / — / 0.445 |
  | 128 | 0.864 / 0.900 / 0.934 | 102 | 0.003 / 0.138 / 0.310 |
  | 64 | 0.853 / 0.901 / 0.935 | 99 | 0.000 / 0.097 / 0.253 |
  | Spike (6 files) | 0.93–0.96 | — | 0.67–0.81 |

  Shrinking lifts the right rotation only to about 0.90 while the wrong ones fall; the spike's wrong rotations at 0.67–0.81 mean its method barely told them apart, so it measured something else and cannot be reconstructed. At 64, ffmpeg gave no score for 22 comparisons, all wrong rotations. About half still sit below 0.9 at 64 × 64, which points at tone and colour rendering rather than noise or detail. The 0.9 bar is not a usable pass line; 4.2 is for the user to judge by eye.

## Open Questions

None. The licence question in decision 11 was answered on 2026-11-25.

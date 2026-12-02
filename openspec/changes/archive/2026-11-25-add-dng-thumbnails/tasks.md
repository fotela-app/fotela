# Tasks

## 0. Before anything changes

- [x] 0.1 Get the user's decision on the licences in design decision 11: accepted on 2026-11-25, the per-crate exceptions for `rawler` (LGPL-2.1, under `fotela-raw` only), `alloc-no-stdlib` and `alloc-stdlib` (BSD-3-Clause); recorded in design.md
- [x] 0.2 With the current binary, record that every acceptance DNG answers 404 at both sizes and that `derived/` holds no DNG thumbnail (count the DNG content hashes found under the `thumb*-v2-*` kinds: expected 0), so the "no `THUMB_VERSION` bump" claim is checked and not assumed

## 1. The helper program

- [x] 1.1 Add `crates/fotela-raw` (binary only, the workspace's licence, depends on `rawler` and `image`); verify `cargo build --release` leaves `fotela-raw` next to `fotela`, and note in design.md how many crates `Cargo.lock` gained and what a clean release build now takes
- [x] 1.2 Add the licence exceptions agreed in 0.1 and the `rawler`-only-under-`fotela-raw` ban to `deny.toml`; verify `cargo deny check` passes, that it fails when `rawler` is temporarily added as a dependency of `fotela-media` (then remove it again), and that `ureq` (behind `rawler`'s optional network feature) is not in `Cargo.lock`
- [x] 1.3 Add the synthetic DNG builder to `testkit` (design decision 8) and check its default output in under `crates/fotela-media/assets/` with a line in `assets/README.md` saying how it is made; tests `the_checked_in_dng_is_what_the_test_kit_builds` in `fotela-media` and, under `crates/fotela-raw/tests/`, `the_test_kit_dng_is_accepted_by_the_developer` (calls `rawler` directly: right cropped size, right colour in each quarter). If the builder cannot be made to pass, take the fallback in design.md's risks and say so in the task's report
- [x] 1.4 Implement `fotela-raw develop` (stdin to stdout, design decision 3) and `--version`; tests under `crates/fotela-raw/tests/` (integration tests, so that cargo builds the binary during `cargo test`), run against `CARGO_BIN_EXE_fotela-raw`: `the_known_dng_develops_to_its_cropped_size_with_each_quarter_its_colour`, `the_picture_is_handed_back_as_stored_whatever_the_orientation_tag_says`, `a_truncated_dng_exits_with_an_error_and_writes_no_picture`, `input_that_is_not_raw_exits_with_an_error` (brief 01)
- [x] 1.5 Document the helper's interface in a `README.md` in the crate (English, short), and add the LGPL-2.1 text and a notice file saying the built helper contains `rawler`, at which version, where its source is, and how to rebuild the helper against another `rawler`; verify the commands in both run as written (brief 01)

## 2. Running the helper from fotela-media

- [x] 2.1 Add the module that finds the helper (only in `FOTELA_RAW_DIR` when set, otherwise next to the executable; never `PATH`), checks it once per process against the known DNG, and runs it with the time and size limits of design decision 9; tests: `a_helper_that_returns_the_wrong_picture_is_not_used` (a stand-in program), `a_missing_helper_means_no_raw_support`, `a_set_folder_without_a_helper_is_not_rescued_by_the_one_beside_the_executable`, `a_helper_that_does_not_finish_is_killed`; these work on candidates they build and not on the process-wide choice. Each test prints what it exercised, prints NOT TESTED without a helper, and fails under `FOTELA_TEST_RAW=works` when there is none (brief 02)
- [x] 2.2 Give `thumbnail()` its third decode path and make `can_thumbnail` answer for DNG by whether the helper works; change `what_cannot_be_read_is_an_error_not_a_panic` to use a type that is still unsupported; tests: `a_dng_thumbnail_is_turned_once_by_the_recorded_orientation` (1, 3, 6, 8 at both sizes), `a_dng_thumbnail_has_no_profile_and_is_not_provisional`, `a_dng_larger_than_its_default_crop_is_not_refused_for_its_size`, `a_dng_that_does_not_develop_is_a_decode_error` (brief 02)
- [x] 2.3 Set `FOTELA_TEST_RAW=works` for the test step in `.github/workflows/ci.yml`; verify locally that `FOTELA_TEST_RAW=works cargo test --workspace` passes and that `cargo test -p fotela-media` on a clean target directory prints NOT TESTED and does not fail

## 3. Through the viewer and the server

- [x] 3.1 In `fotela-core/tests/view.rs`: `a_dng_thumbnail_is_made_once_and_then_read_from_the_cache`, `making_a_dng_thumbnail_leaves_the_truth_files_byte_for_byte_alone`; same reporting rule as 2.1. The state without a helper is not tested here (one process, one remembered choice) but in 2.1 and 3.2 (brief 03)
- [x] 3.2 `serve` prints the helper it found, or that DNG photos will show a placeholder, next to the HEIC line; in `crates/fotela/tests/serve.rs`: `a_dng_tile_is_served_as_a_cached_jpeg` and `without_the_helper_a_dng_tile_is_404_and_not_stored_and_the_timeline_says_so` (the binary started with `FOTELA_RAW_DIR` naming an empty folder), against the real binary and a real socket (brief 04)
- [x] 3.3 Update the docs the code now contradicts, in Chinese: `docs/design.md` (section 9's RAW row, section 15 item 5, section 16 "not done", a new section for RAW with the measurements and decisions), `HANDOFF.md` (next steps, the helper under "how to run", the `FOTELA_TEST_RAW` row, the SSIM note, and the correction that the Takeout's `.CR2` and `.ARW` files are JPEGs by content), `docs/plan.md` D16 and 3.12 if the wording differs from what was built, and the HEIC paragraph's neighbour in `CLAUDE.md`; verify no sentence still says DNG shows a placeholder or that 558 CR2 files are skipped (brief 05)

## 4. Check against real photos, numerically

- [x] 4.1 With `serve` on the acceptance library, fetch both sizes for all 206 DNG assets into a folder under `target/`; verify 412 JPEGs, none with an ICC profile, longer edge 256 or 1440, taller than wide exactly for the 79 with orientation 6
- [x] 4.2 For each of the 206, compare the 1440 thumbnail with Quick Look's (`qlmanage -t -s 1440`) in all four rotations; pass a file only when the unrotated comparison scores highest and at least 0.9 SSIM; report the minimum, the count below 0.9 and any file where another rotation wins. Do not open the pictures; delete the fetched and Quick Look files afterwards — Closed 2026-11-25: the user found the colours washed out, which change `dng-tone-curve` fixed; the user accepted the toned thumbnails
  - Result (2026-11-25): rotation right on all 206 (no other rotation wins; best wrong one ≤ 0.445); SSIM **below the bar**: min 0.855, median 0.894, 138 below 0.9 (512² RGB); at 1440 grey min 0.829, median 0.875; at 128² and 64² median 0.900/0.901 with 102/99 below 0.9, so a small size does not explain the spike's numbers (design.md, "Measured while building"). Left open for the user to judge by eye. Files deleted.
- [x] 4.3 Record the time to fill the cache for all 206 at 256, and peak memory of one helper run, in design.md; verify `originals/` and `meta/` are unchanged (file list, sizes, modification times), `index.db` is byte-identical, and `verify --full` reports no problem
- [x] 4.4 Run the Linux container from `HANDOFF.md` with `FOTELA_TEST_RAW=works` added; verify the DNG tests report that they exercised the helper
- [x] 4.5 `cargo fmt --all --check`, `cargo clippy --workspace --all-targets --all-features -- -D warnings`, `FOTELA_TEST_RAW=works cargo test --workspace`, `cargo deny check` all pass

## Workflow follow-up

- Ask the user to open the timeline and look at a few DNG photos: nobody has seen the developed pictures.
- After a push, check that the DNG tests ran (not NOT TESTED) on macOS, Linux and Windows in CI.
  - 2026-11-25: committed as `b96240f`, not pushed yet: the ssh-agent had no key, and the `gh` token lacks the `workflow` scope that a change to `ci.yml` needs. Deferred until the user runs `ssh-add` (or `gh auth refresh -s workflow`).
- Archive the change (`openspec archive add-dng-thumbnails`) once the user accepts it; do not commit or push unless asked.

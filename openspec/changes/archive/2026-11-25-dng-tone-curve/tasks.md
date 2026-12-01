# Tasks

## 1. The tone in fotela-raw

- [x] 1.1 Develop to linear sRGB, read `BaselineExposure`, apply exposure, sRGB transfer and S-curve with constants `EXPOSURE_EV`, `CONTRAST`, `PIVOT`; unit tests of the curve [brief 01]
- [x] 1.2 `testkit::raw_dng_with` for a `BaselineExposure` and for black and white areas; tests in `crates/fotela-raw/tests/develop.rs` for the scenarios of the spec delta; re-measure `KNOWN_DNG_QUARTERS` for the placeholder constants [brief 01]

## 2. Tuning and the version [leader]

- [x] 2.1 Tune the three constants on every other acceptance DNG against Quick Look; check the held-out half against the bar of design decision 4; record the numbers
- [x] 2.2 Re-measure `KNOWN_DNG_QUARTERS` for the tuned constants; `THUMB_VERSION` 2 → 3
- [x] 2.3 The 206 acceptance DNG thumbnails through `serve` on the acceptance library: all JPEG, none provisional, `originals/` and `meta/` unchanged; the user looks at some

## 3. Docs and checks [leader]

- [x] 3.1 design.md §18 (the tone and its numbers), HANDOFF.md, CLAUDE.md's DNG paragraph
- [x] 3.2 fmt, clippy, `cargo test --workspace` with `FOTELA_TEST_RAW=works`, `openspec validate dng-tone-curve --strict`

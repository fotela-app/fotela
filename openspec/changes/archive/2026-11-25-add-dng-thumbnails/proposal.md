# Proposal

## Why

206 of the 918 files in the acceptance library are DNG, and every one of them shows a placeholder in the timeline. They are real RAW: measured on 2026-11-25, all 206 come from one phone (OnePlus A5010), are uncompressed sensor data in a single TIFF directory, and carry no embedded preview, so there is nothing to show without developing the sensor data. HANDOFF.md ranks this third among the next steps and plan D16 already says how: `rawler` in a helper process, `fotela-raw`, that ships with fotela.

## What Changes

- A DNG asset gets a thumbnail at both sizes (256 and 1440), made by developing the RAW data.
- A new program, `fotela-raw`, ships next to the `fotela` executable and does the developing. `fotela` runs it as a separate process and links none of its code. It is built by the same `cargo build` as `fotela`, on all three platforms; users install nothing and nothing is downloaded.
- The helper is used only after it has developed a known synthetic DNG correctly, as with the HEIC decoder. When it is missing or fails that check, DNG keeps its placeholder, nothing is cached, and `serve` says at start-up which it is.
- A DNG thumbnail is turned exactly once, by the orientation recorded in the sidecar. The helper hands back pixels as stored.
- A DNG thumbnail carries no colour profile: the developing ends in sRGB, which is what an untagged JPEG means to a browser. It is cached like any other thumbnail.
- `THUMB_VERSION` stays at 2. DNG answered 404 until now and a 404 is never cached, so no stale thumbnail exists.

Measured with a throwaway spike on 2026-11-25 (six acceptance DNGs spread across the library, `rawler` 0.8.0, release build): all six developed; 0.19 to 0.32 s each; against Quick Look's thumbnail, SSIM 0.93 to 0.96 in the rotation the file asks for and 0.67 to 0.81 in the others. The helper binary was 8 MB.

Out of scope:

- Importing CR2, ARW or any other RAW. On the user's Takeout 557 of the 558 `.CR2` files and all 31 `.ARW` files are JPEGs under a RAW file name (first bytes `FF D8 FF E0`), which fotela already imports as JPEG because it goes by content. One true CR2 exists. With one sample there is nothing to check permanent paths and dates against (user, 2026-11-25).
- Thumbnails for TIFF, or for DNG produced by other cameras beyond "it works or shows a placeholder". Only the OnePlus files have been measured.
- Writing width and height back to sidecars (design.md section 15, item 6).
- Showing a RAW file at full size, or any developing controls.
- Release packaging (P7): the helper is found next to the executable, where `cargo build` puts it.

Nothing in design.md section 11 is touched: no sidecar, journal, naming or locator change, and no file is imported differently. `serve` still writes only under `derived/`.

This change does come near two standing rules, and the user accepted the licence exceptions on 2026-11-25 (design decision 11):

- **Licences.** `rawler` is LGPL-2.1. It is linked into `fotela-raw` only, never into `fotela`, as D16 decided. Its dependency tree also brings two crates that are BSD-3-Clause only (`alloc-no-stdlib`, `alloc-stdlib`), a licence `deny.toml` allows today for `matchit` alone. `deny.toml` needs an exception for each. The source of `fotela-raw` stays "MIT OR Apache-2.0"; the compiled helper contains `rawler` and is shipped with the LGPL text and a notice (design decision 11).
- **LGPL stays out of the main binary.** A check that fails the build if `fotela` ever comes to depend on `rawler` is part of this change.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `thumbnails`: adds what a thumbnail of a DNG is guaranteed to be (made by the helper that ships with fotela, upright, untagged, absent when the helper is not usable). No existing requirement changes.

## Impact

- New crate `crates/fotela-raw` (a binary; depends on `rawler` and `image`), with the licence text and notice that travel with the built helper.
- `crates/fotela-media`: a new module that finds, checks and runs the helper; `thumb.rs` gains a third decode path; a synthetic DNG fixture under `assets/`.
- `crates/fotela-core/src/view.rs`, `crates/fotela/src/main.rs`: `serve` reports the helper at start-up.
- `Cargo.lock` grows by `rawler` and its tree (among them `jxl-oxide` and `rayon`; the count is recorded in task 1.1); a clean build takes longer.
- `deny.toml`: licence exceptions (pending the user's decision) and a ban that keeps `rawler` under `fotela-raw` only.
- `.github/workflows/ci.yml`: the DNG tests state that the helper must work, so CI exercises it on macOS, Linux and Windows.
- `derived/`: two more thumbnails per DNG on first view.
- `docs/design.md` (sections 9, 15, 16, a new section for RAW), `HANDOFF.md` (next steps; the wrong "558 CR2 and 31 ARW are skipped"), `photo-library-plan.md` (D16 wording, if it differs from what is built), `CLAUDE.md` (architecture note on the helper).

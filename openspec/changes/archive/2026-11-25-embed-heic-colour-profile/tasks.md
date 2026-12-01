# Tasks

## 0. Before anything changes

- [x] 0.1 Get the user's answer to the open question in design.md (HEIC through the ffmpeg fallback): do not keep those thumbnails (design decision 7); specs and tasks adjusted
- [x] 0.2 (leader) With the current binary, record a hash of the decoded pixels of both version 1 thumbnails for all 40 acceptance HEIC assets into a file under `target/`; verify it has 80 lines

## 1. Carry the profile through the built-in formats

- [x] 1.1 (briefs 01, 02) Add the internal "pixels plus optional profile" type and the RGB-profile check in `thumb.rs`; unit test `a_profile_that_is_not_rgb_is_refused` covers short input, wrong signature, grey and CMYK headers
- [x] 1.2 (brief 02) Read the profile in `decode_built_in` (limits and panic guard unchanged) and attach it in the encoder; tests `a_jpeg_thumbnail_embeds_the_profile_of_its_picture`, `a_picture_without_a_profile_gets_none`, `a_grey_profile_is_not_attached_to_an_rgb_thumbnail` pass, at both 256 and 1440
- [x] 1.3 (brief 02) Find out what `image` reports for PNG and WebP profiles and add a test stating what was found; the test output says which formats were exercised

## 2. Carry the profile through HEIC

- [x] 2.1 (leader) Add a small synthetic HEIC with an embedded Display P3 profile to `crates/fotela-media/assets/` (generated pixels, made with `sips` or `heif-enc`; note the command in a comment next to it); verify it is a few KB and decodes with the bundled decoder
- [x] 2.2 (brief 03) Return the profile from `HeifDecoder::decode` when the output is a JPEG; test `a_heic_thumbnail_embeds_the_profile_the_decoder_wrote` passes under `FOTELA_HEIF_DIR=target/release/fotela-heif FOTELA_TEST_HEIF="included=works,ffmpeg=works"`, prints which decoder it used, and prints NOT TESTED when none is present
- [x] 2.3 (brief 03) `fotela_media::thumbnail` says whether its result is provisional (made by a decoder whose output cannot carry a profile); test `a_heic_thumbnail_from_a_decoder_that_cannot_carry_a_profile_has_none_and_is_provisional` exercises the ffmpeg candidate where present and reports it; the existing upright and self-check tests still pass
- [x] 2.4 (brief 04) `Viewer::thumbnail` does not write a provisional thumbnail to `derived/`, and `serve` answers it with `Cache-Control: no-store` and no `ETag`; tests in `fotela-core` and `fotela` state both, and state that an ordinary thumbnail is still cached and immutable

## 3. Version and cache

- [x] 3.1 (leader) Set `THUMB_VERSION` to 2; verify `cargo test -p fotela-core --test view` and the `serve` tests pass and that a timeline response carries `v2` thumbnail URLs
- [x] 3.2 (leader) Update `docs/design.md` (17.2 finding 4, 17.6, the cache-key note in section 16, the fallback thumbnails that are not kept) and `HANDOFF.md` (next steps, dead `-v1` directories) in Chinese; verify no remaining sentence says thumbnails carry no colour information

## 4. Check against real photos, numerically

- [x] 4.1 (leader) With `serve` on the acceptance library, fetch both sizes for all 40 HEIC assets into `target/`; verify every one embeds an ICC profile named "Display P3" of 548 bytes and that the decoded pixel hashes equal those recorded in 0.2 (attaching must not change pixels); delete the fetched files
- [x] 4.2 (leader) Count how many acceptance JPEGs embed a profile and verify their thumbnails embed the same bytes; report the counts
- [x] 4.3 (leader) Run in the Linux container from `HANDOFF.md` with `FOTELA_TEST_HEIF="heif-dec=works,ffmpeg=refused"`; verify the HEIC profile test reports what Debian's `heif-dec` does
- [x] 4.4 (leader) `cargo fmt --all --check`, `cargo clippy --workspace --all-targets --all-features -- -D warnings`, `cargo test --workspace`, `cargo deny check` all pass

## Workflow follow-up

- Ask the user to open the timeline and look at a few iPhone photos next to the originals: nobody has seen the real pictures rendered.
- Archive the change (`openspec archive embed-heic-colour-profile`) once the user accepts it; do not commit or push unless asked.

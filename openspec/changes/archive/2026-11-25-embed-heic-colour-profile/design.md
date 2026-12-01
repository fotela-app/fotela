# Design

## Context

See proposal.md for why. The current path (`fotela-media/src/thumb.rs`):

- HEIC: `heif::decode` runs the external decoder, reads its output file into a `DynamicImage`, and whatever else was in that file is dropped. `heif-dec` writes JPEG (`-q 95`); ffmpeg writes PPM.
- Built-in formats: `ImageReader::decode()`, which also drops the profile.
- Scale, turn, flatten onto white, encode with `JpegEncoder`. No profile is written.

`image` 0.25.10 (already a dependency) can read a profile from a decoder (`ImageDecoder::icc_profile`) and write one to a JPEG (`ImageEncoder::set_icc_profile`).

## Goals / Non-Goals

**Goals:**

- The profile travels next to the pixels from decode to encode, in one place, for every format.
- No new dependency.

**Non-Goals:**

- Any conversion of pixel values.
- Reading colour information out of the HEIC container ourselves.

## Decisions

**1. Attach the profile; do not convert to sRGB.**
Browsers colour-manage tagged JPEGs, so attaching is enough for a correct picture, and it keeps the wide gamut on displays that have it. Converting needs a colour-management library (lcms2 is MIT but C, linked in; pure-Rust ones would be a new dependency to vet) and loses gamut. Cost of attaching: 548 bytes per thumbnail for Display P3.
Correction (2026-11-25, checked against `Cargo.lock`): `moxcms`, a pure-Rust colour-management crate, is already in the tree through `image` 0.25.10, so "a new dependency" overstates the cost of converting. The user was shown this and kept the decision: attaching keeps the gamut, adds no direct dependency, and leaves pixel values untouched, which is what lets task 4.1 compare pixel hashes before and after.

**2. For HEIC, take the profile from the decoder's JPEG, not from the HEIC's `colr` box.**
Measured: bundled `heif-dec` embeds "Display P3" (548 bytes, identical across all 40 acceptance files). Parsing `colr` ourselves would cover the ffmpeg fallback too, but means walking item properties of tiled files in `isobmff.rs`: more parsing of untrusted input for a path that is not the shipped one. Revisit if ffmpeg ever becomes a path users rely on.

**3. One internal type for "pixels plus optional profile".**
Both decode paths return it; scaling and turning act on the pixels; the encoder attaches the profile. The decoders are opened as decoders (not `ImageReader::decode()`) so the profile can be asked for before the pixels are read. Limits and the panic guard stay as they are. Two things that need care (read from the `image` 0.25.10 source): `ImageReader::decode()` calls `limits.reserve(decoder.total_bytes())` before decoding and `into_decoder()` does not, so the new code must do it itself, in `thumb.rs` and in `heif.rs`; and the JPEG decoder's `icc_profile()` parses the headers again, so it runs inside the panic guard. An error from `icc_profile()` means "no profile", never a failed thumbnail.

**4. Only RGB profiles pass.**
Check the ICC header: at least 128 bytes, `acsp` signature at offset 36, colour space `RGB ` at offset 16. `image` turns grey and CMYK sources into RGB pixels; their profiles would then describe the wrong thing. Anything else is dropped silently and the thumbnail is made as today.

**5. Bump `THUMB_VERSION` to 2.**
Same original, different bytes: that is what the constant is for. It is already in the cache key and the URL.

**6. The decoder self-check does not look at profiles.**
The known picture has none, and a decoder without profile support still gives a usable thumbnail (as today). Profile carrying is tested separately with a second synthetic picture that has one.

**7. A HEIC thumbnail from a decoder that cannot carry a profile is not kept.** (User, 2026-11-25.)
The ffmpeg fallback hands over PPM, which has no place for a profile. Its thumbnails are still shown, but they are not written to `derived/` and are answered with `Cache-Control: no-store`, so nothing made without the profile outlives the moment the bundled decoder appears. The test is the kind of decoder ("its output format cannot carry a profile"), not "this picture came back without one": an untagged HEIC through `heif-dec` is right as it is and is cached normally. The signal travels as a `provisional` flag from `fotela_media::thumbnail` through `Viewer::thumbnail` to `serve`. Cost: on the fallback every HEIC tile is decoded again on every request (0.1 to 1 s each). Rejected: accepting and documenting (keeps something subtly wrong behind a cache-forever URL); putting a flag in the cache key and URL (the timeline would have to know the decoder when building URLs, and dead files stay behind).

## Risks / Trade-offs

- [Very large profiles (some scanner profiles are hundreds of KB) inflate 256-pixel thumbnails] → Accepted for now; none in the acceptance library is known. A size cap would have to drop the profile and make the picture wrong, so it is not added without evidence.
- [Scaling happens on non-linear P3 values] → Same as today for sRGB; no change in behaviour.
- [The profile fixture must be synthetic] → Make it with `sips` or `heif-enc` from generated pixels; never from a real photo. It will carry the 548-byte Display P3 profile that macOS embeds (the same bytes every iPhone photo carries).
- [`serve` on the fallback decodes every HEIC tile on every view] → Accepted (decision 7); the decoder permit in `serve.rs` already bounds how many run at once.

## Open Questions

None. Answered while building: PNG (`iCCP`) and WebP profiles both come through `icc_profile()` in `image` 0.25.10 and are carried; a test states it.

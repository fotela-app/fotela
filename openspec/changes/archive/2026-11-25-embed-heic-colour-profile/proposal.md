# Proposal

## Why

Every iPhone photo is affected: all 40 HEIC files in the acceptance library are Display P3, and their thumbnails are written without a colour profile, so a browser reads the P3 numbers as sRGB and shows them slightly washed out (design.md 17.2, finding 4). HANDOFF.md ranks this first among the next steps.

## What Changes

- A thumbnail carries the colour profile of the picture it was made from. Pixel values are not converted; the profile that gives them their meaning is attached to the JPEG.
- For HEIC the profile is taken from what the decoder writes. Measured on 2026-11-25: the bundled `heif-dec` puts a 548-byte "Display P3" ICC profile into its JPEG for all 40 acceptance files (one identical profile).
- The built-in formats that can carry a profile (JPEG, PNG, WebP) get the same treatment through the same path. Measured on the acceptance library: of 608 JPEGs, 3 embed Display P3, 5 embed sRGB and 600 embed nothing, so this is a small gain there, taken because it costs almost nothing once the path exists.
- A profile that does not describe RGB data (grey, CMYK) is not attached: thumbnails are always RGB and such a profile would make them wrong.
- `THUMB_VERSION` goes from 1 to 2, so thumbnail URLs and cache keys change and nothing stale is served.

Out of scope:

- Converting pixels to sRGB (needs a colour-management library: a new dependency and a licence question).
- A profile for HEIC decoded by the ffmpeg fallback: it hands over PPM, which carries none. Those thumbnails are shown but not cached (design decision 7). The decoder that ships with fotela is the supported path.
- Colour described only by `nclx` code points with no ICC profile, wide-gamut video, HDR gain maps.
- Removing the old `-v1` cache directories under `derived/`.

Nothing in design.md section 11 is touched: no sidecar, journal, naming or locator change. `serve` still writes only under `derived/`. No new dependency and no new licence.

## Capabilities

### New Capabilities

- `thumbnails`: what a thumbnail of an asset is guaranteed to be. This change adds only the colour requirements; the existing behaviour (sizes, orientation, 404 for what cannot be decoded) stays described in design.md section 16 and is not backfilled here.

### Modified Capabilities

None.

## Impact

- `crates/fotela-media/src/thumb.rs`, `heif.rs`: carry the profile from decode to encode; `THUMB_VERSION` 1 → 2.
- `crates/fotela-core/src/view.rs`, `crates/fotela/src/serve.rs`: a thumbnail made without a profile-capable decoder is not cached and is served `no-store`.
- A new synthetic test picture with an embedded profile under `crates/fotela-media/assets/`.
- `derived/`: every cached thumbnail is regenerated on next view; about 20 MB of v1 files in the acceptance library become dead weight on top of the 210 MB already there.
- Each thumbnail grows by the size of its profile (548 bytes for Display P3).
- `docs/design.md` 17.2 and 17.6, `HANDOFF.md` next steps.

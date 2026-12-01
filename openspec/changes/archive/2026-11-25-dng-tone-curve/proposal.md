# Proposal

## Why

The user looked at the DNG thumbnails on 2026-11-25: they look washed out. The cause is measured, not guessed. `fotela-raw` calls `rawler`'s `RawDevelop::default()`, which scales, demosaics, white-balances, converts the camera colours to sRGB and applies the plain sRGB gamma, and nothing else: no tone curve, and the DNG's `BaselineExposure` is not read. The result is colorimetrically flat, which on screen reads as lifted blacks, low contrast and low saturation. Cameras, Apple and Adobe all render with a contrast curve on top.

All 206 acceptance DNGs are Android files from one phone (OnePlus A5010): no preview, no `BaselineExposure`, no `ProfileToneCurve`, no camera profile. On 20 of them, against macOS Quick Look: darkest level 31 against 20, mean brightness 129 against 153, saturation about 16 % lower, grey SSIM 0.904. An approximate S-curve on top of today's output raised SSIM to 0.946 on all 20.

## What Changes

- `fotela-raw` develops to linear sRGB (every `rawler` step except its final gamma), then applies its own tone: an exposure lift and a black point in linear light, the sRGB gamma, and a smooth S-curve on each channel. Four constants, tuned numerically on the acceptance DNGs against Quick Look.
- A DNG's `BaselineExposure` (when present) is added to the lift, as the DNG specification intends.
- The colours the helper's self-check expects of `assets/quarters.dng` are re-measured.
- `THUMB_VERSION` goes from 2 to 3, so cached thumbnails are remade (all of them, lazily, on first view).

Out of scope: the lens-shading GainMap in Android's `OpcodeList2` (to be measured first), a file's own `ProfileToneCurve` and look tables, noise reduction, anything for non-RAW pictures beyond being remade under the new version.

Nothing in design.md section 11 is touched; no dependency is added.

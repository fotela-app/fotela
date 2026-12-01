# Design

## Decisions

1. **Our own curve, not Adobe's** (user, 2026-11-25). Adobe's default tone curve is a 1025-point table from the DNG SDK; copying it raises a licence question. A small formula with constants we own does not.
2. **Aim at Apple's rendering** (user, 2026-11-25): tune so brightness, blacks and saturation land near macOS Quick Look, which is what the user compares against on this machine.
3. **The tone, in order**, applied by `fotela-raw` to the linear sRGB result of `RawDevelop::new_with` with the default steps minus `SRgb`:
   1. `v = clamp((v * 2^(EXPOSURE_EV + baseline) − BLACK_POINT) / (1 − BLACK_POINT), 0, 1)` per channel, `baseline` the file's `BaselineExposure` or 0 (values outside −4..4 EV are ignored as 0: nonsense, not a request).
   2. `e = srgb(v)`, the standard sRGB transfer function.
   3. `out = s(e)`: `s(x) = (σ(k(x−p)) − σ(−kp)) / (σ(k(1−p)) − σ(−kp))`, `σ(t) = 1/(1+e^−t)`; so `s(0) = 0`, `s(1) = 1`, rising, steepest at `p`.
   4. `round(out * 255)`.
   Per channel, so the curve also restores saturation; no separate saturation step. Monochrome output gets the same, on its one channel.
4. **Constants** `EXPOSURE_EV`, `BLACK_POINT`, `CONTRAST` (k), `PIVOT` (p) are tuned by the leader on half of the 206 acceptance DNGs (every other file in path order) and checked on the other half. Pass bar on the held-out half, against Quick Look (`qlmanage -t -s 1440`), with ffmpeg `signalstats` on 512-wide copies and grey SSIM at 512 × 512 in the file's rotation: median SSIM ≥ 0.94; mean `YAVG` within ±10, mean `YMIN` within ±6, mean `SATAVG` within ±15 % of Quick Look's. Numbers only; no picture comes into the conversation.
5. **`BaselineExposure`** is read through `rawler::get_decoder(..).ifd(WellKnownIFD::Root)`; `rawler` decodes the tag but does not apply it or put it into `RawImage::dng_tags`.
6. **`THUMB_VERSION` 2 → 3** (user, 2026-11-25), not a RAW-only version: one constant, and the other thumbnails come out byte-identical anyway.
7. **Lens shading later** (user, 2026-11-25): a crude corner/centre test was dominated by picture content; it gets its own measurement.
8. **A black point, added while tuning** (2026-11-25): with only exposure, contrast and pivot, the darkest level stayed 5–13 above Quick Look's on every combination, and the combinations that pulled it down were over 120 % saturated. Subtracting 1 % of white in linear light after the lift (and stretching back to 0..1) fixed it. Black stays 0 and white 255.
9. **Result before the user looked** (design.md §18.5): `EXPOSURE_EV` 0.4, `BLACK_POINT` 0.01, `CONTRAST` 4, `PIVOT` 0.35. On the held-out 103, as served (1440 JPEG): median grey SSIM 0.991 (lowest 0.964), brightness −1.0, darkest −1.5, saturation 111 % of Quick Look's. Every file above 0.94.
10. **No extra exposure** (user, 2026-11-25): at +0.4 EV the thumbnails looked overexposed to the user. Quick Look's own rendering of these files is bright (15.5 % of pixels at white on 40 samples). `EXPOSURE_EV` is 0; the black point, contrast and pivot stay. Final, as served, on 40 samples: median grey SSIM 0.974, brightness −14.4 against Quick Look, 13.8 % at white (12.8 % already blown in the sensor data), saturation 110 %. This replaces decision 2 ("aim at Apple's rendering") for brightness; decision 4's brightness band no longer applies.

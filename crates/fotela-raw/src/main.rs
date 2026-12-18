//! `fotela-raw`: develops a camera RAW file into a picture, for fotela.
//!
//! fotela runs this program as a separate process so that `rawler` (LGPL-2.1)
//! is never linked into fotela itself.
//!
//! Contract: `fotela-raw develop` reads a whole RAW file from stdin and writes
//! a binary PPM (P6, 8-bit sRGB, default crop applied, not turned, toned for
//! display: exposure lift, black point, sRGB transfer function, S-shaped
//! contrast) to stdout. `fotela-raw develop --max-edge <N>` writes it scaled so
//! that its longer side is at most N, with the scaling fotela itself applies
//! (`DynamicImage::thumbnail`), so fotela gets the same pixels without reading
//! the full picture: on macOS the large buffers of 16-megapixel pictures read
//! one after another made fotela's memory grow by about 46 MB each.
//! Exit 0 on success, 1 on failure (one line on stderr, nothing on stdout),
//! 2 on a usage error. `fotela-raw --version` prints the version.

use std::io::{Read, Write};
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
        ["--version"] => {
            println!("fotela-raw {}", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        ["develop"] => finish(run(None)),
        ["develop", "--max-edge", edge] => match edge.parse::<u32>() {
            Ok(edge) if edge > 0 => finish(run(Some(edge))),
            _ => usage(),
        },
        _ => usage(),
    }
}

fn usage() -> ExitCode {
    eprintln!("usage: fotela-raw develop [--max-edge <pixels>] < raw-file > picture.ppm");
    ExitCode::from(2)
}

fn finish(ran: Result<(), String>) -> ExitCode {
    match ran {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("fotela-raw: {message}");
            ExitCode::from(1)
        }
    }
}

fn run(max_edge: Option<u32>) -> Result<(), String> {
    let mut input = Vec::new();
    std::io::stdin()
        .lock()
        .read_to_end(&mut input)
        .map_err(|e| format!("cannot read stdin: {e}"))?;
    let ppm = develop(&input, max_edge)?;
    let mut out = std::io::stdout().lock();
    out.write_all(&ppm).map_err(|e| format!("cannot write the picture: {e}"))?;
    out.flush().map_err(|e| format!("cannot write the picture: {e}"))
}

// The black point, contrast and pivot were tuned on 2026-11-25 against macOS
// Quick Look on every other one of 206 phone DNGs and checked on the other
// half. Quick Look's brightness (+0.4 EV here) looked overexposed to the user,
// so there is no extra lift: about 0.4 stop darker than Quick Look, median
// grey SSIM against it 0.974 (0.904 before the tone). design.md section 18.5.

/// Exposure lift in stops, added to the file's BaselineExposure. Zero: the
/// user found Quick Look's brighter rendering overexposed.
const EXPOSURE_EV: f32 = 0.0;
/// Linear level, after the lift, that becomes black; the rest is stretched
/// back to 0..1. Removes the haze that left the shadows grey.
const BLACK_POINT: f32 = 0.01;
/// Steepness of the S-curve.
const CONTRAST: f32 = 4.0;
/// Where the S-curve is steepest, in display values 0..1.
const PIVOT: f32 = 0.35;

fn develop(input: &[u8], max_edge: Option<u32>) -> Result<Vec<u8>, String> {
    use rawler::imgop::develop::{Intermediate, ProcessingStep, RawDevelop};
    let source = rawler::rawsource::RawSource::new_from_slice(input);
    let raw = rawler::decode(&source, &rawler::decoders::RawDecodeParams::default())
        .map_err(|e| format!("cannot decode the RAW file: {e}"))?;
    let developed = RawDevelop::new_with(&[
        ProcessingStep::Rescale,
        ProcessingStep::Demosaic,
        ProcessingStep::FujiRotate,
        ProcessingStep::CropActiveArea,
        ProcessingStep::WhiteBalance,
        ProcessingStep::Calibrate,
        ProcessingStep::CropDefault,
    ])
    .develop_intermediate(&raw)
    .map_err(|e| format!("cannot develop the RAW file: {e}"))?;
    let gain = (EXPOSURE_EV + baseline_exposure(&source)).exp2();
    let (width, height, bytes): (usize, usize, Vec<u8>) = match &developed {
        Intermediate::ThreeColor(pixels) => (
            pixels.width,
            pixels.height,
            pixels.data.iter().flatten().map(|&v| tone(v, gain)).collect(),
        ),
        Intermediate::Monochrome(pixels) => (
            pixels.width,
            pixels.height,
            pixels.data.iter().flat_map(|&v| [tone(v, gain); 3]).collect(),
        ),
        _ => return Err("the developed data is not a picture".into()),
    };
    let (width, height, bytes) = match max_edge {
        Some(edge) if width.max(height) > edge as usize => {
            let picture = u32::try_from(width)
                .ok()
                .zip(u32::try_from(height).ok())
                .and_then(|(w, h)| image::RgbImage::from_raw(w, h, bytes))
                .ok_or("the developed picture has another size than it says")?;
            // The very call fotela's `thumb::shown` makes on the full picture.
            let small = image::DynamicImage::ImageRgb8(picture).thumbnail(edge, edge).into_rgb8();
            (small.width() as usize, small.height() as usize, small.into_raw())
        }
        _ => (width, height, bytes),
    };
    let mut ppm = format!("P6\n{width} {height}\n255\n").into_bytes();
    ppm.extend_from_slice(&bytes);
    Ok(ppm)
}

/// The file's `BaselineExposure` in stops; 0.0 when absent or nonsense.
fn baseline_exposure(source: &rawler::rawsource::RawSource) -> f32 {
    let value = (|| {
        let decoder = rawler::get_decoder(source).ok()?;
        let ifd = decoder.ifd(rawler::decoders::WellKnownIFD::Root).ok()??;
        let entry = ifd.get_entry(rawler::tags::DngTag::BaselineExposure)?;
        entry.value.get_f32(0).ok()?
    })();
    match value {
        Some(v) if v.is_finite() && (-4.0..=4.0).contains(&v) => v,
        _ => 0.0,
    }
}

fn srgb(v: f32) -> f32 {
    if v <= 0.003_130_8 {
        12.92 * v
    } else {
        1.055 * v.powf(1.0 / 2.4) - 0.055
    }
}

fn sigmoid(t: f32) -> f32 {
    1.0 / (1.0 + (-t).exp())
}

/// S-shaped contrast on display values: 0 stays 0, 1 stays 1.
fn curve(x: f32) -> f32 {
    let lo = sigmoid(-CONTRAST * PIVOT);
    let hi = sigmoid(CONTRAST * (1.0 - PIVOT));
    (sigmoid(CONTRAST * (x - PIVOT)) - lo) / (hi - lo)
}

/// One linear channel value to a display byte.
fn tone(linear: f32, gain: f32) -> u8 {
    let v = ((linear * gain - BLACK_POINT) / (1.0 - BLACK_POINT)).clamp(0.0, 1.0);
    let v = if v.is_nan() { 0.0 } else { v };
    let s = curve(srgb(v));
    (s * 255.0).round().clamp(0.0, 255.0) as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_curve_keeps_black_and_white_and_rises() {
        assert!(curve(0.0).abs() < 1e-6);
        assert!((curve(1.0) - 1.0).abs() < 1e-6);
        let mut last = curve(0.0);
        for i in 1..=100 {
            let now = curve(i as f32 / 100.0);
            assert!(now > last, "step {i}");
            last = now;
        }
        for g in [1.0, 2.0] {
            assert_eq!(tone(0.0, g), 0);
            assert_eq!(tone(1.0, g), 255);
        }
    }

    #[test]
    fn the_curve_adds_contrast_around_its_pivot() {
        // Steeper than no curve at all around the pivot, flatter at both ends.
        let slope = |x: f32| (curve(x + 0.01) - curve(x - 0.01)) / 0.02;
        assert!(slope(PIVOT) > 1.2, "{}", slope(PIVOT));
        assert!(slope(0.02) < 1.0, "{}", slope(0.02));
        assert!(slope(0.98) < 1.0, "{}", slope(0.98));
    }

    #[test]
    fn light_below_the_black_point_is_black_and_just_above_it_is_not() {
        assert_eq!(tone(BLACK_POINT * 0.9, 1.0), 0);
        assert!(tone(BLACK_POINT * 1.5, 1.0) > 0);
    }

    #[test]
    fn more_gain_is_never_darker() {
        let mut greater = false;
        for i in 0..=20 {
            let v = i as f32 * 0.05;
            let (a, b) = (tone(v, 1.0), tone(v, 2.0));
            assert!(b >= a, "{v}");
            greater |= b > a;
        }
        assert!(greater);
    }
}

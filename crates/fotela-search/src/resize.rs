//! The resize transformers' Gemma 4 image processor does: torchvision's
//! uint8 antialiased bicubic, which is Pillow's algorithm in fixed point.
//! Horizontal pass first, rounded to 8 bits, then the vertical pass. Its
//! output matched torchvision's byte for byte on the bake-off's photos but for
//! ±1 on about 1% of the bytes; the vectors were the same to a median cosine of
//! 0.99998.

/// Bits of the fixed-point weights, as Pillow's.
const BITS: u32 = 22;

/// The bicubic kernel with a = -0.5, as Pillow's.
fn cubic(x: f64) -> f64 {
    let (x, a) = (x.abs(), -0.5);
    if x < 1.0 {
        ((a + 2.0) * x - (a + 3.0)) * x * x + 1.0
    } else if x < 2.0 {
        (((x - 5.0) * x + 8.0) * x - 4.0) * a
    } else {
        0.0
    }
}

/// For each output index along one axis: the first input index it reads, and
/// its fixed-point weights.
fn weights(input: usize, output: usize) -> Vec<(usize, Vec<i64>)> {
    let scale = input as f64 / output as f64;
    let filter_scale = scale.max(1.0);
    let support = 2.0 * filter_scale;
    (0..output)
        .map(|i| {
            let centre = scale * (i as f64 + 0.5);
            let low = ((centre - support + 0.5) as i64).max(0) as usize;
            let high = ((centre + support + 0.5) as i64).min(input as i64) as usize;
            let w: Vec<f64> = (low..high).map(|j| cubic((j as f64 - centre + 0.5) / filter_scale)).collect();
            let sum: f64 = w.iter().sum();
            let fixed = w
                .iter()
                .map(|x| {
                    let v = x / sum * f64::from(1u32 << BITS);
                    if v < 0.0 {
                        (v - 0.5).trunc() as i64
                    } else {
                        (v + 0.5).trunc() as i64
                    }
                })
                .collect();
            (low, fixed)
        })
        .collect()
}

fn clip(acc: i64) -> u8 {
    (acc >> BITS).clamp(0, 255) as u8
}

/// `rgb` (`width` × `height`, 3 bytes a pixel, rows top to bottom) resized to
/// `to_width` × `to_height`.
pub fn resize_rgb8(rgb: &[u8], width: usize, height: usize, to_width: usize, to_height: usize) -> Vec<u8> {
    assert_eq!(rgb.len(), width * height * 3, "a {width} x {height} RGB picture");
    let mut across = vec![0u8; height * to_width * 3];
    for (x, (low, k)) in weights(width, to_width).iter().enumerate() {
        for y in 0..height {
            for c in 0..3 {
                let mut acc: i64 = 1 << (BITS - 1);
                for (j, w) in k.iter().enumerate() {
                    acc += i64::from(rgb[(y * width + low + j) * 3 + c]) * w;
                }
                across[(y * to_width + x) * 3 + c] = clip(acc);
            }
        }
    }
    let mut out = vec![0u8; to_height * to_width * 3];
    for (y, (low, k)) in weights(height, to_height).iter().enumerate() {
        for x in 0..to_width {
            for c in 0..3 {
                let mut acc: i64 = 1 << (BITS - 1);
                for (j, w) in k.iter().enumerate() {
                    acc += i64::from(across[((low + j) * to_width + x) * 3 + c]) * w;
                }
                out[(y * to_width + x) * 3 + c] = clip(acc);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A picture whose bytes are a fixed function of the position, as
    /// `tests/fixtures/resize.py` makes it.
    fn pattern(width: usize, height: usize) -> Vec<u8> {
        let mut out = Vec::with_capacity(width * height * 3);
        for y in 0..height {
            for x in 0..width {
                for c in 0..3 {
                    out.push(((x * 7 + y * 13 + c * 61 + (x * y) % 17 * 5) % 256) as u8);
                }
            }
        }
        out
    }

    #[test]
    fn a_resize_gives_torchvisions_bytes_down_and_up() {
        // Made by torchvision 0.29.2 (`tests/fixtures/resize.py`), with the
        // share of bytes that may be 1 off: 0.35% down and 2.06% up were
        // measured (2026-12-17). Photos are made smaller; only a small one is
        // made larger.
        // From width, height; to width, height; torchvision's bytes; one in how many may be off.
        type Case = (usize, usize, usize, usize, &'static [u8], usize);
        let cases: [Case; 2] = [
            (
                97,
                61,
                48,
                32,
                include_bytes!("../tests/fixtures/resize-97x61-48x32.rgb"),
                100,
            ),
            (40, 30, 96, 48, include_bytes!("../tests/fixtures/resize-40x30-96x48.rgb"), 40),
        ];
        for (w, h, ow, oh, want, one_in) in cases {
            let got = resize_rgb8(&pattern(w, h), w, h, ow, oh);
            assert_eq!(got.len(), want.len());
            let off = got.iter().zip(want).filter(|(a, b)| a != b).count();
            let worst = got.iter().zip(want).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
            eprintln!(
                "{w}x{h} -> {ow}x{oh}: {off} of {} bytes differ, by at most {worst}",
                got.len()
            );
            assert!(worst <= 1, "{worst}");
            assert!(off * one_in <= got.len(), "{off} of {}", got.len());
        }
    }

    #[test]
    fn the_same_size_gives_the_same_bytes() {
        let p = pattern(20, 10);
        assert_eq!(resize_rgb8(&p, 20, 10, 20, 10), p);
    }
}

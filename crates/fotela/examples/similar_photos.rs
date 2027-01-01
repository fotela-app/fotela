//! Writes a folder of made-up photos with copies among them, for the walk of the Duplicates page.
//! No real photo is used, and the bytes are always the same.
//!
//! `cargo run -q -p fotela --example similar_photos -- <folder>` creates `<folder>`; an existing
//! non-empty one is refused. It prints one JSON line with the number of files.
//!
//! The groups it makes, by file name:
//! - `beach`: a large photo, a small copy, and the small copy enlarged past the large one;
//! - `harbour`: a large photo, a small copy, and a copy of the large one's size with more bytes;
//! - `forest`: a large photo and a small copy;
//! - `chain`: three sizes of one picture, of which the first and the third have times seconds apart,
//!   so that the third matches only the second;
//! - `IMG_5`: a DNG and the camera's JPEG of the same second;
//! - `burst`: two alike in the same second and of the same size;
//! - `lonely.jpg` has nothing like it.

use fotela_media::testkit::{JpegSpec, photo_jpeg, picture_jpeg, raw_dng};
use fotela_media::{Stored, upright};
use std::io::Cursor;
use std::path::Path;
use std::process::ExitCode;

/// The grid sizes of the noise a picture is made of, in pixels, and the share of each. Detail at
/// every size is what makes a copy enlarged from a small one poorer than the photo itself.
const OCTAVES: [(u32, i64); 9] = [(1, 2), (2, 2), (4, 2), (8, 2), (16, 2), (32, 2), (64, 3), (128, 4), (256, 4)];

/// A number from 0 to 255 for a place of a grid.
fn noise(seed: u64, cell: u32, x: u32, y: u32) -> i64 {
    let mut z = seed
        .wrapping_mul(0x9e37_79b9_7f4a_7c15)
        .wrapping_add((u64::from(cell) << 48) ^ (u64::from(x) << 24) ^ u64::from(y));
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    ((z ^ (z >> 31)) >> 56) as i64
}

/// The noise of one grid at a pixel, between its four corners.
fn smooth(seed: u64, cell: u32, x: u32, y: u32) -> i64 {
    let (gx, gy, fx, fy) = (x / cell, y / cell, i64::from(x % cell), i64::from(y % cell));
    let size = i64::from(cell);
    let top = noise(seed, cell, gx, gy) * (size - fx) + noise(seed, cell, gx + 1, gy) * fx;
    let bottom = noise(seed, cell, gx, gy + 1) * (size - fx) + noise(seed, cell, gx + 1, gy + 1) * fx;
    (top * (size - fy) + bottom * fy) / (size * size)
}

/// A picture of one width and height as grey-blue-brown noise, the same for the same seed.
fn scene(seed: u64, width: u32, height: u32) -> Picture {
    let total: i64 = OCTAVES.iter().map(|(_, share)| share).sum();
    let mut picture = Picture::new(width, height);
    for y in 0..height {
        for x in 0..width {
            let sum: i64 = OCTAVES
                .iter()
                .map(|&(cell, share)| share * (smooth(seed, cell, x, y) - 128))
                .sum();
            let value = 128 + sum * 5 / (total * 2);
            // A slow change of colour, different for each seed.
            let tint = (smooth(seed + 1, 256, x, y) - 128) / 4;
            picture.set(x, y, [value + tint, value, value - tint]);
        }
    }
    picture
}

/// RGB bytes, row by row.
struct Picture {
    width: u32,
    height: u32,
    pixels: Vec<[u8; 3]>,
}

impl Picture {
    fn new(width: u32, height: u32) -> Picture {
        Picture {
            width,
            height,
            pixels: vec![[0; 3]; (width * height) as usize],
        }
    }

    fn get(&self, x: u32, y: u32) -> [u8; 3] {
        self.pixels[(y * self.width + x) as usize]
    }

    fn set(&mut self, x: u32, y: u32, value: [i64; 3]) {
        self.pixels[(y * self.width + x) as usize] = value.map(|v| v.clamp(0, 255) as u8);
    }

    /// Smaller: every pixel is the mean of those it covers.
    fn shrunk(&self, width: u32, height: u32) -> Picture {
        let mut out = Picture::new(width, height);
        for y in 0..height {
            let (top, bottom) = (y * self.height / height, (y + 1) * self.height / height);
            for x in 0..width {
                let (left, right) = (x * self.width / width, (x + 1) * self.width / width);
                let mut sum = [0i64; 3];
                for yy in top..bottom {
                    for xx in left..right {
                        for (s, v) in sum.iter_mut().zip(self.get(xx, yy)) {
                            *s += i64::from(v);
                        }
                    }
                }
                let count = i64::from((bottom - top) * (right - left));
                out.set(x, y, sum.map(|s| s / count));
            }
        }
        out
    }

    /// Larger: every pixel lies between four of these.
    fn enlarged(&self, width: u32, height: u32) -> Picture {
        let place = |at: u32, from: u32, to: u32| {
            let at = u64::from(at) * u64::from(from - 1) * 256 / u64::from(to - 1);
            ((at / 256) as u32, ((at / 256) as u32 + 1).min(from - 1), (at % 256) as i64)
        };
        let mut out = Picture::new(width, height);
        for y in 0..height {
            let (top, bottom, down) = place(y, self.height, height);
            for x in 0..width {
                let (left, right, along) = place(x, self.width, width);
                let mix = |row: u32, channel: usize| {
                    i64::from(self.get(left, row)[channel]) * (256 - along) + i64::from(self.get(right, row)[channel]) * along
                };
                out.set(
                    x,
                    y,
                    [0, 1, 2].map(|c| (mix(top, c) * (256 - down) + mix(bottom, c) * down) >> 16),
                );
            }
        }
        out
    }

    /// As a JPEG with the EXIF of `spec`.
    fn jpeg(&self, spec: &JpegSpec, quality: u8) -> Vec<u8> {
        // `fotela` has no dependency of its own on the image crate: a picture of the right size is
        // asked of `fotela_media` and painted over.
        let plain = photo_jpeg(&JpegSpec::default(), self.width, self.height);
        let stored = Stored {
            orientation: None,
            size: None,
            duration_ms: None,
        };
        let mut picture = upright(Cursor::new(plain), "image/jpeg", stored, u32::MAX).expect("the testkit's own JPEG decodes");
        for (x, y, pixel) in picture.enumerate_pixels_mut() {
            pixel.0 = self.get(x, y);
        }
        picture_jpeg(spec, &picture, quality)
    }
}

/// Taken with the made-up camera.
fn taken(date: &str) -> JpegSpec<'_> {
    JpegSpec {
        date_time_original: Some(date),
        make: Some("Fotela"),
        model: Some("Synthetic Cam"),
        ..Default::default()
    }
}

/// A file's name and its bytes.
type Files = Vec<(&'static str, Vec<u8>)>;

fn files() -> Files {
    let undated = JpegSpec::default();
    let mut out: Files = Vec::new();

    let beach = scene(11, 1600, 1200);
    let small = beach.shrunk(800, 600);
    out.push(("beach.jpg", beach.jpeg(&taken("2024:03:10 10:00:00"), 90)));
    out.push(("beach-small.jpg", small.jpeg(&undated, 90)));
    out.push(("beach-enlarged.jpg", small.enlarged(2400, 1800).jpeg(&undated, 90)));

    let harbour = scene(23, 1600, 1200);
    let dated = JpegSpec {
        gps: Some((52.52, 13.405)),
        ..taken("2024:04:11 11:00:00")
    };
    out.push(("harbour.jpg", harbour.jpeg(&dated, 85)));
    out.push(("harbour-small.jpg", harbour.shrunk(800, 600).jpeg(&undated, 85)));
    out.push(("harbour-heavy.jpg", harbour.jpeg(&undated, 98)));

    let forest = scene(37, 1600, 1200);
    out.push(("forest.jpg", forest.jpeg(&taken("2024:04:20 08:00:00"), 85)));
    out.push(("forest-small.jpg", forest.shrunk(640, 480).jpeg(&undated, 85)));

    let chain = scene(41, 1600, 1200);
    out.push(("chain-first.jpg", chain.jpeg(&taken("2024:05:01 10:00:00"), 90)));
    out.push(("chain-middle.jpg", chain.shrunk(1200, 900).jpeg(&undated, 90)));
    out.push((
        "chain-third.jpg",
        chain.shrunk(800, 600).jpeg(&taken("2024:05:01 10:00:05"), 90),
    ));

    let shot = taken("2024:06:02 12:00:00");
    out.push(("IMG_5.dng", raw_dng(&shot)));
    out.push(("IMG_5.jpg", scene(53, 1600, 1200).jpeg(&shot, 90)));

    let burst = scene(67, 1200, 900);
    let second = taken("2024:07:01 09:00:00");
    out.push(("burst-1.jpg", burst.jpeg(&second, 85)));
    out.push(("burst-2.jpg", burst.jpeg(&second, 92)));

    out.push(("lonely.jpg", scene(71, 1600, 1200).jpeg(&taken("2024:08:01 15:00:00"), 85)));
    out
}

/// Writes the photos into `folder` (created if missing); the number of files.
pub fn write_all(folder: &Path) -> std::io::Result<usize> {
    std::fs::create_dir_all(folder)?;
    let files = files();
    for (name, bytes) in &files {
        std::fs::write(folder.join(name), bytes)?;
    }
    Ok(files.len())
}

fn main() -> ExitCode {
    let Some(folder) = std::env::args_os().nth(1) else {
        eprintln!("usage: similar_photos <folder>");
        return ExitCode::from(2);
    };
    let folder = Path::new(&folder);
    let refused = match std::fs::read_dir(folder) {
        Ok(mut entries) => entries.next().is_some(),
        Err(_) => false,
    };
    if refused {
        eprintln!("{} is not empty; choose a folder that does not exist yet", folder.display());
        return ExitCode::from(2);
    }
    match write_all(folder) {
        Ok(count) => {
            println!("{}", serde_json::json!({ "files": count }));
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("cannot write the photos to {}: {e}", folder.display());
            ExitCode::from(2)
        }
    }
}

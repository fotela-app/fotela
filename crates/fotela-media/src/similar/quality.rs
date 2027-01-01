//! How much real detail an original holds, so that of copies of one picture the best can be named:
//! a small photo blown up, or a large one saved badly, does not win for its pixels.

use crate::{Source, Stored, ThumbError};
use image::{GrayImage, RgbImage};
use std::cmp::{Ordering, Reverse};
use std::io::{self, Read, Seek, SeekFrom};

/// The smallest long edge looked at; each further one is twice the one before.
const FIRST_EDGE: u32 = 256;

/// A size still holds real detail when its fine detail is at least this share of that of the size
/// below. A photo loses a little at each size; an enlarged one loses about half or more at its top
/// size.
const HOLDS: f64 = 0.65;

/// What was measured of one original.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Quality {
    /// The long edge at which fine detail still holds, in half octaves: `round(2 * log2(edge))`.
    #[serde(rename = "e")]
    real_edge: u8,
    /// The file's own long edge is more than 1.5 times the real one.
    #[serde(rename = "x")]
    enlarged: bool,
    /// How coarsely a JPEG was compressed, in steps from 0.
    #[serde(rename = "c")]
    coarse: u8,
    /// How much is burnt out or black, in steps from 0.
    #[serde(rename = "l")]
    lost: u8,
}

impl Quality {
    /// The better is the greater. Equal: of like quality.
    pub fn compare(&self, other: &Quality) -> Ordering {
        self.rank().cmp(&other.rank())
    }

    fn rank(&self) -> (u8, Reverse<bool>, Reverse<u8>, Reverse<u8>) {
        (
            self.real_edge,
            Reverse(self.enlarged),
            Reverse(self.coarse),
            Reverse(self.lost),
        )
    }
}

/// Measures an original at its full size. A DNG is not measured: whoever calls knows its place.
pub fn measure<R: Source>(mut original: R, mime: &str, stored: Stored) -> Result<Quality, ThumbError> {
    let picture = crate::upright(&mut original, mime, stored, u32::MAX)?;
    let coarse = if mime == "image/jpeg" {
        let table = original
            .seek(SeekFrom::Start(0))
            .and_then(|_| luminance_table(&mut original))
            .map_err(|e| ThumbError::Decode(e.to_string()))?;
        table.map_or(0, |t| coarse_step(&t))
    } else {
        0
    };
    let lost = lost_step(&picture);
    let grey = image::imageops::grayscale(&picture);
    drop(picture);
    let own = grey.width().max(grey.height());
    let real = real_edge(&grey);
    Ok(Quality {
        real_edge: (2.0 * f64::from(real.max(1)).log2()).round() as u8,
        enlarged: u64::from(own) * 2 > u64::from(real) * 3,
        coarse,
        lost,
    })
}

/// The long edge, going up from the smallest, before the first size that no longer holds. A larger
/// size is not asked after that: next to one with no detail, no detail would pass.
fn real_edge(grey: &GrayImage) -> u32 {
    let own = grey.width().max(grey.height());
    let mut real = own.min(FIRST_EDGE);
    let mut below = None;
    let mut edge = real;
    loop {
        let detail = if edge == own {
            fine_detail(grey)
        } else {
            let side = |n: u32| ((u64::from(n) * u64::from(edge) + u64::from(own) / 2) / u64::from(own)).max(1) as u32;
            fine_detail(&shrink(grey, side(grey.width()), side(grey.height())))
        };
        if let Some(below) = below {
            if !(detail > 0.0 && detail >= HOLDS * below) {
                return real;
            }
            real = edge;
        }
        if edge == own {
            return real;
        }
        below = Some(detail);
        edge = edge.saturating_mul(2).min(own);
    }
}

/// The mean difference between a picture and itself shrunk by half and enlarged again, divided by
/// its spread. 0 for a flat picture.
fn fine_detail(grey: &GrayImage) -> f64 {
    let (width, height) = grey.dimensions();
    let half = shrink(grey, width.div_ceil(2), height.div_ceil(2));
    // Where a pixel lies in the half picture, in 256ths, and its two neighbours there.
    let places = |to: u32, from: u32| -> Vec<(usize, usize, u64)> {
        (0..u64::from(to))
            .map(|i| {
                let at = ((2 * i + 1) * u64::from(from) * 128 / u64::from(to)).saturating_sub(128);
                let at = at.min(u64::from(from - 1) * 256);
                let first = (at / 256) as usize;
                (first, (first + 1).min(from as usize - 1), at % 256)
            })
            .collect()
    };
    let columns = places(width, half.width());
    let (mut difference, mut sum, mut squares) = (0u64, 0u64, 0u64);
    for (row, (top, bottom, down)) in grey.rows().zip(places(height, half.height())) {
        let line = |y: usize| &half.as_raw()[y * half.width() as usize..][..half.width() as usize];
        let (top, bottom) = (line(top), line(bottom));
        for (pixel, &(left, right, along)) in row.zip(&columns) {
            let mix = |l: &[u8]| u64::from(l[left]) * (256 - along) + u64::from(l[right]) * along;
            let enlarged = mix(top) * (256 - down) + mix(bottom) * down;
            let value = u64::from(pixel[0]);
            difference += (value << 16).abs_diff(enlarged);
            sum += value;
            squares += value * value;
        }
    }
    let count = f64::from(width) * f64::from(height);
    let mean = sum as f64 / count;
    let spread = (squares as f64 / count - mean * mean).max(0.0).sqrt();
    if spread > 0.0 {
        difference as f64 / 65536.0 / count / spread
    } else {
        0.0
    }
}

/// Area average: every pixel of the result is the mean of the ground it covers, parts of pixels
/// counted by their share. `width` and `height` are no larger than the picture's.
fn shrink(grey: &GrayImage, width: u32, height: u32) -> GrayImage {
    // For each output place, the source places it covers and by how much, in units of which one
    // source pixel has `to` and one output pixel `from`.
    let covers = |from: u32, to: u32| -> Vec<Vec<(usize, u64)>> {
        let (from, to) = (u64::from(from), u64::from(to));
        (0..to)
            .map(|i| {
                let (start, end) = (i * from, (i + 1) * from);
                (start / to..end.div_ceil(to))
                    .map(|k| (k as usize, end.min((k + 1) * to) - start.max(k * to)))
                    .collect()
            })
            .collect()
    };
    let columns = covers(grey.width(), width);
    let area = u64::from(grey.width()) * u64::from(grey.height());
    let mut out = Vec::with_capacity(width as usize * height as usize);
    let mut sums = vec![0u64; width as usize];
    for rows in covers(grey.height(), height) {
        sums.fill(0);
        for (y, share) in rows {
            let line = &grey.as_raw()[y * grey.width() as usize..][..grey.width() as usize];
            for (sum, column) in sums.iter_mut().zip(&columns) {
                *sum += share * column.iter().map(|&(x, part)| u64::from(line[x]) * part).sum::<u64>();
            }
        }
        out.extend(sums.iter().map(|sum| ((sum + area / 2) / area) as u8));
    }
    GrayImage::from_fn(width, height, |x, y| image::Luma([out[(y * width + x) as usize]]))
}

/// The luminance quantisation table of a JPEG: the first one with id 0 before the scan, found by
/// going from segment to segment, so that the tables of an embedded preview are not seen. `None`
/// when there is none to be found.
fn luminance_table<R: Read + Seek>(file: &mut R) -> io::Result<Option<[u16; 64]>> {
    match find_table(file) {
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => Ok(None),
        found => found,
    }
}

fn find_table<R: Read + Seek>(file: &mut R) -> io::Result<Option<[u16; 64]>> {
    fn byte<R: Read>(file: &mut R) -> io::Result<u8> {
        let mut one = [0];
        file.read_exact(&mut one)?;
        Ok(one[0])
    }
    if [byte(file)?, byte(file)?] != [0xff, 0xd8] {
        return Ok(None);
    }
    loop {
        if byte(file)? != 0xff {
            return Ok(None);
        }
        let mut marker = byte(file)?;
        while marker == 0xff {
            marker = byte(file)?;
        }
        match marker {
            // The scan or the end of the picture.
            0xda | 0xd9 => return Ok(None),
            // Markers without a length.
            0x01 | 0xd0..=0xd8 => continue,
            _ => {}
        }
        let length = u16::from_be_bytes([byte(file)?, byte(file)?]);
        let Some(length) = length.checked_sub(2) else {
            return Ok(None);
        };
        if marker != 0xdb {
            file.seek(SeekFrom::Current(i64::from(length)))?;
            continue;
        }
        let mut segment = vec![0; usize::from(length)];
        file.read_exact(&mut segment)?;
        let mut rest = segment.as_slice();
        while let Some((&head, after)) = rest.split_first() {
            let wide = head >> 4 != 0;
            let Some((values, after)) = after.split_at_checked(if wide { 128 } else { 64 }) else {
                return Ok(None);
            };
            if head & 0x0f == 0 {
                return Ok(Some(std::array::from_fn(|i| {
                    if wide {
                        u16::from_be_bytes([values[2 * i], values[2 * i + 1]])
                    } else {
                        u16::from(values[i])
                    }
                })));
            }
            rest = after;
        }
    }
}

fn coarse_step(table: &[u16; 64]) -> u8 {
    let mean = table.iter().map(|&v| u32::from(v)).sum::<u32>() / 64;
    match mean {
        0..4 => 0,
        4..8 => 1,
        8..16 => 2,
        16..32 => 3,
        _ => 4,
    }
}

fn lost_step(picture: &RgbImage) -> u8 {
    let lost = picture
        .pixels()
        .filter(|p| p.0.iter().all(|&v| v >= 254) || p.0.iter().all(|&v| v <= 1))
        .count() as u64;
    let all = u64::from(picture.width()) * u64::from(picture.height());
    match lost * 100 {
        n if n < all => 0,
        n if n < all * 5 => 1,
        n if n < all * 20 => 2,
        _ => 3,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::codecs::jpeg::JpegEncoder;
    use image::imageops::FilterType;
    use image::{ImageFormat, Rgb};
    use std::io::Cursor;

    /// A number from 0 to 1 that only its place and the octave decide.
    fn seeded(x: u32, y: u32, octave: u32) -> f32 {
        let mut n = x.wrapping_mul(0x9e37_79b1) ^ y.wrapping_mul(0x85eb_ca77) ^ octave.wrapping_mul(0xc2b2_ae3d);
        n = (n ^ (n >> 15)).wrapping_mul(0x2c1b_3c6d);
        n = (n ^ (n >> 13)).wrapping_mul(0x297a_2d39);
        ((n ^ (n >> 16)) >> 16) as f32 / 65535.0
    }

    /// Noise with fine detail at every size: octaves of cells of 1, 2, 4, … pixels, the larger ones
    /// somewhat stronger, as in a photograph.
    fn photo(width: u32, height: u32) -> RgbImage {
        let octaves: Vec<(u32, f32)> = (0..8).map(|o| (o, (1.15f32).powi(o as i32))).collect();
        let total: f32 = octaves.iter().map(|(_, a)| a).sum();
        RgbImage::from_fn(width, height, |x, y| {
            let sum: f32 = octaves
                .iter()
                .map(|&(o, strength)| {
                    let cell = (1 << o) as f32;
                    let (fx, fy) = (x as f32 / cell, y as f32 / cell);
                    let (cx, cy) = (fx as u32, fy as u32);
                    let (dx, dy) = (fx.fract(), fy.fract());
                    let line = |cy| seeded(cx, cy, o) * (1.0 - dx) + seeded(cx + 1, cy, o) * dx;
                    strength * (line(cy) * (1.0 - dy) + line(cy + 1) * dy)
                })
                .sum();
            // Stretched about the middle, since the sum of many octaves is narrow.
            let v = (128.0 + (sum / total - 0.5) * 600.0).clamp(0.0, 255.0) as u8;
            Rgb([v, v, v])
        })
    }

    fn jpeg(picture: &RgbImage, quality: u8) -> Vec<u8> {
        let mut out = Vec::new();
        JpegEncoder::new_with_quality(&mut out, quality)
            .encode_image(picture)
            .unwrap();
        out
    }

    fn of(bytes: &[u8], mime: &str) -> Quality {
        measure(Cursor::new(bytes), mime, Stored::default()).unwrap()
    }

    fn of_jpeg(picture: &RgbImage, quality: u8) -> Quality {
        of(&jpeg(picture, quality), "image/jpeg")
    }

    /// With the sharpest of the usual filters, whose enlargements are the hardest to tell.
    fn resized(picture: &RgbImage, width: u32, height: u32) -> RgbImage {
        image::imageops::resize(picture, width, height, FilterType::Lanczos3)
    }

    fn better(one: &Quality, other: &Quality) {
        assert_eq!(one.compare(other), Ordering::Greater, "{one:?} {other:?}");
        assert_eq!(other.compare(one), Ordering::Less, "{one:?} {other:?}");
    }

    #[test]
    fn a_large_photo_is_better_than_its_copy_of_2048_pixels() {
        let large = photo(4096, 512);
        let (one, copy) = (of_jpeg(&large, 92), of_jpeg(&resized(&large, 2048, 256), 92));
        assert_eq!((one.real_edge, copy.real_edge), (24, 22));
        assert!(!one.enlarged && !copy.enlarged);
        better(&one, &copy);
    }

    #[test]
    fn a_recompressed_picture_is_worse() {
        let picture = photo(1024, 512);
        let first = jpeg(&picture, 92);
        let again = image::load_from_memory(&first).unwrap().into_rgb8();
        let (one, worse) = (of(&first, "image/jpeg"), of_jpeg(&again, 35));
        assert_eq!(one.real_edge, worse.real_edge);
        assert!(one.coarse < worse.coarse, "{one:?} {worse:?}");
        better(&one, &worse);
    }

    #[test]
    fn a_blurred_picture_is_worse() {
        let picture = photo(1024, 512);
        let blurred = image::imageops::blur(&picture, 2.0);
        better(&of_jpeg(&picture, 92), &of_jpeg(&blurred, 92));
    }

    #[test]
    fn an_enlarged_picture_is_worse_than_its_original() {
        let picture = photo(1024, 512);
        let original = of_jpeg(&picture, 92);
        // 2100 is barely above 2048, where two sizes without detail stand next to each other.
        for (width, height) in [(2048, 1024), (2100, 1050)] {
            let enlarged = of_jpeg(&resized(&picture, width, height), 92);
            assert!(enlarged.enlarged, "{width}: {enlarged:?}");
            assert_eq!(enlarged.real_edge, original.real_edge, "{width}");
            better(&original, &enlarged);
        }
        let above = of_jpeg(&photo(1040, 260), 92);
        assert!(!above.enlarged && above.real_edge == 20, "{above:?}");
        let uneven = of_jpeg(&photo(3000, 500), 92);
        assert!(!uneven.enlarged, "{uneven:?}");
        assert_eq!(uneven.real_edge, 23);
    }

    #[test]
    fn a_picture_and_itself_are_of_like_quality() {
        let bytes = jpeg(&photo(600, 400), 80);
        let (one, two) = (of(&bytes, "image/jpeg"), of(&bytes, "image/jpeg"));
        assert_eq!(one.compare(&two), Ordering::Equal);
        assert_eq!(one, two);
        let kept = serde_json::to_string(&one).unwrap();
        assert_eq!(serde_json::from_str::<Quality>(&kept).unwrap(), one);
    }

    #[test]
    fn like_quality_is_the_same_both_ways_round() {
        let mut all = Vec::new();
        for real_edge in [16, 18] {
            for enlarged in [false, true] {
                for coarse in [0, 4] {
                    for lost in [0, 3] {
                        all.push(Quality {
                            real_edge,
                            enlarged,
                            coarse,
                            lost,
                        });
                    }
                }
            }
        }
        for one in &all {
            for other in &all {
                assert_eq!(one.compare(other), other.compare(one).reverse());
                assert_eq!(one.compare(other) == Ordering::Equal, one == other);
            }
        }
    }

    #[test]
    fn an_original_that_cannot_be_decoded_gives_an_error_and_no_number() {
        let mut cut = jpeg(&photo(64, 64), 80);
        cut.truncate(100);
        for bytes in [&b"not a picture"[..], &cut] {
            assert!(matches!(
                measure(Cursor::new(bytes), "image/jpeg", Stored::default()),
                Err(ThumbError::Decode(_))
            ));
        }
        assert!(matches!(
            measure(Cursor::new(&b"II*"[..]), "image/tiff", Stored::default()),
            Err(ThumbError::Unsupported(_))
        ));
    }

    #[test]
    fn the_compression_table_is_read_from_the_file_and_not_from_the_decoded_picture() {
        let coarse = jpeg(&photo(256, 256), 35);
        let mut same_pixels = Cursor::new(Vec::new());
        image::load_from_memory(&coarse)
            .unwrap()
            .write_to(&mut same_pixels, ImageFormat::Png)
            .unwrap();
        assert_eq!(of(&coarse, "image/jpeg").coarse, 4);
        assert_eq!(of(same_pixels.get_ref(), "image/png").coarse, 0);

        let segment = |marker: u8, body: &[u8]| {
            let mut out = vec![0xff, marker];
            out.extend_from_slice(&(body.len() as u16 + 2).to_be_bytes());
            out.extend_from_slice(body);
            out
        };
        let table = |head: u8, value: u8| [vec![head], vec![value; 64]].concat();
        let mut wide = vec![0x10];
        wide.extend((0..64).flat_map(|_| 300u16.to_be_bytes()));
        // A preview's table inside APP1, then another table's id before the one asked for.
        let file = [
            vec![0xff, 0xd8],
            segment(0xe1, &segment(0xdb, &table(0, 99))),
            segment(0xdb, &[table(1, 7), wide].concat()),
            segment(0xdb, &table(0, 5)),
        ]
        .concat();
        let found = |bytes: &[u8]| luminance_table(&mut Cursor::new(bytes)).unwrap();
        assert_eq!(found(&file), Some([300; 64]));
        assert_eq!(found(&file[..40]), None);
        assert_eq!(found(&[0xff, 0xd8, 0xff, 0xda]), None);
    }
}

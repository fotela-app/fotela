//! A picture in 256 bits: whether each point of it is brighter than its left neighbour. Resized,
//! recompressed, brighter and darker copies have nearly the same bits.

use image::RgbImage;

/// Fewest neighbours that must differ for a picture to have a fingerprint at all.
pub const MIN_STEPS: usize = 64;
/// How far two neighbouring cells must differ to count as a step, in cell units (2 grey levels).
pub const STEP: u64 = 32;
/// Most bits that may differ for two pictures to be the same one.
pub const MAX_DISTANCE: u32 = 20;

/// Columns of the grid the picture is shrunk to.
const COLUMNS: usize = 17;
/// Rows of the grid the picture is shrunk to.
const ROWS: usize = 16;
/// Neighbours compared in each row: one fewer than the columns.
const PAIRS_PER_ROW: usize = COLUMNS - 1;

/// Grey values of the cells, `grid[row][column]`, each with 4 binary places.
type Grid = [[u64; COLUMNS]; ROWS];

/// The bits are kept on disk: how they are made must not change under one [`super::VERSION`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Fingerprint([u8; 32]);

impl Fingerprint {
    pub fn from_bytes(bytes: [u8; 32]) -> Fingerprint {
        Fingerprint(bytes)
    }

    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    /// How many of the 256 bits differ.
    pub fn distance(&self, other: &Fingerprint) -> u32 {
        self.0.iter().zip(other.0.iter()).map(|(a, b)| (a ^ b).count_ones()).sum()
    }
}

/// The fingerprint of a picture, and that of the picture mirrored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fingerprints {
    pub plain: Fingerprint,
    pub mirrored: Fingerprint,
}

impl Fingerprints {
    /// Whether the two pictures are the same one, or the one mirrored.
    pub fn same_picture(&self, other: &Fingerprints) -> bool {
        self.plain.distance(&other.plain) <= MAX_DISTANCE || self.plain.distance(&other.mirrored) <= MAX_DISTANCE
    }
}

/// The fingerprints of a thumbnail; none of a flat picture, whose bits say nothing.
pub fn fingerprints(tile: &RgbImage) -> Option<Fingerprints> {
    if tile.width() == 0 || tile.height() == 0 {
        return None;
    }
    let plain = cells(tile);
    if steps(&plain) < MIN_STEPS {
        return None;
    }
    let mut mirrored = plain;
    for row in mirrored.iter_mut() {
        row.reverse();
    }
    Some(Fingerprints {
        plain: bits(&plain),
        mirrored: bits(&mirrored),
    })
}

/// The grey values of the picture, averaged over a grid of cells.
fn cells(tile: &RgbImage) -> Grid {
    let (width, height) = (tile.width() as usize, tile.height() as usize);
    let grey: Vec<u64> = tile
        .pixels()
        .map(|pixel| {
            let [r, g, b] = pixel.0;
            let (r, g, b) = (u64::from(r), u64::from(g), u64::from(b));
            (299 * r + 587 * g + 114 * b + 500) / 1000
        })
        .collect();
    let mut grid = [[0u64; COLUMNS]; ROWS];
    for (y, row) in grid.iter_mut().enumerate() {
        let (top, bottom) = span(y, height, ROWS);
        for (x, cell) in row.iter_mut().enumerate() {
            let (left, right) = span(x, width, COLUMNS);
            let mut sum = 0u64;
            let mut count = 0u64;
            for yy in top..bottom {
                for xx in left..right {
                    sum += grey[yy * width + xx];
                    count += 1;
                }
            }
            *cell = sum * 16 / count;
        }
    }
    grid
}

/// The pixels from `start` up to `end` (not included) of cell `index` out of `parts` across
/// `length` pixels. Never empty, and never past the end, for a length of one or more.
fn span(index: usize, length: usize, parts: usize) -> (usize, usize) {
    let start = index * length / parts;
    let end = ((index + 1) * length / parts).max(start + 1);
    (start, end)
}

/// How many horizontal neighbours differ by [`STEP`] or more.
fn steps(grid: &Grid) -> usize {
    grid.iter()
        .flat_map(|row| row.windows(2))
        .filter(|pair| pair[0].abs_diff(pair[1]) >= STEP)
        .count()
}

/// One bit per neighbour pair: set when the cell to the right is the brighter.
fn bits(grid: &Grid) -> Fingerprint {
    let mut bytes = [0u8; 32];
    for (y, row) in grid.iter().enumerate() {
        for x in 0..PAIRS_PER_ROW {
            if row[x + 1] > row[x] {
                let i = y * PAIRS_PER_ROW + x;
                bytes[i / 8] |= 1 << (7 - i % 8);
            }
        }
    }
    Fingerprint(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::codecs::jpeg::JpegEncoder;
    use image::imageops::{self, FilterType};
    use image::{Rgb, RgbImage};

    /// A few soft overlapping shapes drawn from a formula: the same seed always gives the same
    /// picture.
    fn scene(seed: u64, w: u32, h: u32) -> RgbImage {
        let mut state = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        let mut next = move || {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (state >> 33) as f64 / (1u64 << 31) as f64
        };
        let blobs: Vec<(f64, f64, f64, [f64; 3])> = (0..6)
            .map(|_| {
                let cx = next() * w as f64;
                let cy = next() * h as f64;
                let radius = 0.15 * w as f64 + next() * 0.3 * w as f64;
                let colour = [next() * 255.0, next() * 255.0, next() * 255.0];
                (cx, cy, radius, colour)
            })
            .collect();
        RgbImage::from_fn(w, h, |x, y| {
            let mut c = [40.0f64; 3];
            for (cx, cy, radius, colour) in &blobs {
                let d2 = ((x as f64 - cx).powi(2) + (y as f64 - cy).powi(2)) / (radius * radius);
                let k = (-d2).exp();
                for (v, col) in c.iter_mut().zip(colour) {
                    *v += k * col;
                }
            }
            Rgb(c.map(|v| v.min(255.0) as u8))
        })
    }

    fn recompress(picture: &RgbImage, quality: u8) -> RgbImage {
        let mut bytes = Vec::new();
        picture
            .write_with_encoder(JpegEncoder::new_with_quality(&mut bytes, quality))
            .unwrap();
        image::load_from_memory(&bytes).unwrap().to_rgb8()
    }

    #[test]
    fn a_smaller_recompressed_picture_has_nearly_the_same_fingerprint() {
        let original = scene(7, 240, 180);
        let smaller = imageops::resize(&original, 120, 90, FilterType::Triangle);
        let smaller = recompress(&smaller, 60);
        let a = fingerprints(&original).unwrap();
        let b = fingerprints(&smaller).unwrap();
        let distance = a.plain.distance(&b.plain);
        assert!(distance <= MAX_DISTANCE, "half size and quality 60 differ in {distance} bits");
        assert!(a.same_picture(&b));
    }

    #[test]
    fn a_mirrored_picture_matches_the_mirrored_fingerprint() {
        let original = scene(11, 240, 180);
        let mirror = imageops::flip_horizontal(&original);
        let a = fingerprints(&original).unwrap();
        let b = fingerprints(&mirror).unwrap();
        let to_mirrored = b.plain.distance(&a.mirrored);
        let to_plain = b.plain.distance(&a.plain);
        assert!(
            to_mirrored <= MAX_DISTANCE,
            "the mirror differs from the mirrored fingerprint in {to_mirrored} bits"
        );
        assert!(
            to_plain > MAX_DISTANCE,
            "the mirror is as close to the plain fingerprint as {to_plain} bits"
        );
        assert!(a.same_picture(&b));
    }

    #[test]
    fn a_flat_picture_has_no_fingerprint() {
        let grey = RgbImage::from_pixel(64, 64, Rgb([120, 120, 120]));
        assert_eq!(fingerprints(&grey), None);
        let mut white = RgbImage::from_pixel(64, 64, Rgb([255, 255, 255]));
        for y in 0..64 {
            white.put_pixel(32, y, Rgb([0, 0, 0]));
        }
        assert_eq!(fingerprints(&white), None);
    }

    /// A picture of 17 by 16 cells of 2 by 2 pixels, each of one grey.
    fn cell_picture(grey: impl Fn(u32, u32) -> u8) -> RgbImage {
        RgbImage::from_fn(34, 32, |x, y| {
            let v = grey(x / 2, y / 2);
            Rgb([v, v, v])
        })
    }

    #[test]
    fn a_step_is_two_grey_levels_and_a_picture_with_fewer_than_sixty_four_is_flat() {
        let faint = cell_picture(|x, _| 100 + (x % 2) as u8);
        assert_eq!(fingerprints(&faint), None);
        // Four steps of exactly two levels in each row: 64 in all.
        let enough = cell_picture(|x, _| 100 + 2 * (x.min(4) % 2) as u8);
        assert!(fingerprints(&enough).is_some());
        // The first row has one step fewer: 63.
        let one_short = cell_picture(|x, y| {
            let x = if y == 0 { x.max(1) } else { x };
            100 + 2 * (x.min(4) % 2) as u8
        });
        assert_eq!(fingerprints(&one_short), None);
    }

    #[test]
    fn pictures_differing_in_twenty_bits_are_the_same_one_and_in_twenty_one_are_not() {
        let with_set = |count: usize| {
            let mut bytes = [0u8; 32];
            for i in 0..count {
                bytes[i / 8] |= 1 << (i % 8);
            }
            Fingerprint::from_bytes(bytes)
        };
        let far = with_set(256);
        let none = Fingerprints {
            plain: with_set(0),
            mirrored: far,
        };
        for (count, same) in [(20, true), (21, false)] {
            let plain = Fingerprints {
                plain: with_set(count),
                mirrored: far,
            };
            let mirrored = Fingerprints {
                plain: far,
                mirrored: with_set(count),
            };
            assert_eq!(none.plain.distance(&plain.plain), count as u32);
            assert_eq!(none.same_picture(&plain), same);
            assert_eq!(none.same_picture(&mirrored), same);
        }
    }

    #[test]
    fn two_different_pictures_are_not_the_same_one() {
        let a = fingerprints(&scene(1, 240, 180)).unwrap();
        let b = fingerprints(&scene(2, 240, 180)).unwrap();
        assert!(!a.same_picture(&b));
        assert!(a.plain.distance(&b.plain) > MAX_DISTANCE);
    }

    #[test]
    fn the_bits_of_a_known_picture_never_change() {
        // Integers only, so the expected bytes below are the same on every platform and under
        // every version of the image crate. A change to these bytes makes what is on disk wrong
        // and needs another `super::super::VERSION`.
        let picture = |w, h| {
            RgbImage::from_fn(w, h, |x, y| {
                Rgb([
                    ((x * x * 7 + y * 3) % 256) as u8,
                    ((x * 5 + y * y) % 256) as u8,
                    ((x * y * 13 + 7) % 256) as u8,
                ])
            })
        };
        // 34 by 32 falls into cells of 2 by 2 pixels.
        let plain: [u8; 32] = [
            0xed, 0x9b, 0xdd, 0xbb, 0xdd, 0xbb, 0xd9, 0xb7, 0xd9, 0xb6, 0xda, 0xb2, 0xd8, 0x42, 0xca, 0xf7, 0xda, 0x76, 0xda,
            0x74, 0xd8, 0xc6, 0xca, 0x6e, 0xcc, 0x68, 0xc6, 0x2e, 0xae, 0x6e, 0xa8, 0xe6,
        ];
        let mirrored: [u8; 32] = [
            0x26, 0x48, 0x22, 0x44, 0x22, 0x44, 0x12, 0x64, 0x92, 0x24, 0xb2, 0xa4, 0xbd, 0xe4, 0x10, 0xac, 0x91, 0xa4, 0xd1,
            0xa4, 0x9c, 0xe4, 0x89, 0x8c, 0xe9, 0xcc, 0x8b, 0x9c, 0x89, 0x8a, 0x98, 0xe8,
        ];
        let found = fingerprints(&picture(34, 32)).unwrap();
        assert_eq!(found.plain.as_bytes(), &plain);
        assert_eq!(found.mirrored.as_bytes(), &mirrored);
        // 40 by 27 does not: the cells differ in size, which pins where each one begins and ends.
        let uneven: [u8; 32] = [
            0xdb, 0x57, 0xeb, 0x6f, 0xfb, 0x4f, 0xfb, 0x6b, 0xe3, 0x5f, 0xe7, 0x5c, 0xf5, 0x5b, 0xe5, 0x8f, 0xf0, 0xdf, 0xd5,
            0xdf, 0xe4, 0xdf, 0xe4, 0xd2, 0xf5, 0x9b, 0xd1, 0xdb, 0xd8, 0xba, 0xdc, 0xa3,
        ];
        let found = fingerprints(&picture(40, 27)).unwrap();
        assert_eq!(found.plain.as_bytes(), &uneven);
    }

    #[test]
    fn a_picture_of_one_pixel_does_not_panic() {
        let one = RgbImage::from_pixel(1, 1, Rgb([3, 200, 9]));
        assert_eq!(fingerprints(&one), None);
        let empty = RgbImage::new(0, 0);
        assert_eq!(fingerprints(&empty), None);
    }
}

//! Laying one thumbnail over another: whether the two are one picture of which one was cropped, was
//! given borders or was slightly turned.

use image::imageops::{FilterType, grayscale, resize};
use image::{GrayImage, Luma, RgbImage};
use imageproc::binary_descriptors::brief::{TestPair, brief};
use imageproc::corners::corners_fast9;
use imageproc::distance_transform::Norm;
use imageproc::filter::gaussian_blur_f32;
use imageproc::geometric_transformations::{Border, Interpolation, Projection, warp_into};
use imageproc::morphology::erode;
use imageproc::point::Point;
use imageproc::suppress::suppress_non_maximum;

/// The most corners one picture keeps, over all its sizes.
pub const MAX_CORNERS: usize = 1000;
/// With fewer corners than this in either picture nothing is tried.
pub const MIN_CORNERS: usize = 12;
/// How much brighter or darker than a point the ring around it has to be for it to be a corner.
pub const FAST_THRESHOLD: u8 = 20;
/// Only the strongest corner within this many pixels of each other is taken.
pub const CORNER_SPACING: u32 = 1;
/// Each size the corners are looked for at is the one before divided by this.
pub const SIZE_STEP: f64 = 1.2;
/// No size has a long edge shorter than this.
pub const MIN_LONG_EDGE: u32 = 80;
/// How close to the edge no corner is taken, since its descriptor reaches that far.
pub const CORNER_MARGIN: u32 = 16;
/// A match is kept when its distance is less than this share of the next best one's.
pub const RATIO: f64 = 0.8;
/// With fewer kept matches than this nothing is fitted.
pub const MIN_KEPT: usize = 8;
/// How many pairs of matches are tried as the turn, size and shift.
pub const TRIES: usize = 500;
/// How many pixels from its partner a match may land and still agree.
pub const REACH: f64 = 3.0;
/// How many matches have to agree.
pub const MIN_AGREE: usize = 15;
/// The smallest size one picture may have within the other.
pub const MIN_SIZE: f64 = 0.2;
/// The largest size one picture may have within the other.
pub const MAX_SIZE: f64 = 5.0;
/// How far the overlap is shrunk at its edge, and how near the other picture's edge a pixel counts
/// as neither inside nor outside it.
pub const SHRINK: u8 = 2;
/// The share of either picture the overlap has to cover.
pub const MIN_OVERLAP: f64 = 0.2;
/// The sigma both pictures are blurred with before they are compared.
pub const BLUR: f32 = 1.5;
/// The correlation over the overlap under which two pictures are not one.
pub const MIN_MATCH: f32 = 0.98;
/// A picture with a smaller share than this outside the overlap has nothing outside it.
pub const MIN_OUTSIDE: f64 = 0.03;
/// Grey values outside the overlap that spread by less than this are a border.
pub const PLAIN_SPREAD: f64 = 6.0;

/// The bits of one descriptor.
const BITS: usize = 256;
/// The side of the square a descriptor compares points in.
const PATCH: u64 = 31;

/// A thumbnail made ready to be laid over others: in grey, with its corner points.
pub struct Prepared {
    grey: GrayImage,
    corners: Vec<Described>,
}

/// A corner in the coordinates of the full tile, and what the picture looks like around it.
struct Described {
    at: (f64, f64),
    bits: [u128; 2],
}

/// Which of two pictures shows the whole of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Whole {
    /// Neither is known to show more than the other.
    Neither,
    First,
    Second,
}

/// Two pictures that are one.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LinedUp {
    /// How well they agree where they overlap, at most 1.
    pub score: f32,
    pub whole: Whole,
}

/// A seeded generator (SplitMix64), so that every choice is the same each time.
struct Random(u64);

impl Random {
    fn below(&mut self, n: u64) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        (z ^ (z >> 31)) % n
    }
}

/// The points a descriptor compares, more of them near the middle of the square.
fn pattern() -> Vec<TestPair> {
    let mut random = Random(0x0b71ef);
    let mut coordinate = move || ((random.below(PATCH) + random.below(PATCH)) / 2) as u32;
    (0..BITS)
        .map(|_| TestPair {
            p0: Point::new(coordinate(), coordinate()),
            p1: Point::new(coordinate(), coordinate()),
        })
        .collect()
}

/// The strongest corners of one size, at most `most` of them.
fn strongest(picture: &GrayImage, most: usize) -> Vec<Point<u32>> {
    let (width, height) = picture.dimensions();
    let mut scores = GrayImage::new(width, height);
    for corner in corners_fast9(picture, FAST_THRESHOLD) {
        scores.put_pixel(corner.x, corner.y, Luma([corner.score as u8]));
    }
    let scores = suppress_non_maximum(&scores, CORNER_SPACING);
    let inside = |v: u32, length: u32| v >= CORNER_MARGIN && v < length - CORNER_MARGIN;
    let mut found: Vec<(u32, u32, u8)> = scores
        .enumerate_pixels()
        .filter(|(x, y, score)| score.0[0] > 0 && inside(*x, width) && inside(*y, height))
        .map(|(x, y, score)| (x, y, score.0[0]))
        .collect();
    // Stable, so equally strong ones stay in the order of the rows.
    found.sort_by_key(|&(_, _, score)| std::cmp::Reverse(score));
    found.into_iter().take(most).map(|(x, y, _)| Point::new(x, y)).collect()
}

pub fn prepare(tile: &RgbImage) -> Prepared {
    let grey = grayscale(tile);
    let (width, height) = grey.dimensions();

    let mut sizes = Vec::new();
    let mut divisor = 1.0;
    loop {
        let w = (f64::from(width) / divisor).round() as u32;
        let h = (f64::from(height) / divisor).round() as u32;
        if w.max(h) < MIN_LONG_EDGE || w.min(h) <= 2 * CORNER_MARGIN {
            break;
        }
        sizes.push((w, h));
        divisor *= SIZE_STEP;
    }
    let area: f64 = sizes.iter().map(|&(w, h)| f64::from(w) * f64::from(h)).sum();

    let pairs = pattern();
    let mut corners = Vec::new();
    for (w, h) in sizes {
        let shrunk;
        let picture = if (w, h) == (width, height) {
            &grey
        } else {
            shrunk = resize(&grey, w, h, FilterType::Triangle);
            &shrunk
        };
        let share = (MAX_CORNERS as f64 * f64::from(w) * f64::from(h) / area) as usize;
        let points = strongest(picture, share);
        // It refuses only corners nearer the edge than the margin, and there are none.
        let Ok((descriptors, _)) = brief(picture, &points, BITS, Some(&pairs)) else {
            continue;
        };
        let across = f64::from(width) / f64::from(w);
        let down = f64::from(height) / f64::from(h);
        corners.extend(points.iter().zip(descriptors).map(|(point, descriptor)| Described {
            at: (
                (f64::from(point.x) + 0.5) * across - 0.5,
                (f64::from(point.y) + 0.5) * down - 0.5,
            ),
            bits: [descriptor.bits[0], descriptor.bits[1]],
        }));
    }
    Prepared { grey, corners }
}

/// A point of the first picture and the point of the second that looks like it.
type Match = ((f64, f64), (f64, f64));

/// For each corner of `first` the nearest in `second`, kept when it is clearly the nearest.
fn matches(first: &[Described], second: &[Described]) -> Vec<Match> {
    let mut kept = Vec::new();
    for one in first {
        let (mut best, mut next, mut partner) = (u32::MAX, u32::MAX, None);
        for other in second {
            let distance = (one.bits[0] ^ other.bits[0]).count_ones() + (one.bits[1] ^ other.bits[1]).count_ones();
            if distance < best {
                (next, best, partner) = (best, distance, Some(other));
            } else if distance < next {
                next = distance;
            }
        }
        if let Some(other) = partner
            && f64::from(best) < RATIO * f64::from(next)
        {
            kept.push((one.at, other.at));
        }
    }
    kept
}

/// A turn, size and shift: (x, y) goes to (a x - b y + tx, b x + a y + ty).
#[derive(Clone, Copy)]
struct Similarity {
    a: f64,
    b: f64,
    tx: f64,
    ty: f64,
}

impl Similarity {
    fn apply(&self, (x, y): (f64, f64)) -> (f64, f64) {
        (self.a * x - self.b * y + self.tx, self.b * x + self.a * y + self.ty)
    }

    fn inverse(&self) -> Similarity {
        let square = self.a * self.a + self.b * self.b;
        let (a, b) = (self.a / square, -self.b / square);
        Similarity {
            a,
            b,
            tx: -(a * self.tx - b * self.ty),
            ty: -(b * self.tx + a * self.ty),
        }
    }

    fn size(&self) -> f64 {
        self.a.hypot(self.b)
    }

    fn agrees(&self, &(from, to): &Match) -> bool {
        let at = self.apply(from);
        (at.0 - to.0).hypot(at.1 - to.1) <= REACH
    }

    /// The one that brings the matches closest in the sense of least squares.
    fn closest(matches: &[Match]) -> Option<Similarity> {
        let n = matches.len() as f64;
        let mut mean = ((0.0, 0.0), (0.0, 0.0));
        for (from, to) in matches {
            mean.0 = (mean.0.0 + from.0 / n, mean.0.1 + from.1 / n);
            mean.1 = (mean.1.0 + to.0 / n, mean.1.1 + to.1 / n);
        }
        let (mut dot, mut cross, mut length) = (0.0, 0.0, 0.0);
        for (from, to) in matches {
            let (x, y) = (from.0 - mean.0.0, from.1 - mean.0.1);
            let (u, v) = (to.0 - mean.1.0, to.1 - mean.1.1);
            dot += x * u + y * v;
            cross += x * v - y * u;
            length += x * x + y * y;
        }
        if length < 1e-6 {
            return None;
        }
        let (a, b) = (dot / length, cross / length);
        Some(Similarity {
            a,
            b,
            tx: mean.1.0 - (a * mean.0.0 - b * mean.0.1),
            ty: mean.1.1 - (b * mean.0.0 + a * mean.0.1),
        })
    }
}

/// The similarity most matches agree with, refined over those.
fn fit(matches: &[Match]) -> Option<Similarity> {
    let mut random = Random(0x5eed);
    let mut best: Vec<Match> = Vec::new();
    for _ in 0..TRIES {
        let one = matches[random.below(matches.len() as u64) as usize];
        let other = matches[random.below(matches.len() as u64) as usize];
        let Some(tried) = Similarity::closest(&[one, other]) else {
            continue;
        };
        let agreeing: Vec<Match> = matches.iter().filter(|m| tried.agrees(m)).copied().collect();
        if agreeing.len() > best.len() {
            best = agreeing;
        }
    }
    if best.len() < MIN_AGREE {
        return None;
    }
    Similarity::closest(&best).filter(|found| (MIN_SIZE..=MAX_SIZE).contains(&found.size()))
}

/// Whether `at` lies on a picture of this size, or no further than `margin` from it.
fn on_picture((x, y): (f64, f64), (width, height): (u32, u32), margin: f64) -> bool {
    let low = -0.5 - margin;
    x >= low && y >= low && x <= f64::from(width) - 0.5 + margin && y <= f64::from(height) - 0.5 + margin
}

/// The correlation of two lists of grey values; 0 when either is flat.
fn correlation(values: &[(f64, f64)]) -> f64 {
    let n = values.len() as f64;
    let (one, other) = values.iter().fold((0.0, 0.0), |(a, b), v| (a + v.0 / n, b + v.1 / n));
    let (mut product, mut first, mut second) = (0.0, 0.0, 0.0);
    for (a, b) in values {
        product += (a - one) * (b - other);
        first += (a - one) * (a - one);
        second += (b - other) * (b - other);
    }
    let lengths = (first * second).sqrt();
    if lengths > 0.0 { product / lengths } else { 0.0 }
}

/// What a picture shows where the other one is not.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Outside {
    Nothing,
    Border,
    Picture,
}

/// `across` takes a point of `picture` to the other picture, which has the size `other`.
fn outside(picture: &GrayImage, across: &Similarity, other: (u32, u32)) -> Outside {
    let values: Vec<f64> = picture
        .enumerate_pixels()
        .filter(|&(x, y, _)| {
            let at = across.apply((f64::from(x), f64::from(y)));
            !on_picture(at, other, f64::from(SHRINK))
        })
        .map(|(_, _, pixel)| f64::from(pixel.0[0]))
        .collect();
    let n = values.len() as f64;
    if n < MIN_OUTSIDE * f64::from(picture.width()) * f64::from(picture.height()) {
        return Outside::Nothing;
    }
    let mean = values.iter().sum::<f64>() / n;
    let spread = (values.iter().map(|v| (v - mean) * (v - mean)).sum::<f64>() / n).sqrt();
    if spread < PLAIN_SPREAD {
        Outside::Border
    } else {
        Outside::Picture
    }
}

fn whole(first: Outside, second: Outside) -> Whole {
    use Outside::{Border, Nothing, Picture};
    match (first, second) {
        (Picture, Nothing | Border) | (Nothing, Border) => Whole::First,
        (Nothing | Border, Picture) | (Border, Nothing) => Whole::Second,
        _ => Whole::Neither,
    }
}

/// How `first` lies over `second`; none when they are not one picture.
pub fn line_up(first: &Prepared, second: &Prepared) -> Option<LinedUp> {
    if first.corners.len() < MIN_CORNERS || second.corners.len() < MIN_CORNERS {
        return None;
    }
    let kept = matches(&first.corners, &second.corners);
    if kept.len() < MIN_KEPT {
        return None;
    }
    let forth = fit(&kept)?;
    let back = forth.inverse();
    let (from, onto) = (first.grey.dimensions(), second.grey.dimensions());

    let matrix = [forth.a, -forth.b, forth.tx, forth.b, forth.a, forth.ty, 0.0, 0.0, 1.0];
    let projection = Projection::from_matrix(matrix.map(|v| v as f32))?;
    let mut warped = GrayImage::new(onto.0, onto.1);
    // The edge is repeated so that the blur brings no dark rim in; `covered` says where the picture is.
    warp_into(
        &first.grey,
        projection,
        Interpolation::Bilinear,
        Border::Replicate,
        &mut warped,
    );
    let covered = GrayImage::from_fn(onto.0, onto.1, |x, y| {
        let at = back.apply((f64::from(x), f64::from(y)));
        Luma([if on_picture(at, from, 0.0) { 255 } else { 0 }])
    });
    let overlap = erode(&covered, Norm::LInf, SHRINK);

    let area = overlap.pixels().filter(|p| p.0[0] > 0).count() as f64;
    let share_of = |(width, height): (u32, u32), area: f64| area / (f64::from(width) * f64::from(height));
    let taken_back = area / (forth.size() * forth.size());
    if share_of(onto, area) < MIN_OVERLAP || share_of(from, taken_back) < MIN_OVERLAP {
        return None;
    }

    let warped = gaussian_blur_f32(&warped, BLUR);
    let blurred = gaussian_blur_f32(&second.grey, BLUR);
    let values: Vec<(f64, f64)> = overlap
        .pixels()
        .zip(warped.pixels().zip(blurred.pixels()))
        .filter(|(inside, _)| inside.0[0] > 0)
        .map(|(_, (a, b))| (f64::from(a.0[0]), f64::from(b.0[0])))
        .collect();
    let score = correlation(&values).min(1.0) as f32;
    if score < MIN_MATCH {
        return None;
    }

    Some(LinedUp {
        score,
        whole: whole(outside(&first.grey, &forth, onto), outside(&second.grey, &back, from)),
    })
}

#[cfg(test)]
mod tests {
    use std::borrow::Cow;
    use std::io::Cursor;

    use image::codecs::jpeg::JpegEncoder;
    use image::imageops::{crop_imm, overlay};
    use image::{DynamicImage, ImageFormat, Rgb};

    use super::*;

    /// Some 60 rectangles and discs of varied grey over a gradient.
    fn scene(seed: u64, width: u32, height: u32) -> RgbImage {
        let mut random = Random(seed);
        let mut picture = RgbImage::from_fn(width, height, |x, y| {
            let grey = (60 + 70 * x / width + 60 * y / height) as u8;
            Rgb([grey, grey, grey])
        });
        for shape in 0..60 {
            let grey = random.below(256) as u8;
            let w = 40 + random.below(u64::from(width) / 6) as u32;
            let h = 40 + random.below(u64::from(height) / 5) as u32;
            let left = random.below(u64::from(width - w)) as u32;
            let top = random.below(u64::from(height - h)) as u32;
            for y in 0..h {
                for x in 0..w {
                    let (dx, dy) = (f64::from(2 * x) / f64::from(w) - 1.0, f64::from(2 * y) / f64::from(h) - 1.0);
                    if shape % 3 != 0 || dx * dx + dy * dy <= 1.0 {
                        picture.put_pixel(left + x, top + y, Rgb([grey, grey, grey]));
                    }
                }
            }
        }
        picture
    }

    /// The picture as its thumbnail shows it, after a round of JPEG.
    fn tile(picture: &RgbImage) -> Prepared {
        let mut jpeg = Vec::new();
        JpegEncoder::new_with_quality(&mut jpeg, 80).encode_image(picture).unwrap();
        let decoded = image::load(Cursor::new(jpeg), ImageFormat::Jpeg).unwrap();
        let decoded = DynamicImage::ImageRgb8(decoded.into_rgb8());
        prepare(&crate::thumb::shown(Cow::Owned(decoded), None, 256))
    }

    fn cut(picture: &RgbImage, left: u32, top: u32, width: u32, height: u32) -> RgbImage {
        crop_imm(picture, left, top, width, height).to_image()
    }

    fn whole_both_ways(original: &Prepared, copy: &Prepared) -> (Whole, Whole) {
        let one = line_up(original, copy).expect("the original over its copy");
        let other = line_up(copy, original).expect("the copy over its original");
        (one.whole, other.whole)
    }

    #[test]
    fn a_cropped_picture_lines_up() {
        let source = scene(1, 1200, 900);
        let cropped = cut(&source, 120, 90, 960, 720);
        assert_eq!(
            whole_both_ways(&tile(&source), &tile(&cropped)),
            (Whole::First, Whole::Second)
        );
    }

    #[test]
    fn a_picture_with_borders_lines_up() {
        let source = scene(2, 1200, 900);
        let mut bordered = RgbImage::from_pixel(1200, 1116, Rgb([255, 255, 255]));
        overlay(&mut bordered, &source, 0, 108);
        assert_eq!(
            whole_both_ways(&tile(&source), &tile(&bordered)),
            (Whole::First, Whole::Second)
        );
    }

    #[test]
    fn a_picture_turned_by_five_degrees_lines_up() {
        // Both are cut from the middle of a larger scene, so the turned one has no empty corners.
        let source = scene(3, 1500, 1200);
        let (sin, cos) = 5.0_f32.to_radians().sin_cos();
        let about_middle = Projection::translate(750.0, 600.0)
            * Projection::from_matrix([cos, -sin, 0.0, sin, cos, 0.0, 0.0, 0.0, 1.0]).unwrap();
        let mut turned = RgbImage::new(1500, 1200);
        warp_into(
            &source,
            about_middle * Projection::translate(-750.0, -600.0),
            Interpolation::Bilinear,
            Border::Replicate,
            &mut turned,
        );
        let straight = tile(&cut(&source, 150, 150, 1200, 900));
        let turned = tile(&cut(&turned, 150, 150, 1200, 900));
        assert!(line_up(&straight, &turned).is_some());
        assert!(line_up(&turned, &straight).is_some());
    }

    #[test]
    fn another_picture_does_not_line_up() {
        let pictures: Vec<Prepared> = (100..120).map(|seed| tile(&scene(seed, 1200, 900))).collect();
        for (index, pair) in pictures.windows(2).enumerate() {
            assert!(pair[0].corners.len() >= MIN_CORNERS, "picture {index} has corners to try");
            assert_eq!(line_up(&pair[0], &pair[1]), None, "pictures {index} and the next");
        }
    }

    #[test]
    fn a_flat_picture_lines_up_with_nothing() {
        let flat = tile(&RgbImage::from_pixel(1200, 900, Rgb([128, 128, 128])));
        let other = tile(&scene(4, 1200, 900));
        assert_eq!(line_up(&flat, &flat), None);
        assert_eq!(line_up(&flat, &other), None);
        assert_eq!(line_up(&other, &flat), None);
        let sliver = prepare(&RgbImage::new(256, 3));
        assert_eq!(line_up(&sliver, &other), None);
    }

    #[test]
    fn lining_up_gives_the_same_answer_each_time() {
        let source = scene(5, 1200, 900);
        let cropped = cut(&source, 60, 0, 1080, 900);
        let once = line_up(&tile(&source), &tile(&cropped));
        assert!(once.is_some());
        assert_eq!(line_up(&tile(&source), &tile(&cropped)), once);
    }
}

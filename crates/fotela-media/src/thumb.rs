//! Thumbnails: decode a still image and write a smaller JPEG.
//!
//! JPEG, PNG, GIF and WebP are decoded here, by permissively licensed
//! pure-Rust decoders. HEIC goes to an external program, if a working one
//! is installed (see [`crate::heif`]). DNG goes to the `fotela-raw` helper
//! program (see [`crate::raw`]). Video needs ffmpeg (plan D9) and reports
//! [`ThumbError::Unsupported`] for now.

use crate::source::Source;
use image::metadata::Orientation;
use image::{DynamicImage, ImageDecoder, ImageEncoder, ImageFormat, ImageReader, Limits, RgbImage};
use std::borrow::Cow;
use std::io::{BufRead, Seek};

/// Bumped whenever the same original would produce different thumbnail
/// bytes. Callers put it into cache keys and URLs.
pub const THUMB_VERSION: u32 = 3;

/// The longer edge of the thumbnail for a grid of tiles.
pub const TILE_EDGE: u32 = 256;
/// The longer edge of the preview, for looking at one photo. Faces are found and search vectors
/// made on pictures of this size too.
pub const PREVIEW_EDGE: u32 = 1440;

/// Refuse to decode anything that needs more memory than this. A 100
/// megapixel scan is about 300 MiB of RGB.
pub(crate) const MAX_DECODE_BYTES: u64 = 1 << 30;
pub(crate) const MAX_DIMENSION: u32 = 40_000;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ThumbError {
    #[error("no thumbnail support for {0} yet")]
    Unsupported(String),
    #[error("cannot decode: {0}")]
    Decode(String),
    /// The program that decodes HEIC or DNG was not there, was ended or took too long, or there was
    /// no room for its files: the picture may be good. (A video's failures are all `Decode`.)
    #[error("cannot decode: {0}")]
    Decoder(String),
}

fn format_of(mime: &str) -> Option<ImageFormat> {
    match mime {
        "image/jpeg" => Some(ImageFormat::Jpeg),
        "image/png" => Some(ImageFormat::Png),
        "image/gif" => Some(ImageFormat::Gif),
        "image/webp" => Some(ImageFormat::WebP),
        _ => None,
    }
}

const HEIC: &str = "image/heic";
const DNG: &str = "image/x-adobe-dng";

/// Whether [`thumbnail`] can read this type at all. For HEIC the answer
/// depends on what is installed, and finding out runs the candidates once.
/// The same goes for DNG and the RAW helper, and for video and the video
/// decoder.
pub fn can_thumbnail(mime: &str) -> bool {
    format_of(mime).is_some()
        || (mime == HEIC && crate::heif::heif_decoder().is_some())
        || (mime == DNG && crate::raw::raw_helper().is_some())
        || (mime.starts_with("video/") && crate::video::video_decoder().is_some())
}

/// Whether a full-size JPEG copy can be made of this type: only HEIC and DNG, and only
/// with the decoder or helper that reads them.
pub fn can_copy(mime: &str) -> bool {
    (mime == HEIC && crate::heif::heif_decoder().is_some()) || (mime == DNG && crate::raw::raw_helper().is_some())
}

/// What the index knows about a picture, as read from the file at import.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Stored {
    /// EXIF orientation, 1 to 8.
    pub orientation: Option<u32>,
    /// Pixel size as stored, before any rotation.
    pub size: Option<(u32, u32)>,
    /// Length of a video in milliseconds, as recorded at import. Decides
    /// which frame a video's thumbnail is taken from.
    pub duration_ms: Option<u64>,
}

/// A JPEG whose longer edge is at most `max_edge` pixels, upright.
///
/// The decoders built in here never apply the EXIF orientation themselves,
/// and neither does the RAW helper, so for them `stored.orientation` is
/// applied exactly once, after scaling. HEIC is
/// different: the file says how to turn the picture in its own structure,
/// the external decoder obeys that, and the EXIF value (which iPhones write
/// as well) must not be applied on top. An image smaller than `max_edge` is
/// not enlarged. Of an animation, the first frame is used. A video is a
/// frame taken by the video decoder, already upright: neither the sidecar's
/// orientation nor anything else turns it again.
pub fn thumbnail<R: Source>(reader: R, mime: &str, stored: Stored, max_edge: u32) -> Result<Thumbnail, ThumbError> {
    let (picture, orientation, provisional) = decode_any(reader, mime, stored, max_edge)?;
    Ok(Thumbnail {
        jpeg: finish(picture, orientation, max_edge)?,
        provisional,
    })
}

/// The pixels [`thumbnail`] encodes, before they are encoded: the picture
/// decoded the same way, upright, its longer edge at most `max_edge`, on
/// white where it was transparent. For looking for faces.
pub fn upright<R: Source>(reader: R, mime: &str, stored: Stored, max_edge: u32) -> Result<RgbImage, ThumbError> {
    let (picture, orientation, _) = decode_any(reader, mime, stored, max_edge)?;
    Ok(shown(Cow::Owned(picture.image), orientation, max_edge))
}

/// Decode with the decoder for `mime`, and say which EXIF orientation is
/// still to be applied (see [`thumbnail`]) and whether the result is
/// provisional.
/// Whether a file of this type is developed by the RAW helper, which hands
/// the picture over at the size asked for: decoding one at full size costs a
/// full-size development, and on macOS memory that grows with each.
pub fn developed_at_size(mime: &str) -> bool {
    mime == DNG
}

/// `max_edge` is the size the picture is wanted at: a DNG is developed at it
/// already (the same pixels as scaling it here), the other decoders give the
/// full picture.
pub(crate) fn decode_any<R: Source>(
    reader: R,
    mime: &str,
    stored: Stored,
    max_edge: u32,
) -> Result<(Picture, Option<u32>, bool), ThumbError> {
    Ok(if mime.starts_with("video/") {
        (crate::video::frame(reader, stored.duration_ms)?, None, false)
    } else if mime == HEIC {
        let (picture, provisional) = crate::heif::decode(reader, stored.size)?;
        (picture, None, provisional)
    } else if mime == DNG {
        // The developed picture is the default crop, smaller than the sensor
        // size the index records, so sizes are not compared.
        (crate::raw::develop(reader, max_edge)?, stored.orientation, false)
    } else {
        (decode_built_in(reader, mime)?, stored.orientation, false)
    })
}

/// Width ÷ height of the picture once shown upright, rounded to 4 decimal
/// places, or `None` when the stored size is not known (either side missing
/// or 0).
///
/// `size` is the stored size, not turned. It follows the dispatch of
/// [`thumbnail`]: a video is turned by its `rotation` (90 or 270 swap the
/// sides) and never by `orientation`; every other type is turned by
/// `orientation` (5 to 8 swap the sides) and never by `rotation`. HEIC is
/// turned by its decoder from the file's own structure, which on every file
/// checked agreed with the EXIF orientation.
pub fn shown_aspect(mime: &str, size: Option<(u32, u32)>, orientation: Option<u32>, rotation: Option<u32>) -> Option<f64> {
    let (width, height) = size?;
    if width == 0 || height == 0 {
        return None;
    }
    let swapped = if mime.starts_with("video/") {
        matches!(rotation, Some(90 | 270))
    } else {
        matches!(orientation, Some(5..=8))
    };
    let (width, height) = if swapped { (height, width) } else { (width, height) };
    let aspect = f64::from(width) / f64::from(height);
    Some((aspect * 10000.0).round() / 10000.0)
}

/// What [`thumbnail`] makes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Thumbnail {
    /// The JPEG.
    pub jpeg: Vec<u8>,
    /// Made by a decoder that cannot hand over a colour profile, while
    /// the picture may have one. Show it, but do not keep it: a better
    /// one can be made once a decoder that can is present.
    pub provisional: bool,
}

/// Decoded pixels and the ICC profile that says what their values mean,
/// when the file had one that describes RGB data.
pub(crate) struct Picture {
    pub(crate) image: DynamicImage,
    pub(crate) profile: Option<Vec<u8>>,
}

/// Scale, turn, flatten and encode: everything after decoding.
pub(crate) fn finish(picture: Picture, orientation: Option<u32>, max_edge: u32) -> Result<Vec<u8>, ThumbError> {
    let Picture { image, profile } = picture;
    encode(&shown(Cow::Owned(image), orientation, max_edge), profile, max_edge)
}

/// The JPEG of a picture [`shown`] at `max_edge`.
pub(crate) fn encode(rgb: &RgbImage, profile: Option<Vec<u8>>, max_edge: u32) -> Result<Vec<u8>, ThumbError> {
    let mut out = Vec::new();
    let quality = if max_edge.max(1) <= 512 { 78 } else { 85 };
    let mut encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, quality);
    if let Some(profile) = profile {
        // A profile that cannot be attached is left out; the thumbnail is still made.
        let _ = encoder.set_icc_profile(profile);
    }
    encoder.encode_image(rgb).map_err(|e| ThumbError::Decode(e.to_string()))?;
    Ok(out)
}

/// Scale to `max_edge`, turn by `orientation`, flatten: the picture as shown.
pub(crate) fn shown(image: Cow<DynamicImage>, orientation: Option<u32>, max_edge: u32) -> RgbImage {
    let max_edge = max_edge.max(1);
    let mut small = if image.width().max(image.height()) > max_edge {
        image.thumbnail(max_edge, max_edge)
    } else {
        image.into_owned()
    };
    if let Some(o) = orientation
        .and_then(|o| u8::try_from(o).ok())
        .and_then(Orientation::from_exif)
    {
        small.apply_orientation(o);
    }
    flatten(small)
}

/// Decode `reader` as `format` within `limits`, keeping the profile.
pub(crate) fn decode_picture<R: BufRead + Seek>(reader: R, format: ImageFormat, limits: Limits) -> image::ImageResult<Picture> {
    let mut reader = ImageReader::with_format(reader, format);
    reader.limits(limits.clone());
    let mut decoder = reader.into_decoder()?;
    // What `ImageReader::decode` does and `into_decoder` does not.
    let mut limits = limits;
    limits.reserve(decoder.total_bytes())?;
    decoder.set_limits(limits)?;
    let profile = decoder.icc_profile().ok().flatten().filter(|p| crate::icc::is_rgb_profile(p));
    let image = DynamicImage::from_decoder(decoder)?;
    Ok(Picture { image, profile })
}

fn decode_built_in<R: BufRead + Seek>(reader: R, mime: &str) -> Result<Picture, ThumbError> {
    let format = format_of(mime).ok_or_else(|| ThumbError::Unsupported(mime.to_owned()))?;
    // A decoder that panics on a damaged file must not take the server down.
    let decoded = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let mut limits = Limits::default();
        limits.max_image_width = Some(MAX_DIMENSION);
        limits.max_image_height = Some(MAX_DIMENSION);
        limits.max_alloc = Some(MAX_DECODE_BYTES);
        decode_picture(reader, format, limits)
    }));
    match decoded {
        Ok(Ok(picture)) => Ok(picture),
        Ok(Err(e)) => Err(ThumbError::Decode(e.to_string())),
        Err(_) => Err(ThumbError::Decode("the decoder panicked".into())),
    }
}

/// JPEG has no transparency: put the image on white.
fn flatten(image: DynamicImage) -> RgbImage {
    if !image.color().has_alpha() {
        return image.into_rgb8();
    }
    let rgba = image.into_rgba8();
    let mut rgb = RgbImage::new(rgba.width(), rgba.height());
    for (dst, src) in rgb.pixels_mut().zip(rgba.pixels()) {
        let alpha = u32::from(src[3]);
        for c in 0..3 {
            dst[c] = ((u32::from(src[c]) * alpha + 255 * (255 - alpha) + 127) / 255) as u8;
        }
    }
    rgb
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgb, Rgba, RgbaImage};
    use std::io::Cursor;

    fn encode(image: &DynamicImage, format: ImageFormat) -> Vec<u8> {
        let mut out = Cursor::new(Vec::new());
        image.write_to(&mut out, format).unwrap();
        out.into_inner()
    }

    fn turned(orientation: u32) -> Stored {
        Stored {
            orientation: Some(orientation),
            size: None,
            duration_ms: None,
        }
    }

    fn decode(jpeg: &[u8]) -> RgbImage {
        image::load_from_memory_with_format(jpeg, ImageFormat::Jpeg)
            .unwrap()
            .into_rgb8()
    }

    /// 400 x 200, left half red and right half blue.
    fn two_halves() -> DynamicImage {
        DynamicImage::ImageRgb8(RgbImage::from_fn(400, 200, |x, _| {
            if x < 200 { Rgb([230, 20, 20]) } else { Rgb([20, 20, 230]) }
        }))
    }

    fn is_red(p: &Rgb<u8>) -> bool {
        p[0] > 150 && p[2] < 100
    }
    fn is_blue(p: &Rgb<u8>) -> bool {
        p[2] > 150 && p[0] < 100
    }

    #[test]
    fn scales_to_the_longer_edge_and_keeps_the_shape() {
        for (format, mime) in [
            (ImageFormat::Jpeg, "image/jpeg"),
            (ImageFormat::Png, "image/png"),
            (ImageFormat::Gif, "image/gif"),
            (ImageFormat::WebP, "image/webp"),
        ] {
            let bytes = encode(&two_halves(), format);
            let thumb = decode(&thumbnail(Cursor::new(bytes), mime, Stored::default(), 100).unwrap().jpeg);
            assert_eq!((thumb.width(), thumb.height()), (100, 50), "{mime}");
            assert!(is_red(thumb.get_pixel(10, 25)) && is_blue(thumb.get_pixel(90, 25)), "{mime}");
        }
    }

    #[test]
    fn upright_gives_the_pixels_a_thumbnail_is_made_of_turned_the_same_way() {
        let bytes = encode(&two_halves(), ImageFormat::Png);
        for orientation in [1, 3, 6, 8] {
            let pixels = upright(Cursor::new(bytes.clone()), "image/png", turned(orientation), 100).unwrap();
            let thumb = decode(
                &thumbnail(Cursor::new(bytes.clone()), "image/png", turned(orientation), 100)
                    .unwrap()
                    .jpeg,
            );
            assert_eq!(pixels.dimensions(), thumb.dimensions(), "{orientation}");
            // Orientation 6 turns the picture clockwise: the left half, red, ends on top.
            let (top_left, far) = (
                pixels.get_pixel(5, 5),
                pixels.get_pixel(pixels.width() - 5, pixels.height() - 5),
            );
            let expected_red_first = matches!(orientation, 1 | 6);
            assert_eq!(is_red(top_left), expected_red_first, "{orientation}");
            assert_eq!(is_blue(far), expected_red_first, "{orientation}");
            assert_eq!(is_red(thumb.get_pixel(5, 5)), expected_red_first, "{orientation}");
        }
    }

    #[test]
    fn a_small_image_is_not_enlarged() {
        let bytes = encode(&two_halves(), ImageFormat::Png);
        let thumb = decode(
            &thumbnail(Cursor::new(bytes), "image/png", Stored::default(), 1440)
                .unwrap()
                .jpeg,
        );
        assert_eq!((thumb.width(), thumb.height()), (400, 200));
    }

    fn thumb_aspect(jpeg: &[u8]) -> f64 {
        let t = decode(jpeg);
        f64::from(t.width()) / f64::from(t.height())
    }

    fn assert_agrees(shown: Option<f64>, jpeg: &[u8], tolerance: f64, what: &str) {
        let shown = shown.unwrap();
        let made = thumb_aspect(jpeg);
        assert!(
            (made - shown).abs() / shown <= tolerance,
            "{what}: thumbnail {made}, shown_aspect {shown}"
        );
    }

    #[test]
    fn shown_aspect_turns_a_picture_by_orientation_and_a_video_by_rotation() {
        let jpeg = |o| shown_aspect("image/jpeg", Some((400, 200)), o, None);
        assert_eq!(jpeg(Some(6)), Some(0.5));
        assert_eq!(jpeg(Some(1)), Some(2.0));
        assert_eq!(jpeg(None), Some(2.0));
        let video = |o, r| shown_aspect("video/quicktime", Some((96, 64)), o, r);
        assert_eq!(video(None, Some(90)), Some(0.6667));
        assert_eq!(video(None, Some(180)), Some(1.5));
        assert_eq!(video(Some(6), None), Some(1.5));
        assert_eq!(shown_aspect("image/jpeg", None, Some(1), None), None);
        assert_eq!(shown_aspect("image/jpeg", Some((0, 200)), None, None), None);
        assert_eq!(shown_aspect("image/jpeg", Some((400, 0)), None, None), None);
    }

    #[test]
    fn shown_aspect_agrees_with_a_jpeg_thumbnail_for_every_orientation() {
        for orientation in 1..=8u32 {
            let bytes = crate::testkit::photo_jpeg(
                &crate::testkit::JpegSpec {
                    orientation: Some(orientation as u16),
                    ..Default::default()
                },
                400,
                200,
            );
            let made = thumbnail(Cursor::new(bytes), "image/jpeg", turned(orientation), 100).unwrap();
            let shown = shown_aspect("image/jpeg", Some((400, 200)), Some(orientation), None);
            assert_agrees(shown, &made.jpeg, 0.01, &format!("orientation {orientation}"));
        }
    }

    #[test]
    fn shown_aspect_agrees_with_a_png_thumbnail() {
        let bytes = crate::testkit::picture_png(b"", 300, 120);
        let made = thumbnail(Cursor::new(bytes), "image/png", Stored::default(), 100).unwrap();
        let shown = shown_aspect("image/png", Some((300, 120)), None, None);
        assert_agrees(shown, &made.jpeg, 0.01, "png");
    }

    #[test]
    fn shown_aspect_agrees_with_a_sideways_video_thumbnail_for_each_decoder() {
        let decoders: Vec<_> = crate::video::video_decoder().into_iter().collect();
        if decoders.is_empty() {
            println!("no working video decoder: NOT TESTED");
            assert!(
                !std::env::var("FOTELA_TEST_VIDEO").unwrap_or_default().contains("=works"),
                "FOTELA_TEST_VIDEO says a decoder works, but none was found"
            );
        }
        for decoder in decoders {
            println!("tested with {}", decoder.describe());
            let clip = crate::testkit::CLIP_QUARTERS_SIDEWAYS;
            let stored = Stored {
                size: Some((96, 64)),
                duration_ms: clip.duration_ms,
                ..Default::default()
            };
            let made = thumbnail(Cursor::new(clip.bytes), clip.mime, stored, 256).unwrap();
            let shown = shown_aspect(clip.mime, stored.size, None, Some(270));
            assert_agrees(shown, &made.jpeg, 0.01, &decoder.describe());
        }
    }

    #[test]
    fn shown_aspect_agrees_with_a_heic_thumbnail_when_a_decoder_works() {
        let Some(decoder) = crate::heif::heif_decoder() else {
            println!("no working HEIC decoder installed: NOT TESTED");
            return;
        };
        println!("tested with {}", decoder.describe());
        let known = include_bytes!("../assets/tiled-rotated.heic");
        let stored = Stored {
            orientation: Some(6),
            size: Some((1100, 700)),
            ..Default::default()
        };
        let made = thumbnail(Cursor::new(&known[..]), "image/heic", stored, 256).unwrap();
        let shown = shown_aspect("image/heic", stored.size, stored.orientation, None);
        assert_agrees(shown, &made.jpeg, 0.01, "heic");
    }

    /// The bytes given beside the place are none, so a picture can only have come from the file.
    #[cfg(unix)]
    #[test]
    fn a_decoder_reads_an_original_where_it_lies_and_leaves_it_as_it_was() {
        let dir = tempfile::tempdir().unwrap();
        let clip = crate::testkit::CLIP_QUARTERS_SIDEWAYS;
        let heic: &[u8] = include_bytes!("../assets/tiled-rotated.heic");
        for (bytes, mime, duration_ms, says) in [
            (heic, "image/heic", None, "FOTELA_TEST_HEIF"),
            (clip.bytes, clip.mime, clip.duration_ms, "FOTELA_TEST_VIDEO"),
        ] {
            if !can_thumbnail(mime) {
                println!("no working decoder for {mime}: NOT TESTED");
                assert!(
                    !std::env::var(says).unwrap_or_default().contains("=works"),
                    "{says} says a decoder works, but none was found"
                );
                continue;
            }
            let file = dir.path().join("a photo of theirs");
            std::fs::write(&file, bytes).unwrap();
            let before = std::fs::metadata(&file).unwrap().modified().unwrap();
            let stored = Stored {
                duration_ms,
                ..Default::default()
            };
            let opened = std::fs::File::open(&file).unwrap();
            let there = crate::InPlace::new(Cursor::new(Vec::new()), Some(file.clone())).with_opened(Some(opened));
            let linked = thumbnail(there, mime, stored, 256).unwrap();
            assert_eq!(linked, thumbnail(Cursor::new(bytes), mime, stored, 256).unwrap());
            assert!(std::fs::read(&file).unwrap() == bytes);
            assert_eq!(std::fs::metadata(&file).unwrap().modified().unwrap(), before);
        }
    }

    #[test]
    fn shown_aspect_agrees_with_a_dng_thumbnail_when_the_raw_helper_works() {
        let Some(helper) = crate::raw::raw_helper() else {
            println!("no RAW helper found: NOT TESTED");
            return;
        };
        println!("exercised with {}", helper.describe());
        for orientation in [1u32, 3, 6, 8] {
            let bytes = crate::testkit::raw_dng(&crate::testkit::JpegSpec {
                orientation: Some(orientation as u16),
                ..Default::default()
            });
            let stored = Stored {
                orientation: Some(orientation),
                size: Some(crate::testkit::RAW_DNG_FULL),
                ..Default::default()
            };
            let made = thumbnail(Cursor::new(bytes), "image/x-adobe-dng", stored, 256).unwrap();
            let shown = shown_aspect("image/x-adobe-dng", stored.size, stored.orientation, None);
            // The developed picture is the default crop, smaller than the stored sensor size.
            assert_agrees(shown, &made.jpeg, 0.07, &format!("orientation {orientation}"));
        }
    }

    #[test]
    fn exif_orientation_is_applied_once() {
        let bytes = encode(&two_halves(), ImageFormat::Jpeg);
        let at = |orientation: u32| {
            decode(
                &thumbnail(Cursor::new(bytes.clone()), "image/jpeg", turned(orientation), 100)
                    .unwrap()
                    .jpeg,
            )
        };

        // 1: as stored.
        let t = at(1);
        assert_eq!((t.width(), t.height()), (100, 50));
        // 3: upside down, so red ends up on the right.
        let t = at(3);
        assert_eq!((t.width(), t.height()), (100, 50));
        assert!(is_blue(t.get_pixel(10, 25)) && is_red(t.get_pixel(90, 25)));
        // 6: the camera was turned; show it rotated a quarter turn clockwise,
        // which puts the stored left edge (red) at the top.
        let t = at(6);
        assert_eq!((t.width(), t.height()), (50, 100));
        assert!(is_red(t.get_pixel(25, 10)) && is_blue(t.get_pixel(25, 90)));
        // 8: a quarter turn the other way.
        let t = at(8);
        assert_eq!((t.width(), t.height()), (50, 100));
        assert!(is_blue(t.get_pixel(25, 10)) && is_red(t.get_pixel(25, 90)));
        // Nonsense values are ignored rather than refused.
        let t = at(42);
        assert_eq!((t.width(), t.height()), (100, 50));
    }

    #[test]
    fn transparency_becomes_white() {
        let clear = DynamicImage::ImageRgba8(RgbaImage::from_pixel(64, 64, Rgba([0, 0, 0, 0])));
        let thumb = decode(
            &thumbnail(
                Cursor::new(encode(&clear, ImageFormat::Png)),
                "image/png",
                Stored::default(),
                32,
            )
            .unwrap()
            .jpeg,
        );
        let p = thumb.get_pixel(16, 16);
        assert!(p[0] > 245 && p[1] > 245 && p[2] > 245, "{p:?}");
    }

    #[test]
    fn what_cannot_be_read_is_an_error_not_a_panic() {
        assert!(!can_thumbnail("image/tiff"));
        assert_eq!(can_thumbnail("video/quicktime"), crate::video::video_decoder().is_some());
        assert!(matches!(
            thumbnail(Cursor::new(vec![0u8; 16]), "image/tiff", Stored::default(), 256),
            Err(ThumbError::Unsupported(_))
        ));
        assert!(matches!(
            thumbnail(
                Cursor::new(b"not a jpeg at all".to_vec()),
                "image/jpeg",
                Stored::default(),
                256
            ),
            Err(ThumbError::Decode(_))
        ));
        let mut cut = encode(&two_halves(), ImageFormat::Png);
        cut.truncate(cut.len() / 2);
        assert!(thumbnail(Cursor::new(cut), "image/png", Stored::default(), 256).is_err());
        // The metadata-only files the test kit builds have no pixels.
        let hollow = crate::testkit::jpeg(&crate::testkit::JpegSpec::default());
        assert!(thumbnail(Cursor::new(hollow), "image/jpeg", Stored::default(), 256).is_err());
    }

    #[test]
    fn a_video_thumbnail_has_no_profile_and_is_not_provisional() {
        use image::ImageDecoder;
        let Some(decoder) = crate::video::video_decoder() else {
            println!("no working video decoder: NOT TESTED");
            assert!(
                !std::env::var("FOTELA_TEST_VIDEO").unwrap_or_default().contains("=works"),
                "FOTELA_TEST_VIDEO says a decoder works, but none was found"
            );
            return;
        };
        println!("tested with {}", decoder.describe());
        let clip = || Cursor::new(crate::testkit::CLIP_QUARTERS_SIDEWAYS.bytes);
        let made = thumbnail(
            clip(),
            "video/quicktime",
            Stored {
                duration_ms: Some(3000),
                ..Default::default()
            },
            256,
        )
        .unwrap();
        assert!(!made.provisional);
        assert_eq!(decode(&made.jpeg).dimensions(), (64, 96));
        let profile = image::codecs::jpeg::JpegDecoder::new(Cursor::new(&made.jpeg))
            .unwrap()
            .icc_profile()
            .unwrap();
        assert_eq!(profile, None);
        // The sidecar's orientation is never applied to a video.
        let turned = thumbnail(
            clip(),
            "video/quicktime",
            Stored {
                orientation: Some(6),
                duration_ms: Some(3000),
                ..Default::default()
            },
            256,
        )
        .unwrap();
        assert_eq!(decode(&turned.jpeg).dimensions(), (64, 96));
    }

    #[test]
    fn a_short_video_is_shown_by_its_middle_frame() {
        if crate::video::video_decoder().is_none() {
            println!("no working video decoder: NOT TESTED");
            assert!(
                !std::env::var("FOTELA_TEST_VIDEO").unwrap_or_default().contains("=works"),
                "FOTELA_TEST_VIDEO says a decoder works, but none was found"
            );
            return;
        }
        let clip = crate::testkit::CLIP_ONE_SECOND;
        let made = thumbnail(
            Cursor::new(clip.bytes),
            "video/mp4",
            Stored {
                duration_ms: clip.duration_ms,
                ..Default::default()
            },
            256,
        )
        .unwrap();
        let img = decode(&made.jpeg);
        let p = img.get_pixel(img.width() / 2, img.height() / 2);
        let want = crate::testkit::CLIP_ORANGE;
        assert!(p.0.iter().zip(want).all(|(g, w)| g.abs_diff(w) <= 40), "{p:?}");
    }

    #[test]
    fn the_test_kit_pictures_decode_and_keep_their_metadata() {
        use crate::testkit::{JpegSpec, photo_jpeg, picture_png};
        let spec = JpegSpec {
            date_time_original: Some("2019:06:12 08:31:00"),
            orientation: Some(6),
            payload: b"one",
            ..Default::default()
        };
        let jpeg = photo_jpeg(&spec, 400, 200);
        let crate::Sniff::Supported(kind) = crate::sniff(&mut Cursor::new(&jpeg)).unwrap() else {
            panic!("not recognised as a JPEG");
        };
        assert_eq!(kind.mime, "image/jpeg");
        let facts = crate::extract(&mut Cursor::new(&jpeg), &kind);
        assert_eq!(facts.orientation, Some(6));
        assert_eq!(facts.captured_local.unwrap().to_string(), "2019-06-12T08:31:00");
        let thumb = decode(
            &thumbnail(
                Cursor::new(jpeg),
                "image/jpeg",
                turned(u32::from(facts.orientation.unwrap())),
                100,
            )
            .unwrap()
            .jpeg,
        );
        assert_eq!((thumb.width(), thumb.height()), (50, 100));

        let a = picture_png(b"a", 300, 100);
        assert_ne!(a, picture_png(b"b", 300, 100), "the payload makes files distinct");
        let thumb = decode(&thumbnail(Cursor::new(a), "image/png", Stored::default(), 150).unwrap().jpeg);
        assert_eq!((thumb.width(), thumb.height()), (150, 50));
    }

    fn profile_of(jpeg: &[u8]) -> Option<Vec<u8>> {
        image::codecs::jpeg::JpegDecoder::new(Cursor::new(jpeg))
            .unwrap()
            .icc_profile()
            .unwrap()
    }

    fn jpeg_with(image: &DynamicImage, profile: Option<&[u8]>) -> Vec<u8> {
        let mut out = Vec::new();
        let mut enc = image::codecs::jpeg::JpegEncoder::new(&mut out);
        if let Some(p) = profile {
            enc.set_icc_profile(p.to_vec()).unwrap();
        }
        enc.write_image(image.as_bytes(), image.width(), image.height(), image.color().into())
            .unwrap();
        out
    }

    fn png_with(image: &DynamicImage, profile: Option<&[u8]>) -> Vec<u8> {
        let mut out = Vec::new();
        let mut enc = image::codecs::png::PngEncoder::new(&mut out);
        if let Some(p) = profile {
            enc.set_icc_profile(p.to_vec()).unwrap();
        }
        enc.write_image(image.as_bytes(), image.width(), image.height(), image.color().into())
            .unwrap();
        out
    }

    fn webp_with(image: &DynamicImage, profile: Option<&[u8]>) -> Vec<u8> {
        let mut out = Vec::new();
        let mut enc = image::codecs::webp::WebPEncoder::new_lossless(&mut out);
        if let Some(p) = profile {
            enc.set_icc_profile(p.to_vec()).unwrap();
        }
        enc.write_image(image.as_bytes(), image.width(), image.height(), image.color().into())
            .unwrap();
        out
    }

    /// 2000 x 100, wider than the larger thumbnail edge.
    fn wide() -> DynamicImage {
        DynamicImage::ImageRgb8(RgbImage::from_fn(2000, 100, |x, _| {
            if x < 1000 { Rgb([230, 20, 20]) } else { Rgb([20, 20, 230]) }
        }))
    }

    #[test]
    fn a_jpeg_thumbnail_embeds_the_profile_of_its_picture() {
        let profile = crate::icc::synthetic(b"RGB ", b"some tail");
        for picture in [two_halves(), wide()] {
            let bytes = jpeg_with(&picture, Some(&profile));
            for max_edge in [256, 1440] {
                let thumb = thumbnail(Cursor::new(bytes.clone()), "image/jpeg", Stored::default(), max_edge)
                    .unwrap()
                    .jpeg;
                assert_eq!(profile_of(&thumb), Some(profile.clone()), "edge {max_edge}");
            }
        }
    }

    #[test]
    fn a_picture_without_a_profile_gets_none() {
        for picture in [two_halves(), wide()] {
            for (bytes, mime) in [
                (jpeg_with(&picture, None), "image/jpeg"),
                (png_with(&picture, None), "image/png"),
            ] {
                for max_edge in [256, 1440] {
                    let thumb = thumbnail(Cursor::new(bytes.clone()), mime, Stored::default(), max_edge)
                        .unwrap()
                        .jpeg;
                    assert_eq!(profile_of(&thumb), None, "{mime} edge {max_edge}");
                }
            }
        }
    }

    #[test]
    fn a_grey_profile_is_not_attached_to_an_rgb_thumbnail() {
        let grey = DynamicImage::ImageLuma8(image::GrayImage::from_fn(400, 200, |x, _| image::Luma([(x % 256) as u8])));
        let bytes = jpeg_with(&grey, Some(&crate::icc::synthetic(b"GRAY", b"")));
        assert!(profile_of(&bytes).is_some(), "the input does carry the grey profile");
        let thumb = thumbnail(Cursor::new(bytes), "image/jpeg", Stored::default(), 256)
            .unwrap()
            .jpeg;
        assert_eq!(profile_of(&thumb), None);

        let junk = vec![0x5au8; 64];
        let bytes = jpeg_with(&two_halves(), Some(&junk));
        let thumb = thumbnail(Cursor::new(bytes), "image/jpeg", Stored::default(), 256)
            .unwrap()
            .jpeg;
        assert_eq!(profile_of(&thumb), None);
    }

    #[test]
    fn attaching_a_profile_does_not_change_the_pixels() {
        let profile = crate::icc::synthetic(b"RGB ", b"p3");
        let with = png_with(&two_halves(), Some(&profile));
        let without = png_with(&two_halves(), None);
        for max_edge in [100, 1440] {
            let a = thumbnail(Cursor::new(with.clone()), "image/png", Stored::default(), max_edge)
                .unwrap()
                .jpeg;
            let b = thumbnail(Cursor::new(without.clone()), "image/png", Stored::default(), max_edge)
                .unwrap()
                .jpeg;
            assert_eq!(profile_of(&a), Some(profile.clone()));
            assert_eq!(profile_of(&b), None);
            assert_eq!(decode(&a).as_raw(), decode(&b).as_raw(), "edge {max_edge}");
        }
    }

    #[test]
    fn png_and_webp_profiles_are_carried_when_the_decoder_reports_them() {
        let profile = crate::icc::synthetic(b"RGB ", b"format tail");
        for (name, bytes, mime) in [
            ("png", png_with(&two_halves(), Some(&profile)), "image/png"),
            ("webp", webp_with(&two_halves(), Some(&profile)), "image/webp"),
        ] {
            let reported = decode_picture(Cursor::new(bytes.clone()), format_of(mime).unwrap(), Limits::default())
                .unwrap()
                .profile;
            let thumb = thumbnail(Cursor::new(bytes), mime, Stored::default(), 256).unwrap().jpeg;
            match reported {
                Some(p) => {
                    eprintln!("{name}: profile carried");
                    assert_eq!(p, profile);
                    assert_eq!(profile_of(&thumb), Some(profile.clone()), "{name}");
                }
                None => {
                    eprintln!("{name}: the decoder reports none");
                    assert_eq!(profile_of(&thumb), None, "{name}");
                }
            }
        }
    }

    #[test]
    fn a_picture_too_large_for_the_limits_is_still_refused() {
        // 3 MB of pixels against a 1 MB allowance: only the up-front reserve of
        // `total_bytes` refuses this; the decoder's own buffers are far smaller.
        let big = DynamicImage::ImageRgb8(RgbImage::new(1000, 1000));
        let bytes = encode(&big, ImageFormat::Png);
        let mut limits = Limits::default();
        limits.max_alloc = Some(1_000_000);
        assert!(decode_picture(Cursor::new(bytes.clone()), ImageFormat::Png, limits).is_err());
        let mut tiny = Limits::default();
        tiny.max_alloc = Some(16);
        assert!(decode_picture(Cursor::new(bytes), ImageFormat::Png, tiny).is_err());
    }
}

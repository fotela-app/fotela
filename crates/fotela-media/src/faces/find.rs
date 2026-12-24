//! Looking for the faces on one photo.
//!
//! The upright picture is decoded the way its thumbnails are ([`upright`]),
//! scaled to the preview's 1440 pixels for the detector, and a face that is
//! smaller there than the recognition model's input is described again from a
//! larger copy (OpenSpec `face-clustering`, decision 3).

use super::{DetectedFace, FaceEngine, FaceModel, Found, found_in};
use crate::{PREVIEW_EDGE, Stored, ThumbError, upright};
use image::RgbImage;
use image::imageops::{self, FilterType};
use std::io::{BufRead, Seek};

/// The side of the square the recognition models take: a face shorter than
/// this in the preview is described again from a larger copy, when there is
/// one.
pub const DESCRIBE_SIDE: f32 = 112.0;

/// Why no faces were looked for on a photo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotLooked {
    /// No picture can be made of it.
    Picture(ThumbError),
    /// The helper failed, on this photo or altogether.
    Helper(String),
}

/// The faces on a photo of type `mime`, described by `model`.
///
/// A DNG is developed at the preview's size only, and a face too small there is skipped (the
/// user, 2026-12-17): a full-size development of each made fotela's memory grow on macOS. Other
/// photos are decoded whole, and such a face is described from them.
pub fn look<R: BufRead + Seek>(
    original: R,
    mime: &str,
    stored: Stored,
    engine: &FaceEngine,
    model: FaceModel,
) -> Result<Vec<Found>, NotLooked> {
    let full = upright(original, mime, stored, reading(mime).0).map_err(NotLooked::Picture)?;
    in_picture(&full, mime, engine, model).map_err(NotLooked::Helper)
}

/// The faces on the picture made of a photo of type `mime` at the size
/// [`reading`] says.
pub(crate) fn in_picture(full: &RgbImage, mime: &str, engine: &FaceEngine, model: FaceModel) -> Result<Vec<Found>, String> {
    find(full, engine, model, reading(mime).1)
}

/// The size a photo of type `mime` is decoded at for faces, and what becomes of a face small in
/// its preview: a DNG at the preview's size, its small faces skipped; any other whole.
fn reading(mime: &str) -> (u32, Small) {
    if crate::developed_at_size(mime) {
        (PREVIEW_EDGE, Small::Skip)
    } else {
        (u32::MAX, Small::DescribeLarger)
    }
}

/// What becomes of a face shorter than [`DESCRIBE_SIDE`] in the preview.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Small {
    /// Described again from the full picture, when it is larger.
    DescribeLarger,
    /// Left out: the picture is the preview only (a DNG).
    Skip,
}

/// The faces of a photo decoded upright: found on its preview, and a face
/// small there described again from the full picture or skipped (`small`).
fn find(full: &RgbImage, engine: &FaceEngine, model: FaceModel, small: Small) -> Result<Vec<Found>, String> {
    let edge = PREVIEW_EDGE;
    let long = full.width().max(full.height());
    let scaled;
    let preview = if long > edge {
        let ratio = f64::from(edge) / f64::from(long);
        let side = |v: u32| ((f64::from(v) * ratio).round() as u32).max(1);
        scaled = imageops::thumbnail(full, side(full.width()), side(full.height()));
        &scaled
    } else {
        full
    };
    // How many pixels of the full picture one of the preview's is.
    let k = f64::from(full.width()) / f64::from(preview.width());
    let detected = engine.detect(preview, model)?;
    let mut out = Vec::with_capacity(detected.faces.len());
    for face in &detected.faces {
        let Some(mut found) = found_in(face, preview.width(), preview.height()) else {
            continue;
        };
        let short = face.bbox[2].min(face.bbox[3]);
        if short > 0.0 && short < DESCRIBE_SIDE {
            match small {
                Small::Skip => continue,
                Small::DescribeLarger if k > 1.0 => {
                    let (vector, side) = describe_larger(full, engine, model, face, k)?;
                    found.vector = vector;
                    found.short_side_px = side;
                }
                Small::DescribeLarger => {}
            }
        }
        out.push(found);
    }
    Ok(out)
}

/// The side of the square a face small in the preview is cut out into from
/// the full picture: about three times the face, so that the detector sees
/// it whole. One size, so that the helper builds one plan for all of them.
const CUT: u32 = 384;

/// The vector of a face found small in the preview, from the full picture
/// (`k` of its pixels to one of the preview's), and the face's shorter side
/// in the picture described. A square of three times the face around it is
/// cut out, scaled down only as far as [`CUT`] needs, and the detector runs on
/// it again: the landmarks it finds at that size place the face more exactly
/// than the preview's, scaled up, would. When it finds nothing there, the
/// face is described at the preview's landmarks.
fn describe_larger(
    full: &RgbImage,
    engine: &FaceEngine,
    model: FaceModel,
    face: &DetectedFace,
    k: f64,
) -> Result<(Vec<f32>, u32), String> {
    let [x, y, w, h] = face.bbox.map(|v| f64::from(v) * k);
    let side = 3.0 * w.max(h);
    let (x0, y0) = (x + w / 2.0 - side / 2.0, y + h / 2.0 - side / 2.0);
    let r = (f64::from(CUT) / side).min(1.0);
    // The part of the square inside the picture, scaled by `r`, at its place
    // in a black square: black is what the detector's own padding is.
    let (ix0, iy0) = (x0.max(0.0).floor(), y0.max(0.0).floor());
    let ix1 = (x0 + side).min(f64::from(full.width())).ceil();
    let iy1 = (y0 + side).min(f64::from(full.height())).ceil();
    let mut cut = RgbImage::new(CUT, CUT);
    if ix1 > ix0 && iy1 > iy0 {
        let part = imageops::crop_imm(full, ix0 as u32, iy0 as u32, (ix1 - ix0) as u32, (iy1 - iy0) as u32).to_image();
        let to = |v: f64| ((v * r).round() as u32).clamp(1, CUT);
        let part = if r < 1.0 {
            imageops::resize(&part, to(ix1 - ix0), to(iy1 - iy0), FilterType::Triangle)
        } else {
            part
        };
        imageops::overlay(
            &mut cut,
            &part,
            ((ix0 - x0) * r).round() as i64,
            ((iy0 - y0) * r).round() as i64,
        );
    }
    let at = |v: f64, from: f64| ((v - from) * r) as f32;
    let expected = [at(x, x0), at(y, y0), (w * r) as f32, (h * r) as f32];
    let again = engine.detect(&cut, model)?;
    let best = again
        .faces
        .into_iter()
        .map(|f| (overlap(f.bbox, expected), f))
        .filter(|(o, _)| *o >= 0.3)
        .max_by(|a, b| a.0.total_cmp(&b.0));
    if let Some((_, f)) = best {
        let short = f.bbox[2].min(f.bbox[3]).round().max(0.0) as u32;
        return Ok((f.vector, short));
    }
    let landmarks = face
        .landmarks
        .map(|[lx, ly]| [at(f64::from(lx) * k, x0), at(f64::from(ly) * k, y0)]);
    let vector = engine
        .describe(&cut, model, &[landmarks])?
        .pop()
        .ok_or("fotela-faces gave no vector")?;
    Ok((vector, (w.min(h) * r).round() as u32))
}

/// Intersection over union of two boxes (left, top, width, height).
fn overlap(a: [f32; 4], b: [f32; 4]) -> f32 {
    let w = ((a[0] + a[2]).min(b[0] + b[2]) - a[0].max(b[0])).max(0.0);
    let h = ((a[1] + a[3]).min(b[1] + b[3]) - a[1].max(b[1])).max(0.0);
    let inter = w * h;
    inter / (a[2] * a[3] + b[2] * b[3] - inter)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dng_is_read_for_faces_at_the_previews_size_and_its_small_faces_skipped_and_other_photos_whole() {
        assert_eq!(reading("image/x-adobe-dng"), (1440, Small::Skip));
        for mime in ["image/jpeg", "image/heic", "image/png", "video/mp4"] {
            assert_eq!(reading(mime), (u32::MAX, Small::DescribeLarger), "{mime}");
        }
    }

    /// With the real helper (`FOTELA_FACES_DIR`; NOT TESTED without it, a failure when
    /// `FOTELA_TEST_FACES` says SFace works): a face under 112 pixels in a preview is left out
    /// when the picture is the preview only, and described from the larger picture otherwise.
    #[test]
    fn a_face_small_in_the_preview_is_skipped_where_only_the_preview_was_read() {
        use crate::faces::{DIR_ENV, KNOWN_FACES, helper_in};
        let said = std::env::var("FOTELA_TEST_FACES").unwrap_or_default();
        let promised = said.split(',').any(|pair| matches!(pair, "included=works" | "sface=works"));
        let engine = match helper_in(std::env::var_os(DIR_ENV).as_deref(), std::env::current_exe().ok().as_deref())
            .ok_or_else(|| "no folder to look in".to_owned())
            .and_then(|helper| helper.works())
        {
            Ok(engine) => engine,
            Err(why) => {
                assert!(!promised, "FOTELA_TEST_FACES says SFace works: {why}");
                eprintln!("fotela-faces: NOT TESTED ({why})");
                return;
            }
        };
        // Sunita Williams on a wide grey canvas: about 51 pixels across in the 1440 preview.
        let alone = image::load_from_memory(KNOWN_FACES[0].jpeg).unwrap().into_rgb8();
        let mut canvas = RgbImage::from_pixel(2400, 1800, image::Rgb([128, 128, 128]));
        imageops::replace(&mut canvas, &alone, 900, 500);
        let preview = imageops::thumbnail(&canvas, 1440, 1080);
        assert_eq!(
            find(&canvas, &engine, FaceModel::SFace, Small::DescribeLarger).unwrap().len(),
            1
        );
        assert_eq!(
            find(&preview, &engine, FaceModel::SFace, Small::DescribeLarger)
                .unwrap()
                .len(),
            1
        );
        assert!(find(&preview, &engine, FaceModel::SFace, Small::Skip).unwrap().is_empty());
        // A face large in the preview is kept either way.
        let large = imageops::resize(&alone, alone.width() * 3, alone.height() * 3, FilterType::Triangle);
        assert_eq!(find(&large, &engine, FaceModel::SFace, Small::Skip).unwrap().len(), 1);
    }
}

//! Looking for faces on a library's photos, one photo at a time, and
//! keeping what was found in memory for the proposal.
//!
//! A photo is looked at once per model version: the upright picture is
//! decoded the way its thumbnails are ([`fotela_media::upright`]), scaled to
//! the preview's 1440 pixels for the detector, and a face that is smaller
//! there than the recognition model's input is described again from a larger
//! copy (decision 3). The result goes under `derived/` ([`super::found`]),
//! never into the index.

use super::found::{Found, PhotoFaces, found_in, kind};
use super::{Detected, FaceDecisions, Params, Proposal, attach, propose};
use crate::scan::ORIGINAL_MISSING;
use crate::{IndexReader, Result, ThumbSize, Viewer};
use fotela_index::{self as index, FaceCandidate};
use fotela_media::faces::{FaceEngine, FaceModel};
use fotela_protocol::journal::{FaceBox, FaceRef};
use fotela_protocol::{ContentHash, LibraryId};
use fotela_store::{BlobStore, DerivedStore};
use image::RgbImage;
use image::imageops::{self, FilterType};
use std::collections::{HashMap, HashSet, VecDeque};
use std::io::BufReader;

/// The side of the square the recognition models take: a face shorter than
/// this in the preview is described again from a larger copy, when there is
/// one.
pub const DESCRIBE_SIDE: f32 = 112.0;

/// What became of the photo [`LibraryFaces::look`] took.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Looked {
    /// Its faces were found and kept: this many.
    Stored(usize),
    /// No picture can be made of it (a file that does not decode, a type
    /// with no decoder here, an original that is missing). It is not looked
    /// at again while this value lives; nothing is stored, so a decoder
    /// added later takes effect.
    Unreadable(String),
    /// It changed or went while it was looked at; the next refresh sees it
    /// as it is now.
    Gone,
    /// The helper failed on it. The photo stays next; the caller decides
    /// whether to try again or [`LibraryFaces::skip`] it.
    Helper(String),
    /// Every photo has been looked at.
    Nothing,
}

/// One library's faces under one model version.
pub struct LibraryFaces {
    library_id: LibraryId,
    model: FaceModel,
    kind: String,
    /// The photos faces are looked for on, as last read, newest first.
    candidates: Vec<FaceCandidate>,
    /// What was found on each photo, by its content hash.
    found: HashMap<ContentHash, PhotoFaces>,
    /// Photos not to be looked at again while this value lives.
    skipped: HashSet<ContentHash>,
    /// The candidates still to look at, in order.
    todo: VecDeque<FaceCandidate>,
}

impl LibraryFaces {
    /// Nothing is read until [`LibraryFaces::refresh`].
    pub fn new(library_id: LibraryId, model: FaceModel, version: &str) -> LibraryFaces {
        LibraryFaces {
            library_id,
            model,
            kind: kind(version),
            candidates: Vec::new(),
            found: HashMap::new(),
            skipped: HashSet::new(),
            todo: VecDeque::new(),
        }
    }

    pub fn library_id(&self) -> &LibraryId {
        &self.library_id
    }

    pub fn model(&self) -> FaceModel {
        self.model
    }

    /// Reads the list of photos again, and the stored faces of any photo not
    /// known yet. Says whether what a proposal is made of changed.
    pub fn refresh(&mut self, viewer: &Viewer, reader: &IndexReader) -> Result<bool> {
        let fresh = index::face_candidates(reader.conn(), &self.library_id)?;
        let mut changed = fresh != self.candidates;
        let wanted: HashMap<&ContentHash, u8> = fresh.iter().map(|c| (&c.content_hash, orientation(c))).collect();
        // An entry of a photo that went, or that is now turned otherwise, is let go.
        let before = self.found.len();
        self.found
            .retain(|hash, entry| wanted.get(hash).is_some_and(|o| *o == entry.orientation));
        changed |= self.found.len() != before;
        for c in &fresh {
            if self.found.contains_key(&c.content_hash) || self.skipped.contains(&c.content_hash) {
                continue;
            }
            let stored = viewer.stores().get_derived(&self.library_id, &self.kind, &c.content_hash)?;
            if let Some(entry) = stored.as_deref().and_then(PhotoFaces::decode)
                && entry.orientation == orientation(c)
            {
                self.found.insert(c.content_hash.clone(), entry);
                changed = true;
            }
        }
        self.todo = fresh
            .iter()
            .filter(|c| !self.found.contains_key(&c.content_hash) && !self.skipped.contains(&c.content_hash))
            .cloned()
            .collect();
        self.candidates = fresh;
        Ok(changed)
    }

    /// How many photos have been looked at, and how many there are.
    pub fn progress(&self) -> (u64, u64) {
        let total = self.candidates.len() as u64;
        (total - self.todo.len() as u64, total)
    }

    /// Whether a photo is left to look at.
    pub fn has_next(&self) -> bool {
        !self.todo.is_empty()
    }

    /// Gives up on the next photo while this value lives.
    pub fn skip(&mut self) {
        if let Some(c) = self.todo.pop_front() {
            self.skipped.insert(c.content_hash);
        }
    }

    /// Looks for faces on the next photo and keeps them.
    pub fn look(&mut self, viewer: &Viewer, reader: &IndexReader, engine: &FaceEngine) -> Result<Looked> {
        let Some(c) = self.todo.front().cloned() else {
            return Ok(Looked::Nothing);
        };
        let looked = self.look_at(viewer, reader, engine, &c)?;
        match &looked {
            Looked::Stored(_) | Looked::Gone => {
                self.todo.pop_front();
            }
            Looked::Unreadable(_) => self.skip(),
            Looked::Helper(_) | Looked::Nothing => {}
        }
        Ok(looked)
    }

    fn look_at(&mut self, viewer: &Viewer, reader: &IndexReader, engine: &FaceEngine, c: &FaceCandidate) -> Result<Looked> {
        let conn = reader.conn();
        let Some(blob) = index::primary_blob(conn, &c.asset_id)? else {
            return Ok(Looked::Gone);
        };
        if blob.content_hash != c.content_hash || blob.orientation != c.orientation {
            return Ok(Looked::Gone);
        }
        if index::asset_has_tag(conn, &blob.asset_id, ORIGINAL_MISSING)? || viewer.no_longer_that_file(&blob)? {
            return Ok(Looked::Unreadable("the original is missing".into()));
        }
        let opened = viewer.stores().open(&blob.library_id, &blob.locator);
        let original = match opened {
            Ok(file) => BufReader::new(file),
            Err(e) if viewer.folder_is_gone(&blob.library_id, &e) => {
                return Ok(Looked::Unreadable("the library's folder is not there".into()));
            }
            Err(e) => return Err(e.into()),
        };
        let stored = fotela_media::Stored {
            orientation: blob.orientation,
            size: blob.dimensions,
            duration_ms: blob.duration_ms,
        };
        // A DNG is developed at the preview's size only, and a face too small there is skipped
        // (the user, 2026-12-17): a full-size development of each made fotela's memory grow on
        // macOS. Other photos are decoded whole, and such a face is described from them.
        let (edge, small) = reading(&blob.mime);
        let full = match fotela_media::upright(original, &blob.mime, stored, edge) {
            Ok(full) => full,
            Err(e) => return Ok(Looked::Unreadable(e.to_string())),
        };
        let faces = match find(&full, engine, self.model, small) {
            Ok(faces) => faces,
            Err(why) => return Ok(Looked::Helper(why)),
        };
        let entry = PhotoFaces {
            orientation: orientation(c),
            faces,
        };
        let stores = viewer.stores();
        stores.put_derived(&self.library_id, &self.kind, &c.content_hash, &entry.encode())?;
        // Purged while it was looked at: the purge removed what was there
        // then, so this has to go as well.
        if index::find_blob(conn, &self.library_id, &c.content_hash)?.is_none() {
            let _ = stores.remove_derived(&self.library_id, &c.content_hash);
            return Ok(Looked::Gone);
        }
        let count = entry.faces.len();
        self.found.insert(c.content_hash.clone(), entry);
        Ok(Looked::Stored(count))
    }

    /// What was found on one asset's photo, if it has been looked at.
    pub fn faces_of(&self, asset_id: &str) -> Option<&PhotoFaces> {
        let c = self.candidates.iter().find(|c| c.asset_id == asset_id)?;
        self.found.get(&c.content_hash)
    }

    /// The boxes found on each photo looked at, by asset, each with whether
    /// it can be seen clearly enough to ask about ([`Params::unclear`]).
    pub fn boxes(&self) -> HashMap<String, Vec<(FaceBox, bool)>> {
        let p = self.params();
        let mut out: HashMap<String, Vec<(FaceBox, bool)>> = HashMap::new();
        for d in self.detected() {
            let clear = p.unclear(&d).is_none();
            out.entry(d.face.asset).or_default().push((d.face.face_box, clear));
        }
        out
    }

    /// Every face found, as the proposal takes them: its size measured in the
    /// photo at full size, as shown ([`measured`]).
    pub fn detected(&self) -> Vec<Detected> {
        let mut out = Vec::new();
        for c in &self.candidates {
            let Some(entry) = self.found.get(&c.content_hash) else {
                continue;
            };
            let shown = shown_size(c);
            out.extend(entry.faces.iter().map(|f| {
                let (short_side_px, share) = measured(f.face_box, shown, f.short_side_px);
                Detected {
                    face: FaceRef {
                        asset: c.asset_id.clone(),
                        face_box: f.face_box,
                    },
                    vector: f.vector.clone(),
                    score: f.score,
                    short_side_px,
                    share,
                    captured: c.captured,
                }
            }));
        }
        out
    }

    fn params(&self) -> Params {
        Params::for_model(self.model.name()).expect("every FaceModel has parameters")
    }

    /// What to ask about this library's faces now, given every decision
    /// about them (`IndexReader::face_decisions`). Only the decisions about
    /// photos that have been looked at take part: a photo in the trash or not
    /// looked at yet has no face for its decisions to land on, and they are
    /// not "unmatched" for that.
    pub fn proposal(&self, decisions: &FaceDecisions) -> Proposal {
        let p = self.params();
        let detected = self.detected();
        let looked: HashSet<&str> = self
            .candidates
            .iter()
            .filter(|c| self.found.contains_key(&c.content_hash))
            .map(|c| c.asset_id.as_str())
            .collect();
        let mut decisions = decisions.clone();
        decisions.decisions.retain(|d| looked.contains(d.face.asset.as_str()));
        decisions.ignored.retain(|f| looked.contains(f.asset.as_str()));
        decisions.skipped.retain(|f| looked.contains(f.asset.as_str()));
        let attached = attach(&detected, &decisions);
        propose(&detected, &attached, &p)
    }
}

fn orientation(c: &FaceCandidate) -> u8 {
    c.orientation.and_then(|o| u8::try_from(o).ok()).unwrap_or(0)
}

/// The photo's width and height as shown: the stored size, its sides
/// swapped by EXIF orientations 5 to 8, as `fotela_media::shown_aspect`
/// turns an image.
fn shown_size(c: &FaceCandidate) -> Option<(u32, u32)> {
    let (w, h) = c.size?;
    Some(if matches!(c.orientation, Some(5..=8)) {
        (h, w)
    } else {
        (w, h)
    })
}

/// A face's shorter side in pixels of the photo at full size, and that side's
/// share of the photo's shorter side, from its box and the photo's size as
/// shown (`shown`). Without the size, the side `kept` with the face (in the
/// picture its vector was computed from) and no share.
fn measured(face_box: FaceBox, shown: Option<(u32, u32)>, kept: u32) -> (u32, Option<f32>) {
    let Some((w, h)) = shown else {
        return (kept, None);
    };
    let [_, _, bw, bh] = <[u16; 4]>::from(face_box).map(f64::from);
    let full = f64::from(FaceBox::FULL);
    let side = (bw * f64::from(w) / full).min(bh * f64::from(h) / full);
    let share = side / f64::from(w.min(h));
    (side.round() as u32, Some(share as f32))
}

/// The size a photo of type `mime` is decoded at for faces, and what becomes of a face small in
/// its preview: a DNG at the preview's size, its small faces skipped; any other whole.
fn reading(mime: &str) -> (u32, Small) {
    if fotela_media::developed_at_size(mime) {
        (ThumbSize::Preview.edge(), Small::Skip)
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
fn find(full: &RgbImage, engine: &FaceEngine, model: FaceModel, small: Small) -> std::result::Result<Vec<Found>, String> {
    let edge = ThumbSize::Preview.edge();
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
    face: &fotela_media::faces::DetectedFace,
    k: f64,
) -> std::result::Result<(Vec<f32>, u32), String> {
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

/// How many photos of `lib` faces are looked for on: its images not in the trash.
pub fn candidates(reader: &IndexReader, lib: &LibraryId) -> Result<u64> {
    Ok(index::face_candidates(reader.conn(), lib)?.len() as u64)
}

impl Viewer {
    /// The id of the library called `slug`.
    pub fn library_id(&self, slug: &str) -> Result<LibraryId> {
        self.library(slug)
    }

    /// Removes what was found on the photos of `slug` under every model
    /// version (each is found again), and says how many entries were removed.
    pub fn clear_faces(&self, slug: &str) -> Result<u32> {
        let lib = self.library(slug)?;
        Ok(self.stores().remove_derived_kinds(&lib, &kind(""))?)
    }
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
        use fotela_media::faces::{DIR_ENV, KNOWN_FACES, helper_in};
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

    #[test]
    fn a_face_is_measured_in_the_photo_at_full_size_as_shown() {
        let candidate = |orientation, size| FaceCandidate {
            asset_id: "a".into(),
            content_hash: ContentHash::from_bytes(&[1; 32]),
            orientation,
            size,
            captured: None,
        };
        // A tenth of the width and three fortieths of the height of a 4000 x 3000 photo
        // stored on its side (orientation 6): 3000 x 4000 as shown, 300 pixels either way.
        let face_box = FaceBox::new(1000, 1000, 1000, 750).unwrap();
        let turned = candidate(Some(6), Some((4000, 3000)));
        assert_eq!(shown_size(&turned), Some((3000, 4000)));
        let (px, share) = measured(face_box, shown_size(&turned), 112);
        assert_eq!((px, share.map(|s| (s * 1000.0).round())), (300, Some(100.0)));
        // Read as stored, the same box would be 225 pixels high.
        let upright = candidate(Some(1), Some((4000, 3000)));
        assert_eq!(measured(face_box, shown_size(&upright), 112).0, 225);
        // With no size, the side kept with the face, and no share.
        assert_eq!(measured(face_box, shown_size(&candidate(None, None)), 112), (112, None));
    }
}

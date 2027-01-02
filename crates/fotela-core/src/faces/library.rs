//! Looking for faces on a library's photos, one photo at a time, and
//! keeping what was found in memory for the proposal.
//!
//! A photo is looked at once per model version ([`fotela_media::faces::look`]).
//! The result goes under `derived/` ([`PhotoFaces`], of kind [`kind`]), never
//! into the index.

use super::{Detected, FaceDecisions, Params, Proposal, attach, kind, propose};
use crate::photo::{Chosen, Opened};
use crate::{IndexReader, Result, Viewer};
use fotela_index::{self as index, FaceCandidate};
use fotela_media::faces::{FaceEngine, FaceModel, Found, NotLooked, PhotoFaces, look};
use fotela_protocol::journal::{FaceBox, FaceRef};
use fotela_protocol::{ContentHash, LibraryId};
use fotela_store::DerivedStore;
use std::collections::{HashMap, HashSet, VecDeque};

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
    /// The candidates still to look at, in order, without those that are out.
    todo: VecDeque<FaceCandidate>,
    /// The photos being looked at.
    out: Vec<Out>,
}

/// A photo that [`LibraryFaces::begin`] gave.
struct Out {
    candidate: FaceCandidate,
    /// Whether it is still one of the candidates, as it was when it was given.
    listed: bool,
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
            out: Vec::new(),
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
        for out in &mut self.out {
            out.listed = false;
        }
        let mut todo = VecDeque::new();
        for c in &fresh {
            if self.found.contains_key(&c.content_hash) || self.skipped.contains(&c.content_hash) {
                continue;
            }
            match self.out.iter_mut().find(|o| same(&o.candidate, c)) {
                Some(out) => out.listed = true,
                None => todo.push_back(c.clone()),
            }
        }
        self.todo = todo;
        self.candidates = fresh;
        Ok(changed)
    }

    /// How many photos have been looked at, and how many there are.
    pub fn progress(&self) -> (u64, u64) {
        let total = self.candidates.len() as u64;
        let out = self.out.iter().filter(|o| o.listed).count();
        (total - (self.todo.len() + out) as u64, total)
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
        let Some(c) = self.begin() else {
            return Ok(Looked::Nothing);
        };
        let looked = self.look_at(viewer, reader, engine, &c);
        match &looked {
            Ok(Looked::Stored(_) | Looked::Gone) => {}
            Ok(Looked::Unreadable(_)) => self.pass_over(&c),
            Err(e) if e.is_storage_away() => self.put_last(c),
            Ok(Looked::Helper(_) | Looked::Nothing) | Err(_) => self.give_back(c),
        }
        looked
    }

    fn look_at(&mut self, viewer: &Viewer, reader: &IndexReader, engine: &FaceEngine, c: &FaceCandidate) -> Result<Looked> {
        let before = viewer.failed_reads();
        let original = match self.open(viewer, reader, c)? {
            Opened::Original(original) => original,
            Opened::Unreadable(why) => return Ok(Looked::Unreadable(why)),
            Opened::Gone => {
                self.let_go(c);
                return Ok(Looked::Gone);
            }
        };
        match look(original.reader, &original.mime, original.stored, engine, self.model) {
            Ok(faces) => self.store(viewer, reader, c, faces),
            Err(NotLooked::Picture(e)) => {
                viewer.storage_answered_since(before)?;
                Ok(Looked::Unreadable(e.to_string()))
            }
            Err(NotLooked::Helper(why)) => Ok(Looked::Helper(why)),
        }
    }

    /// Takes the next photo, to be looked at elsewhere. Several can be out at once, and none is
    /// given out twice. Each ends with one of [`store`](LibraryFaces::store),
    /// [`give_back`](LibraryFaces::give_back), [`pass_over`](LibraryFaces::pass_over) and
    /// [`let_go`](LibraryFaces::let_go).
    pub fn begin(&mut self) -> Option<FaceCandidate> {
        let c = self.todo.pop_front()?;
        self.out.push(Out {
            candidate: c.clone(),
            listed: true,
        });
        Some(c)
    }

    /// The photos still to look at, without those that are out.
    pub fn waiting(&self) -> impl Iterator<Item = &FaceCandidate> {
        self.todo.iter()
    }

    /// The assets whose photos have not been looked at yet, those that are out too.
    pub fn not_looked_at(&self) -> HashSet<&str> {
        let out = self.out.iter().filter(|o| o.listed).map(|o| &o.candidate);
        self.todo.iter().chain(out).map(|c| c.asset_id.as_str()).collect()
    }

    /// Takes the photo `hash` turned as `orientation` says, wherever it is in the list: something
    /// came of it elsewhere. As from [`begin`](LibraryFaces::begin), it is out then; `None` when it
    /// is not waiting (any more).
    pub fn take(&mut self, hash: &ContentHash, orientation: Option<u32>) -> Option<FaceCandidate> {
        let of = |c: &FaceCandidate| c.content_hash == *hash && c.orientation == orientation;
        let at = self.todo.iter().position(of)?;
        let c = self.todo.remove(at)?;
        self.out.push(Out {
            candidate: c.clone(),
            listed: true,
        });
        Some(c)
    }

    /// Opens the original of a photo that [`begin`](LibraryFaces::begin) gave.
    pub fn open(&self, viewer: &Viewer, reader: &IndexReader, c: &FaceCandidate) -> Result<Opened> {
        viewer.open_photo(reader, chosen(c))
    }

    /// Keeps the faces found on a photo that is out: [`Looked::Stored`], or [`Looked::Gone`] when
    /// it changed or went meanwhile, and then nothing is kept. After an error it is still out.
    pub fn store(&mut self, viewer: &Viewer, reader: &IndexReader, c: &FaceCandidate, faces: Vec<Found>) -> Result<Looked> {
        let conn = reader.conn();
        if !chosen(c).is_now(reader)? {
            self.let_go(c);
            return Ok(Looked::Gone);
        }
        let entry = PhotoFaces {
            orientation: orientation(c),
            faces,
        };
        let stores = viewer.stores();
        stores.put_derived(&self.library_id, &self.kind, &c.content_hash, &entry.encode())?;
        // Purged since it was asked: the purge removed what was there
        // then, so this has to go as well.
        if index::find_blob(conn, &self.library_id, &c.content_hash)?.is_none() {
            let _ = stores.remove_derived(&self.library_id, &c.content_hash);
            self.let_go(c);
            return Ok(Looked::Gone);
        }
        let count = entry.faces.len();
        self.found.insert(c.content_hash.clone(), entry);
        self.let_go(c);
        Ok(Looked::Stored(count))
    }

    /// The original of a photo that is out cannot be had now. It is tried again after the others,
    /// so that one the storage never gives does not hold them up.
    fn put_last(&mut self, c: FaceCandidate) {
        if self.no_longer_out(&c) {
            self.todo.push_back(c);
        }
    }

    /// Nothing came of a photo that is out: it is the next one again.
    pub fn give_back(&mut self, c: FaceCandidate) {
        // One that left the list, or is turned otherwise now, is not put back in it.
        if self.no_longer_out(&c) {
            self.todo.push_front(c);
        }
    }

    /// Gives up on a photo that is out while this value lives.
    pub fn pass_over(&mut self, c: &FaceCandidate) {
        self.no_longer_out(c);
        self.skipped.insert(c.content_hash.clone());
    }

    /// Forgets a photo that is out: it changed or went, and the next refresh sees it as it is.
    pub fn let_go(&mut self, c: &FaceCandidate) {
        self.no_longer_out(c);
    }

    /// Whether `c` was out and is still in the list.
    fn no_longer_out(&mut self, c: &FaceCandidate) -> bool {
        let at = self.out.iter().position(|o| same(&o.candidate, c));
        at.is_some_and(|at| self.out.swap_remove(at).listed)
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

/// Whether two candidates are the same picture of the same asset: its date may be another since.
fn same(a: &FaceCandidate, b: &FaceCandidate) -> bool {
    a.asset_id == b.asset_id && a.content_hash == b.content_hash && a.orientation == b.orientation
}

fn chosen(c: &FaceCandidate) -> Chosen<'_> {
    Chosen {
        asset_id: &c.asset_id,
        content_hash: &c.content_hash,
        orientation: c.orientation,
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

/// How many photos of `lib` faces are looked for on: its images not in the trash.
pub fn candidates(reader: &IndexReader, lib: &LibraryId) -> Result<u64> {
    Ok(index::face_candidates(reader.conn(), lib)?.len() as u64)
}

impl Viewer {
    /// The id of the library called `slug`.
    pub fn library_id(&self, slug: &str) -> Result<LibraryId> {
        self.library(slug)
    }

    /// The version of `model` most of a library's photos were looked at under, when any were.
    pub fn face_version_kept(&self, lib: &LibraryId, model: FaceModel) -> Result<Option<String>> {
        let kinds = self.stores().derived_kinds(lib, &kind(model.name()))?;
        let most = kinds.into_iter().max_by_key(|(_, entries)| *entries);
        Ok(most.and_then(|(name, _)| name.strip_prefix(&kind("")).map(str::to_owned)))
    }

    /// Removes what was found on the photos of `slug` under every model
    /// version (each is found again), and says how many entries were removed.
    pub fn clear_faces(&self, slug: &str) -> Result<u32> {
        let lib = self.library(slug)?;
        Ok(self.stores().remove_derived_kinds(&lib, &kind(""))?)
    }

    /// Removes what `model` found on the photos of `lib` under each of its versions, and says how
    /// many entries were removed. What other models found stays.
    pub fn clear_faces_of(&self, lib: &LibraryId, model: FaceModel) -> Result<u32> {
        let of_it = kind(&format!("{}-", model.name()));
        Ok(self.stores().remove_derived_kinds(lib, &of_it)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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

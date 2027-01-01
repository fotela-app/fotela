//! What was found of each photo of one library, and the steps that find it: the fingerprint of its
//! tile, the comparing of its search vector with all others and the lining up of the nearest, and
//! the measuring of those that are in a group.
//!
//! What is found of a photo is one entry under `derived/`, by its content hash, written at once
//! after every change, so that a kill costs the photo in hand. Other photos are named in it by
//! content hash too, as a merge changes asset ids. The groups are worked out from the entries.

use super::choose::choose;
use super::rules::{self, Times};
use super::types::{By, Cluster, Group, Kind, Pair};
use crate::photo::{Chosen, Opened};
use crate::view::{ThumbSize, version_of};
use crate::{IndexReader, Result, Viewer};
use fotela_index::{self as index, Distinct, SimilarPhoto, Taken};
use fotela_media::similar::VERSION;
use fotela_media::similar::fingerprint::{Fingerprint, Fingerprints, fingerprints};
use fotela_media::similar::lineup::{Prepared, Whole, line_up, prepare};
use fotela_media::similar::quality::{Quality, measure};
use fotela_media::{ThumbError, developed_at_size};
use fotela_protocol::{ContentHash, LibraryId};
use fotela_store::{DerivedStore, VectorTable};
use serde::{Deserialize, Serialize};
use std::cmp::Reverse;
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// About how long one call of [`LibrarySimilar::compare`] takes.
const PART: Duration = Duration::from_millis(100);
/// How many photos are compared with the library at once.
const BLOCK: usize = 1000;
/// How many of the photos with the nearest vectors are lined up with each.
const NEAREST: usize = 50;
/// A library whose vectors take at most this many bytes has them read once and held.
const HELD_AT_MOST: usize = 256 << 20;
/// How many vectors a block is compared with between two looks at the clock.
const CHUNK: usize = 256;
/// The time within which shots can be similar. `rules::shots` holds to the same limit and goes
/// through the pairs found here, so the two change together.
const SHOTS_WITHIN_SECONDS: i64 = 60;

/// The score from which two shots are alike, for the model of this identity. Measured for one
/// model only.
pub fn near_limit(identity: &str) -> Option<f32> {
    identity.starts_with("eg2q8-").then_some(0.92)
}

/// A group there is something to ask about, with the pairs of it a decision holds together.
type Unsettled = (Cluster, Vec<(usize, usize)>);

/// What one call did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Did {
    /// A photo is finished.
    One,
    /// A part of one.
    Part,
    /// Nothing is left of this step.
    Nothing,
}

/// How far the library is, each pair as (done, of all).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Counts {
    /// Those passed over are done.
    pub fingerprints: (u64, u64),
    /// Those compared, those without a vector and those passed over are done.
    pub compared: (u64, u64),
    /// Of the photos in groups, as far as groups are known.
    pub measured: (u64, u64),
    /// Photos no picture could be made of.
    pub passed_over: u64,
    /// Without those passed over.
    pub without_vector: u64,
}

/// What was found of one photo.
#[derive(Debug, Clone, PartialEq)]
struct Entry {
    orientation: Option<u32>,
    /// None of a flat picture.
    prints: Option<Fingerprints>,
    /// The photos its fingerprint matched.
    same: Vec<ContentHash>,
    compared: Option<Compared>,
    quality: Option<Measured>,
}

#[derive(Debug, Clone, PartialEq)]
struct Compared {
    /// The identity of the vectors it was compared by.
    model: String,
    /// The photos it lined up with, and which side shows the whole, this photo being the first.
    lined_up: Vec<(ContentHash, Whole)>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Measured {
    /// The original cannot be decoded.
    None,
    Of(Quality),
}

/// An [`Entry`] as it is kept.
#[derive(Serialize, Deserialize)]
struct Written {
    orientation: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    prints: Option<[String; 2]>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    flat: bool,
    #[serde(default)]
    same: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    compared: Option<WrittenCompared>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    quality: Option<Measured>,
}

#[derive(Serialize, Deserialize)]
struct WrittenCompared {
    model: String,
    lined_up: Vec<(String, Whole)>,
}

fn hex(print: &Fingerprint) -> String {
    print.as_bytes().iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(text: &str) -> Option<Fingerprint> {
    let mut bytes = [0; 32];
    if text.len() != 64 || !text.is_ascii() {
        return None;
    }
    for (i, byte) in bytes.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&text[2 * i..2 * i + 2], 16).ok()?;
    }
    Some(Fingerprint::from_bytes(bytes))
}

impl Entry {
    fn encode(&self) -> Vec<u8> {
        let written = Written {
            orientation: self.orientation,
            prints: self.prints.map(|p| [hex(&p.plain), hex(&p.mirrored)]),
            flat: self.prints.is_none(),
            same: self.same.iter().map(|h| h.as_str().to_owned()).collect(),
            compared: self.compared.as_ref().map(|c| WrittenCompared {
                model: c.model.clone(),
                lined_up: c.lined_up.iter().map(|(h, whole)| (h.as_str().to_owned(), *whole)).collect(),
            }),
            quality: self.quality.clone(),
        };
        serde_json::to_vec(&written).expect("an entry is plain data")
    }

    /// `None` when it does not parse.
    fn decode(bytes: &[u8]) -> Option<Entry> {
        let written: Written = serde_json::from_slice(bytes).ok()?;
        let prints = match written.prints {
            Some([plain, mirrored]) => Some(Fingerprints {
                plain: unhex(&plain)?,
                mirrored: unhex(&mirrored)?,
            }),
            None if written.flat => None,
            None => return None,
        };
        let hash = |text: &String| ContentHash::parse(text).ok();
        let compared = match written.compared {
            Some(c) => Some(Compared {
                model: c.model,
                lined_up: c
                    .lined_up
                    .iter()
                    .map(|(h, whole)| Some((hash(h)?, *whole)))
                    .collect::<Option<_>>()?,
            }),
            None => None,
        };
        Some(Entry {
            orientation: written.orientation,
            prints,
            same: written.same.iter().map(hash).collect::<Option<_>>()?,
            compared,
            quality: written.quality,
        })
    }

    /// Takes out what it says of `of`, and says whether it said anything.
    fn forget(&mut self, of: &ContentHash) -> bool {
        let before = self.same.len();
        self.same.retain(|h| h != of);
        let mut said = self.same.len() != before;
        if let Some(compared) = &mut self.compared {
            let before = compared.lined_up.len();
            compared.lined_up.retain(|(h, _)| h != of);
            said |= compared.lined_up.len() != before;
        }
        said
    }
}

/// Vectors held in memory, by their slot in the table. A slot is never used again, so what is held
/// for one stays right.
#[derive(Default)]
struct Vectors {
    rows: HashMap<u32, usize>,
    data: Vec<f32>,
    dim: usize,
}

impl Vectors {
    fn get(&self, slot: u32) -> Option<&[f32]> {
        let row = *self.rows.get(&slot)?;
        Some(&self.data[row * self.dim..(row + 1) * self.dim])
    }

    /// Reads those of `slots` that are not held.
    fn hold(&mut self, table: &VectorTable, slots: impl Iterator<Item = u32>) -> Result<()> {
        let missing: Vec<u32> = slots.filter(|s| !self.rows.contains_key(s)).collect();
        if missing.is_empty() {
            return Ok(());
        }
        self.dim = usize::from(table.space().dim());
        table.scan(&missing, |slot, vector| {
            self.rows.insert(slot, self.rows.len());
            self.data.extend_from_slice(vector);
        })?;
        Ok(())
    }
}

/// The product of two vectors, which for unit ones is how alike they are. Sixteen running sums let
/// the compiler use the processor's wide registers.
fn dot(a: &[f32], b: &[f32]) -> f32 {
    let (a, a_rest) = a.as_chunks::<16>();
    let (b, b_rest) = b.as_chunks::<16>();
    let mut sums = [0f32; 16];
    for (x, y) in a.iter().zip(b) {
        for i in 0..16 {
            sums[i] += x[i] * y[i];
        }
    }
    sums.iter().sum::<f32>() + a_rest.iter().zip(b_rest).map(|(x, y)| x * y).sum::<f32>()
}

/// Photos being compared with the library.
struct Block {
    /// The photos of the block still to be lined up, each with its nearest.
    queries: VecDeque<Query>,
    /// Every photo that had a vector when the block began, with its slot.
    candidates: Vec<(ContentHash, u32)>,
    /// How many of the candidates the block has been compared with.
    scanned: usize,
    /// The photo being lined up.
    hand: Option<Hand>,
}

struct Query {
    hash: ContentHash,
    slot: u32,
    vector: Vec<f32>,
    /// The nearest so far, the nearest first: the score and the place in the candidates.
    best: Vec<(f32, usize)>,
}

impl Query {
    fn offer(&mut self, score: f32, candidate: usize) {
        let at = self.best.partition_point(|&(other, _)| other >= score);
        if at < NEAREST {
            self.best.truncate(NEAREST - 1);
            self.best.insert(at, (score, candidate));
        }
    }
}

struct Hand {
    hash: ContentHash,
    slot: u32,
    /// None when its tile is not there, and then nothing is lined up.
    own: Option<Prepared>,
    todo: VecDeque<ContentHash>,
    found: Vec<(ContentHash, Whole)>,
}

/// What was found of one library's photos.
pub struct LibrarySimilar {
    library_id: LibraryId,
    kind: String,
    /// The photos similar ones are looked for of, as last read, in the order they came.
    photos: Arc<Vec<SimilarPhoto>>,
    /// Where each is in `photos`, by its content hash.
    places: HashMap<ContentHash, usize>,
    entries: HashMap<ContentHash, Entry>,
    /// Photos no picture could be made of. They are not looked at again while this value lives.
    passed: HashSet<ContentHash>,
    /// Of each photo that left the list since this value was made, what `fingerprinted` was then.
    left: HashMap<ContentHash, u64>,
    /// How many photos were fingerprinted since this value was made.
    fingerprinted: u64,
    /// Whether the list was read once.
    listed: bool,
    /// The places of the photos to fingerprint, in order.
    todo: VecDeque<usize>,
    /// Photos found without a kept tile, which wait until the others are done.
    later: HashSet<ContentHash>,
    /// Photos left only because no thumbnail was to be made.
    lacking: HashSet<ContentHash>,
    table: Option<Arc<VectorTable>>,
    vectors: Vectors,
    block: Option<Block>,
    /// The decisions that photos stay together, as last read.
    sets: Vec<Distinct>,
    /// What [`LibrarySimilar::groups`] was last given.
    near_limit: Option<f32>,
    /// Photos of groups still to be measured.
    unmeasured: VecDeque<ContentHash>,
    /// Photos that could not be measured, for a reason that may not last.
    unmeasurable: HashSet<ContentHash>,
    /// Whether the groups may have changed since `unmeasured` was filled.
    stale: bool,
}

impl LibrarySimilar {
    /// Nothing is read until [`LibrarySimilar::refresh`].
    pub fn new(library_id: LibraryId) -> Self {
        LibrarySimilar {
            library_id,
            kind: format!("similar-v{VERSION}"),
            photos: Arc::default(),
            places: HashMap::new(),
            entries: HashMap::new(),
            passed: HashSet::new(),
            left: HashMap::new(),
            fingerprinted: 0,
            listed: false,
            todo: VecDeque::new(),
            later: HashSet::new(),
            lacking: HashSet::new(),
            table: None,
            vectors: Vectors::default(),
            block: None,
            sets: Vec::new(),
            near_limit: None,
            unmeasured: VecDeque::new(),
            unmeasurable: HashSet::new(),
            stale: false,
        }
    }

    /// Reads the list again and the entries not known yet. `table`: the vectors that can be used
    /// now. True when groups may differ.
    pub fn refresh(&mut self, viewer: &Viewer, reader: &IndexReader, table: Option<&Arc<VectorTable>>) -> Result<bool> {
        let fresh = index::similar_photos(reader.conn(), &self.library_id)?;
        let sets = index::distinct_sets(reader.conn(), &self.library_id)?;
        let same_table = match (&self.table, table) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (a, b) => a.is_none() && b.is_none(),
        };
        if !same_table {
            self.table = table.cloned();
            self.vectors = Vectors::default();
            self.block = None;
        }
        let mut changed = !same_table || fresh != *self.photos || sets != self.sets;
        self.sets = sets;
        self.photos = Arc::new(fresh);
        let photos = Arc::clone(&self.photos);
        self.places = photos.iter().enumerate().map(|(i, p)| (p.content_hash.clone(), i)).collect();

        // An entry of a photo that went, or that is now turned otherwise, is let go.
        let before = self.entries.len();
        let places = &self.places;
        let (left, fingerprinted) = (&mut self.left, self.fingerprinted);
        self.entries.retain(|hash, entry| match places.get(hash) {
            Some(&i) => photos[i].orientation == entry.orientation,
            None => {
                left.insert(hash.clone(), fingerprinted);
                false
            }
        });
        changed |= self.entries.len() != before;
        self.passed.retain(|hash| places.contains_key(hash));
        self.later.retain(|hash| places.contains_key(hash));
        self.lacking.retain(|hash| places.contains_key(hash));
        self.unmeasurable.retain(|hash| places.contains_key(hash));

        for photo in photos.iter() {
            let hash = &photo.content_hash;
            if self.entries.contains_key(hash) || self.passed.contains(hash) {
                continue;
            }
            let stored = viewer.stores().get_derived(&self.library_id, &self.kind, hash)?;
            if let Some(entry) = stored.as_deref().and_then(Entry::decode)
                && entry.orientation == photo.orientation
            {
                let missed = self.listed && self.left.get(hash) != Some(&self.fingerprinted);
                self.entries.insert(hash.clone(), entry);
                if missed {
                    self.catch_up(viewer, reader, hash)?;
                }
                changed = true;
            }
            self.left.remove(hash);
        }
        self.listed = true;

        // The newest first, and after them those already found without a tile.
        let waiting = |i: &usize| {
            let hash = &photos[*i].content_hash;
            !(self.entries.contains_key(hash) || self.passed.contains(hash) || self.lacking.contains(hash))
        };
        let (last, first): (Vec<usize>, Vec<usize>) = (0..photos.len())
            .rev()
            .filter(waiting)
            .partition(|&i| self.later.contains(&photos[i].content_hash));
        self.todo = first.into_iter().chain(last).collect();
        self.stale |= changed;
        Ok(changed)
    }

    /// A photo that comes back, out of the trash say, was not there when others were looked at:
    /// its fingerprint is compared with all again, and its vector in its turn.
    fn catch_up(&mut self, viewer: &Viewer, reader: &IndexReader, hash: &ContentHash) -> Result<()> {
        let same = self.same_as(hash, self.entries[hash].prints.as_ref());
        if let Some(entry) = self.entries.get_mut(hash) {
            entry.same = same;
            entry.compared = None;
        }
        self.write(viewer, reader, hash)
    }

    /// The photos with an entry whose fingerprint matches `prints`, which are those of `hash`.
    fn same_as(&self, hash: &ContentHash, prints: Option<&Fingerprints>) -> Vec<ContentHash> {
        let Some(prints) = prints else {
            return Vec::new();
        };
        let mut same: Vec<ContentHash> = self
            .entries
            .iter()
            .filter(|(other, e)| *other != hash && e.prints.is_some_and(|p| prints.same_picture(&p)))
            .map(|(other, _)| other.clone())
            .collect();
        same.sort_by(|a, b| a.as_str().cmp(b.as_str()));
        same
    }

    pub fn photos(&self) -> &Arc<Vec<SimilarPhoto>> {
        &self.photos
    }

    /// The slot of the photo's vector, when it has one that was made of it turned as it is.
    fn slot(&self, photo: &SimilarPhoto) -> Option<u32> {
        let slot = self.table.as_ref()?.get(&photo.content_hash)?;
        (u32::from(slot.orientation) == photo.orientation.unwrap_or(0)).then_some(slot.index)
    }

    /// What was compared under the model in use. With no vectors in use, what was compared stays.
    fn compared<'a>(&self, entry: &'a Entry) -> Option<&'a Compared> {
        let in_use = self.table.as_ref().map(|t| t.space().identity());
        entry.compared.as_ref().filter(|c| in_use.is_none_or(|i| c.model == i))
    }

    /// The slot to compare this photo by, when it is to be compared now.
    fn to_compare(&self, photo: &SimilarPhoto) -> Option<u32> {
        let entry = self.entries.get(&photo.content_hash)?;
        if self.compared(entry).is_some() {
            return None;
        }
        self.slot(photo)
    }

    pub fn counts(&self) -> Counts {
        let mut counts = Counts::default();
        let all = self.photos.len() as u64;
        counts.fingerprints.1 = all;
        counts.compared.1 = all;
        for photo in self.photos.iter() {
            let entry = self.entries.get(&photo.content_hash);
            if self.passed.contains(&photo.content_hash) {
                counts.passed_over += 1;
                counts.fingerprints.0 += 1;
                counts.compared.0 += 1;
                continue;
            }
            counts.fingerprints.0 += u64::from(entry.is_some());
            counts.measured.0 += u64::from(entry.is_some_and(|e| e.quality.is_some()));
            if self.slot(photo).is_none() {
                counts.without_vector += 1;
                counts.compared.0 += 1;
            } else {
                counts.compared.0 += u64::from(entry.is_some_and(|e| self.compared(e).is_some()));
            }
        }
        counts.measured.1 = counts.measured.0 + self.unmeasured.len() as u64;
        counts
    }

    /// Writes the entry of `hash`. A photo purged meanwhile keeps nothing.
    fn write(&mut self, viewer: &Viewer, reader: &IndexReader, hash: &ContentHash) -> Result<()> {
        let Some(entry) = self.entries.get(hash) else {
            return Ok(());
        };
        let stores = viewer.stores();
        stores.put_derived(&self.library_id, &self.kind, hash, &entry.encode())?;
        // Purged since it was listed: the purge removed what was there then, so this has to go as
        // well.
        if index::find_blob(reader.conn(), &self.library_id, hash)?.is_none() {
            let _ = stores.remove_derived(&self.library_id, hash);
            self.entries.remove(hash);
        }
        Ok(())
    }

    /// The kept tile of a photo, if it is of the photo as listed.
    fn tile(viewer: &Viewer, photo: &SimilarPhoto) -> Result<Option<Vec<u8>>> {
        let kept = viewer.kept_thumbnail(&photo.asset_id, ThumbSize::Tile, false)?;
        let version = version_of(photo.content_hash.as_str(), photo.orientation);
        Ok(kept.filter(|t| t.version == version).map(|t| t.bytes))
    }

    pub fn has_fingerprints_left(&self) -> bool {
        !self.todo.is_empty()
    }

    /// Photos left only because `make` was false.
    pub fn lacks_thumbnails(&self) -> bool {
        !self.lacking.is_empty()
    }

    /// Step 1 for the next photo. `make`: whether a missing thumbnail may be made and stored.
    pub fn fingerprint(&mut self, viewer: &Viewer, reader: &IndexReader, make: bool) -> Result<Did> {
        if make && !self.lacking.is_empty() {
            let photos = &self.photos;
            let back = (0..photos.len())
                .rev()
                .filter(|&i| self.lacking.contains(&photos[i].content_hash));
            self.todo.extend(back);
            self.lacking.clear();
        }
        let Some(at) = self.todo.pop_front() else {
            return Ok(Did::Nothing);
        };
        let did = self.fingerprint_at(viewer, reader, at, make);
        // One that failed, or whose original cannot be had now, is tried again after the others.
        if did.is_err() {
            self.todo.push_back(at);
        }
        did
    }

    fn fingerprint_at(&mut self, viewer: &Viewer, reader: &IndexReader, at: usize, make: bool) -> Result<Did> {
        let photos = Arc::clone(&self.photos);
        let photo = &photos[at];
        let hash = &photo.content_hash;
        let chosen = Chosen {
            asset_id: &photo.asset_id,
            content_hash: hash,
            orientation: photo.orientation,
        };
        let tile = match viewer.kept_thumbnail(&photo.asset_id, ThumbSize::Tile, false)? {
            Some(tile) => Some(tile),
            None if self.later.insert(hash.clone()) => {
                self.todo.push_back(at);
                return Ok(Did::Part);
            }
            None if !make => {
                self.lacking.insert(hash.clone());
                return Ok(Did::Part);
            }
            None => match viewer.open_photo(reader, chosen)? {
                Opened::Original(_) => viewer.thumbnail(&photo.asset_id, ThumbSize::Tile)?,
                Opened::Unreadable(_) => None,
                Opened::Gone => return Ok(Did::Part),
            },
        };
        // It changed since the list was read: the next refresh sees it as it is.
        let version = version_of(hash.as_str(), photo.orientation);
        if tile.as_ref().is_some_and(|t| t.version != version) || !chosen.is_now(reader)? {
            return Ok(Did::Part);
        }
        let picture = tile
            .filter(|t| !t.provisional)
            .and_then(|t| image::load_from_memory(&t.bytes).ok());
        let Some(picture) = picture else {
            self.passed.insert(hash.clone());
            self.stale = true;
            return Ok(Did::One);
        };
        let prints = fingerprints(&picture.into_rgb8());
        let same = self.same_as(hash, prints.as_ref());
        let entry = Entry {
            orientation: photo.orientation,
            prints,
            same,
            compared: None,
            quality: None,
        };
        self.entries.insert(hash.clone(), entry);
        self.fingerprinted += 1;
        self.write(viewer, reader, hash)?;
        // What others said of it was said of the picture as it was before.
        let stale: Vec<ContentHash> = self
            .entries
            .iter_mut()
            .filter_map(|(other, e)| (other != hash && e.forget(hash)).then(|| other.clone()))
            .collect();
        for other in stale {
            self.write(viewer, reader, &other)?;
        }
        self.stale = true;
        Ok(Did::One)
    }

    /// Whether [`LibrarySimilar::compare`] or [`LibrarySimilar::measure`] has something to do.
    pub fn has_comparing_left(&self) -> bool {
        self.block.is_some()
            || self.stale
            || !self.unmeasured.is_empty()
            || self.photos.iter().any(|p| self.to_compare(p).is_some())
    }

    /// The next part of steps 2 and 3, about a tenth of a second on `threads` threads.
    pub fn compare(&mut self, viewer: &Viewer, reader: &IndexReader, threads: usize) -> Result<Did> {
        let begun = Instant::now();
        let Some(table) = self.table.clone() else {
            return Ok(Did::Nothing);
        };
        let mut block = match self.block.take() {
            Some(block) => block,
            None => match self.next_block(&table)? {
                Some(block) => block,
                None => return Ok(Did::Nothing),
            },
        };
        let did = self.go_on(viewer, reader, &table, &mut block, threads.max(1), begun);
        if block.hand.is_some() || !block.queries.is_empty() {
            self.block = Some(block);
        }
        did
    }

    /// Whether the vectors of the library are few enough to hold.
    fn holds(table: &VectorTable) -> bool {
        table.len() * usize::from(table.space().dim()) * size_of::<f32>() <= HELD_AT_MOST
    }

    /// The next photos to compare, the newest first, and what they are compared with.
    fn next_block(&mut self, table: &VectorTable) -> Result<Option<Block>> {
        let chosen: Vec<(ContentHash, u32)> = self
            .photos
            .iter()
            .rev()
            .filter_map(|p| Some((p.content_hash.clone(), self.to_compare(p)?)))
            .take(BLOCK)
            .collect();
        if chosen.is_empty() {
            return Ok(None);
        }
        let mut read = Vectors::default();
        let held = if Self::holds(table) { &mut self.vectors } else { &mut read };
        held.hold(table, chosen.iter().map(|c| c.1))?;
        // A vector that does not read is gone from the table, and its photo is one without.
        let queries: VecDeque<Query> = chosen
            .into_iter()
            .filter_map(|(hash, slot)| {
                let vector = held.get(slot)?.to_vec();
                Some(Query {
                    hash,
                    slot,
                    vector,
                    best: Vec::new(),
                })
            })
            .collect();
        if queries.is_empty() {
            return Ok(None);
        }
        let candidates = self
            .photos
            .iter()
            .filter_map(|p| Some((p.content_hash.clone(), self.slot(p)?)))
            .collect();
        Ok(Some(Block {
            queries,
            candidates,
            scanned: 0,
            hand: None,
        }))
    }

    fn go_on(
        &mut self,
        viewer: &Viewer,
        reader: &IndexReader,
        table: &VectorTable,
        block: &mut Block,
        threads: usize,
        begun: Instant,
    ) -> Result<Did> {
        if block.scanned < block.candidates.len() {
            while block.scanned < block.candidates.len() && begun.elapsed() < PART {
                self.scan(table, block, threads)?;
            }
            return Ok(Did::Part);
        }
        if block.hand.is_none() {
            let Some(query) = block.queries.pop_front() else {
                return Ok(Did::Nothing);
            };
            block.hand = self.take_up(viewer, query, &block.candidates)?;
        }
        let Some(hand) = &mut block.hand else {
            return Ok(Did::Part);
        };
        while !hand.todo.is_empty() && begun.elapsed() < PART {
            self.line_up_some(viewer, hand, threads)?;
        }
        if !hand.todo.is_empty() {
            return Ok(Did::Part);
        }
        let Some(hand) = block.hand.take() else {
            return Ok(Did::Part);
        };
        // One that changed while it was in hand is compared again as it is now.
        if !self.is_still(&hand.hash, hand.slot) {
            return Ok(Did::Part);
        }
        if let Some(entry) = self.entries.get_mut(&hand.hash) {
            entry.compared = Some(Compared {
                model: table.space().identity().to_owned(),
                lined_up: hand.found,
            });
            self.write(viewer, reader, &hand.hash)?;
            self.stale = true;
        }
        Ok(Did::One)
    }

    /// Step 2: compares the block with the next candidates.
    fn scan(&mut self, table: &VectorTable, block: &mut Block, threads: usize) -> Result<()> {
        let from = block.scanned;
        let to = block.candidates.len().min(from + CHUNK);
        let candidates = &block.candidates;
        let mut read = Vectors::default();
        let held = if Self::holds(table) { &mut self.vectors } else { &mut read };
        held.hold(table, candidates[from..to].iter().map(|c| c.1))?;
        let rows: Vec<(usize, &[f32])> = (from..to).filter_map(|i| Some((i, held.get(candidates[i].1)?))).collect();
        let queries = block.queries.make_contiguous();
        let each = queries.len().div_ceil(threads).max(1);
        std::thread::scope(|scope| {
            for part in queries.chunks_mut(each) {
                let rows = &rows;
                scope.spawn(move || {
                    for query in part {
                        for &(i, vector) in rows {
                            if candidates[i].0 != query.hash {
                                query.offer(dot(&query.vector, vector), i);
                            }
                        }
                    }
                });
            }
        });
        block.scanned = to;
        Ok(())
    }

    /// Whether the photo is listed with an entry and the vector in this slot.
    fn is_still(&self, hash: &ContentHash, slot: u32) -> bool {
        self.entries.contains_key(hash) && self.places.get(hash).and_then(|&i| self.slot(&self.photos[i])) == Some(slot)
    }

    /// Which of a photo's nearest are to be lined up with it.
    fn take_up(&self, viewer: &Viewer, query: Query, candidates: &[(ContentHash, u32)]) -> Result<Option<Hand>> {
        if !self.is_still(&query.hash, query.slot) {
            return Ok(None);
        }
        let photo = &self.photos[self.places[&query.hash]];
        let entry = &self.entries[&query.hash];
        let todo = query
            .best
            .iter()
            .map(|&(_, i)| &candidates[i].0)
            .filter(|&other| {
                let (Some(&at), Some(theirs)) = (self.places.get(other), self.entries.get(other)) else {
                    return false;
                };
                // One that is not compared yet is taken all the same: this photo need not be among
                // its own nearest.
                let found = |c: &Compared| c.lined_up.iter().any(|(h, _)| *h == query.hash);
                let matched =
                    entry.same.contains(other) || theirs.same.contains(&query.hash) || self.compared(theirs).is_some_and(found);
                !matched
                    && rules::times(photo, &self.photos[at]) != Times::TwoShots
                    && developed_at_size(&photo.mime) == developed_at_size(&self.photos[at].mime)
            })
            .cloned()
            .collect::<VecDeque<_>>();
        let own = match todo.is_empty() {
            true => None,
            false => Self::tile(viewer, photo)?
                .and_then(|bytes| image::load_from_memory(&bytes).ok())
                .map(|tile| prepare(&tile.into_rgb8())),
        };
        Ok(Some(Hand {
            hash: query.hash,
            slot: query.slot,
            todo: if own.is_some() { todo } else { VecDeque::new() },
            own,
            found: Vec::new(),
        }))
    }

    /// Step 3: lines up the next few, one on each thread.
    fn line_up_some(&self, viewer: &Viewer, hand: &mut Hand, threads: usize) -> Result<()> {
        let Some(own) = &hand.own else {
            hand.todo.clear();
            return Ok(());
        };
        let count = hand.todo.len().min(threads);
        let mut tiles = Vec::with_capacity(count);
        for hash in hand.todo.iter().take(count) {
            if let Some(&at) = self.places.get(hash)
                && let Some(tile) = Self::tile(viewer, &self.photos[at])?
            {
                tiles.push((hash.clone(), tile));
            }
        }
        hand.todo.drain(..count);
        let found: Vec<(ContentHash, Whole)> = std::thread::scope(|scope| {
            let running: Vec<_> = tiles
                .into_iter()
                .map(|(hash, bytes)| {
                    scope.spawn(move || {
                        let tile = image::load_from_memory(&bytes).ok()?.into_rgb8();
                        Some((hash, line_up(own, &prepare(&tile))?.whole))
                    })
                })
                .collect();
            running
                .into_iter()
                .filter_map(|t| t.join().unwrap_or_else(|panic| std::panic::resume_unwind(panic)))
                .collect()
        });
        hand.found.extend(found);
        Ok(())
    }

    /// Measures the next photo that is in a group and was not. A DNG never is. Similar shots are
    /// among the groups by the limit [`LibrarySimilar::groups`] was last given.
    pub fn measure(&mut self, viewer: &Viewer, reader: &IndexReader) -> Result<Did> {
        // While some are noted, they are measured before the groups are gone through again.
        if self.unmeasured.is_empty() && self.stale {
            self.clusters(reader)?;
        }
        let Some(hash) = self.unmeasured.pop_front() else {
            return Ok(Did::Nothing);
        };
        let did = self.measure_one(viewer, reader, &hash);
        if did.is_err() {
            self.unmeasured.push_back(hash);
        }
        did
    }

    fn measure_one(&mut self, viewer: &Viewer, reader: &IndexReader, hash: &ContentHash) -> Result<Did> {
        let Some(&at) = self.places.get(hash) else {
            return Ok(Did::Part);
        };
        if !self.entries.get(hash).is_some_and(|e| e.quality.is_none()) {
            return Ok(Did::Part);
        }
        let photos = Arc::clone(&self.photos);
        let photo = &photos[at];
        let chosen = Chosen {
            asset_id: &photo.asset_id,
            content_hash: hash,
            orientation: photo.orientation,
        };
        let before = viewer.failed_reads();
        let measured = match viewer.open_photo(reader, chosen)? {
            Opened::Original(original) => match measure(original.reader, &original.mime, original.stored) {
                Ok(quality) => Some(Measured::Of(quality)),
                Err(e) => {
                    viewer.storage_answered_since(before)?;
                    // A missing decoder can come later; a file that does not decode stays so.
                    matches!(e, ThumbError::Decode(_)).then_some(Measured::None)
                }
            },
            Opened::Unreadable(_) => None,
            Opened::Gone => return Ok(Did::Part),
        };
        match measured {
            Some(measured) => {
                if let Some(entry) = self.entries.get_mut(hash) {
                    entry.quality = Some(measured);
                }
                self.write(viewer, reader, hash)?;
            }
            None => {
                self.unmeasurable.insert(hash.clone());
            }
        }
        Ok(Did::One)
    }

    /// The pairs of pictures that came out as the same one.
    fn pairs(&self) -> Vec<Pair> {
        let mut pairs = Vec::new();
        for (a, photo) in self.photos.iter().enumerate() {
            let Some(entry) = self.entries.get(&photo.content_hash) else {
                continue;
            };
            // A photo that is no longer listed, or whose entry is not there, is passed over.
            let other = |hash: &ContentHash| {
                let b = *self.places.get(hash)?;
                (b != a).then_some((b, self.entries.get(hash)?))
            };
            for (b, e) in entry.same.iter().filter_map(other) {
                if entry.prints.zip(e.prints).is_some_and(|(x, y)| x.same_picture(&y)) {
                    pairs.push(Pair {
                        a: a.min(b),
                        b: a.max(b),
                        by: By::Fingerprint,
                    });
                }
            }
            for (hash, whole) in self.compared(entry).into_iter().flat_map(|c| &c.lined_up) {
                let Some((b, _)) = other(hash) else {
                    continue;
                };
                let whole = match whole {
                    Whole::First if b < a => Whole::Second,
                    Whole::Second if b < a => Whole::First,
                    &whole => whole,
                };
                pairs.push(Pair {
                    a: a.min(b),
                    b: a.max(b),
                    by: By::LinedUp(whole),
                });
            }
        }
        pairs
    }

    /// The pairs of photos taken within a minute of each other whose vectors score `limit` or more.
    fn near(&mut self) -> Result<HashSet<(usize, usize)>> {
        let (Some(limit), Some(table)) = (self.near_limit, self.table.clone()) else {
            return Ok(HashSet::new());
        };
        let close: Vec<((usize, u32), (usize, u32))> = within_a_minute(&self.photos)
            .into_iter()
            .filter_map(|(a, b)| Some(((a, self.slot(&self.photos[a])?), (b, self.slot(&self.photos[b])?))))
            .collect();
        self.vectors.hold(&table, close.iter().flat_map(|&((_, x), (_, y))| [x, y]))?;
        Ok(close
            .into_iter()
            .filter(|&((_, x), (_, y))| {
                let both = self.vectors.get(x).zip(self.vectors.get(y));
                both.is_some_and(|(x, y)| dot(x, y) >= limit)
            })
            .map(|((a, _), (b, _))| (a, b))
            .collect())
    }

    /// Whether the photo's quality is still to be found, so that its group cannot be listed yet.
    fn is_to_measure(&self, photo: &SimilarPhoto) -> bool {
        let hash = &photo.content_hash;
        !developed_at_size(&photo.mime)
            && !self.passed.contains(hash)
            && !self.unmeasurable.contains(hash)
            && self.entries.get(hash).is_none_or(|e| e.quality.is_none())
    }

    /// The groups there is something to ask about, each with the pairs of it a decision holds
    /// together. What of them is to be measured is noted.
    fn clusters(&mut self, reader: &IndexReader) -> Result<Vec<Unsettled>> {
        let sets = index::distinct_sets(reader.conn(), &self.library_id)?;
        let near = self.near()?;
        let photos = &self.photos;
        let raws = rules::raw_pairs(photos);
        let mut clusters = rules::copies(photos, &self.pairs(), &raws);
        let shots = rules::shots(photos, &near, &clusters);
        clusters.extend(shots);
        let found: Vec<Unsettled> = clusters
            .into_iter()
            .filter_map(|cluster| {
                let ids: Vec<&str> = cluster.photos.iter().map(|&i| photos[i].asset_id.as_str()).collect();
                if rules::is_settled(&ids, &sets) {
                    return None;
                }
                let kept = rules::kept_with(&ids, &sets);
                let kept = kept
                    .into_iter()
                    .map(|(a, b)| (cluster.photos[a], cluster.photos[b]))
                    .collect();
                Some((cluster, kept))
            })
            .collect();
        let mut unmeasured: Vec<usize> = found
            .iter()
            .flat_map(|(c, _)| c.photos.iter().copied())
            .filter(|&i| self.is_to_measure(&photos[i]) && self.entries.contains_key(&photos[i].content_hash))
            .collect();
        unmeasured.sort_unstable_by_key(|&i| Reverse(i));
        unmeasured.dedup();
        self.unmeasured = unmeasured.into_iter().map(|i| photos[i].content_hash.clone()).collect();
        self.stale = false;
        Ok(found)
    }

    /// The groups to decide about, the newest import first. `near_limit`: the score from which two
    /// shots are alike; none: no similar shots.
    pub fn groups(&mut self, reader: &IndexReader, near_limit: Option<f32>) -> Result<Vec<Group>> {
        self.near_limit = near_limit;
        let found = self.clusters(reader)?;
        let photos = &self.photos;
        let quality = |i: usize| match &self.entries.get(&photos[i].content_hash)?.quality {
            Some(Measured::Of(quality)) => Some(quality.clone()),
            _ => None,
        };
        let mut groups = Vec::new();
        for (cluster, kept_with) in found {
            if cluster.photos.iter().any(|&i| self.is_to_measure(&photos[i])) {
                continue;
            }
            let ids: Vec<String> = cluster.photos.iter().map(|&i| photos[i].asset_id.clone()).collect();
            groups.push(Group {
                id: ids.iter().min().cloned().unwrap_or_default(),
                choices: choose(photos, &cluster, &quality),
                uncertain: rules::uncertain(&cluster, &kept_with, cluster.photos.iter().all(|&i| quality(i).is_some())),
                kept_with,
                decided: index::distinct_about(reader.conn(), &self.library_id, &ids)?,
                cluster,
            });
        }
        // The places are in the order the photos came.
        groups.sort_by_key(|g| (Reverse(g.cluster.photos.last().copied()), g.cluster.kind == Kind::Shots));
        Ok(groups)
    }
}

/// The pairs (the smaller place first) taken within [`SHOTS_WITHIN_SECONDS`]: between the two
/// instants when both have an offset, else between the two local times, as `rules` has it.
fn within_a_minute(photos: &[SimilarPhoto]) -> Vec<(usize, usize)> {
    let mut local: Vec<(i64, usize)> = Vec::new();
    let mut instants: Vec<(i64, usize)> = Vec::new();
    for (i, photo) in photos.iter().enumerate() {
        let Some(Taken { local: at, offset_min }) = photo.taken else {
            continue;
        };
        local.push((at.as_utc_seconds(), i));
        if let Some(offset) = offset_min {
            instants.push((at.as_utc_seconds() - i64::from(offset) * 60, i));
        }
    }
    let with_offset = |i: usize| photos[i].taken.is_some_and(|t| t.offset_min.is_some());
    let mut out = Vec::new();
    for (mut times, are_instants) in [(local, false), (instants, true)] {
        times.sort_unstable();
        for (n, &(t, a)) in times.iter().enumerate() {
            let later = times[n + 1..].iter().take_while(|(u, _)| u - t <= SHOTS_WITHIN_SECONDS);
            for &(_, b) in later {
                if are_instants || !(with_offset(a) && with_offset(b)) {
                    out.push((a.min(b), a.max(b)));
                }
            }
        }
    }
    out
}

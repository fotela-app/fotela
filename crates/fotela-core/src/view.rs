//! Looking at a data directory without changing its truth: what a server
//! needs to show a timeline.
//!
//! A [`Viewer`] holds the shared lock, so several can run side by side but
//! no writer can start while one is open. It never writes to `originals/`
//! or `meta/` and opens the index read-only; the only thing it creates is
//! thumbnails under `derived/`, which is a cache.

use crate::scan::ORIGINAL_MISSING;
use crate::{Borders, Env, Error, Instance, Landmarks, Looked, Position, Result};
pub use fotela_index::Collection;
use fotela_index::{self as index, Index, IndexFile, TimelineCursor};
use fotela_media::{THUMB_VERSION, ThumbError};
use fotela_protocol::{ContentHash, LibraryDoc, LibraryId, Timestamp};
use fotela_store::{BlobStore, DerivedStore, Stores};
use std::io::{Seek, SeekFrom};
use std::path::Path;
use std::sync::{Arc, Mutex, RwLock, RwLockReadGuard};
use std::time::{Duration, Instant};

/// The largest page [`Viewer::timeline`] hands out.
pub const MAX_PAGE: u32 = 500;

pub struct Viewer {
    /// Written only by [`Viewer::add_library`].
    store: RwLock<Stores>,
    /// One connection, shared: the queries here take microseconds.
    pub(crate) index: Mutex<Index>,
    /// Sorted by slug, as the instance keeps them; written only by [`Viewer::add_library`].
    libraries: RwLock<Vec<LibraryDoc>>,
    /// For [`Viewer::reader`].
    index_file: IndexFile,
    /// The border file, while place names are on.
    places: RwLock<Option<Arc<Borders>>>,
    /// The landmark file, while landmarks are on.
    landmarks: RwLock<Option<Arc<Landmarks>>>,
    /// `None` for a viewer beside a writer in the same process.
    _lock: Option<crate::dirlock::DirLock>,
}

/// A read-only connection to the index beside a [`Viewer`]'s ([`Viewer::reader`]).
pub struct IndexReader {
    index: Index,
    /// SQLite's `data_version` when [`IndexReader::changed`] last looked.
    seen: Option<i64>,
}

impl IndexReader {
    pub fn conn(&self) -> &rusqlite::Connection {
        self.index.conn()
    }

    /// Whether anything was committed to the index since this was last
    /// asked; true the first time.
    pub fn changed(&mut self) -> Result<bool> {
        let now: i64 = self
            .index
            .conn()
            .query_row("PRAGMA data_version", [], |r| r.get(0))
            .map_err(index::IndexError::from)?;
        Ok(self.seen.replace(now) != Some(now))
    }

    /// A library's face switch and model.
    pub fn face_settings(&self, lib: &LibraryId) -> Result<index::FaceSettings> {
        Ok(index::face_settings(self.index.conn(), lib)?)
    }

    /// The groups of similar photos kept together, the newest first: of each, the decisions that
    /// hold exactly its photos, in the order they were made.
    pub fn kept_groups(&self, lib: &LibraryId) -> Result<Vec<Vec<index::Distinct>>> {
        Ok(index::kept_groups(self.index.conn(), lib)?)
    }

    /// Every decision about the faces of a library's assets, those in the trash too.
    pub fn face_decisions(&self, lib: &LibraryId) -> Result<index::FaceDecisions> {
        Ok(index::face_decisions(self.index.conn(), lib)?)
    }

    /// Every face stored as matched to a person of the library.
    pub fn face_matches(&self, lib: &LibraryId) -> Result<Vec<index::FaceMatch>> {
        Ok(index::face_matches(self.index.conn(), lib)?)
    }

    /// Whether any is.
    pub fn has_face_matches(&self, lib: &LibraryId) -> Result<bool> {
        Ok(index::has_face_matches(self.index.conn(), lib)?)
    }

    /// At most `limit` positions to look up in the file `file`, of the assets after `after`.
    pub fn positions_to_look(&self, looked: Looked, file: &str, after: &str, limit: u32) -> Result<Vec<Position>> {
        Ok(index::positions_to_look(self.index.conn(), looked, file, after, limit)?)
    }

    /// How many positions are still to be looked up in the file `file`.
    pub fn positions_to_look_count(&self, looked: Looked, file: &str) -> Result<u64> {
        Ok(index::positions_to_look_count(self.index.conn(), looked, file)?)
    }

    /// Whether anything found in such a file is stored.
    pub fn has_looked(&self, looked: Looked) -> Result<bool> {
        Ok(index::has_looked(self.index.conn(), looked)?)
    }
}

/// The answer to "which of these does the library lack" ([`Viewer::hashes`]).
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize)]
pub struct HashReport {
    pub missing: Vec<ContentHash>,
    pub purged: Vec<ContentHash>,
    /// In the library's trash: an upload of it restores it.
    pub trashed: Vec<ContentHash>,
    /// Content the library has, with the asset that holds it (the one an upload of it would name
    /// in `Fotela-Asset`), so a client can tell which of its files is which asset.
    pub found: std::collections::BTreeMap<String, String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThumbSize {
    /// For a grid of tiles.
    Tile,
    /// For looking at one photo.
    Preview,
}

impl ThumbSize {
    /// The longer edge, in pixels.
    pub fn edge(self) -> u32 {
        match self {
            ThumbSize::Tile => fotela_media::TILE_EDGE,
            ThumbSize::Preview => fotela_media::PREVIEW_EDGE,
        }
    }

    pub fn from_edge(edge: u32) -> Option<Self> {
        [ThumbSize::Tile, ThumbSize::Preview].into_iter().find(|s| s.edge() == edge)
    }

    /// Where thumbnails of this size, turned this way, are cached.
    pub(crate) fn kind(self, orientation: Option<u32>) -> String {
        format!("thumb{}-v{THUMB_VERSION}-o{}", self.edge(), orientation.unwrap_or(0))
    }
}

/// A JPEG.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Thumb {
    pub bytes: Vec<u8>,
    /// Changes exactly when the bytes would: see [`TimelineItem::version`].
    pub version: String,
    /// Made without the picture's colour profile because the decoder at hand
    /// cannot hand one over. Not cached here, and not to be cached by anyone.
    pub provisional: bool,
}

/// What the caches beside the truth take, in bytes (see [`Viewer::cache_bytes`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CacheBytes {
    /// The index: its file, and SQLite's write-ahead log and shared memory beside it.
    pub index: u64,
    /// Everything under `derived/`: thumbnails, and the faces found where faces are on.
    pub derived: u64,
}

/// What `fotela status` says of a library, as far as the index knows it: all
/// but the count of journal segments. `journal_seq` is the last record the
/// index has applied, which is the journal's last once the writer committed.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct LibraryCounts {
    pub slug: String,
    pub library_id: String,
    pub name: String,
    pub assets: u64,
    pub trashed: u64,
    pub blobs: u64,
    pub bytes: u64,
    pub albums: u64,
    pub journal_seq: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct LibrarySummary {
    pub slug: String,
    pub name: String,
    /// Assets with a capture time, not counting the trash.
    pub dated: u64,
    /// Assets without one.
    pub undated: u64,
    /// Assets in the trash, not counting a guest's file left out: what a reader sees.
    pub trashed: u64,
    /// Assets in the trash, a guest's file left out included: what a writer's trash lists.
    pub trashed_with_waiting: u64,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct TimelineItem {
    pub id: String,
    /// Wall-clock capture time as recorded, `YYYY-MM-DDTHH:MM:SS`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub captured: Option<String>,
    pub mime: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Whether the asset has a video half (a Live Photo), served at `/o/<id>?role=live_video`.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub live_video: bool,
    /// Whether the asset is a favourite.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub favorite: bool,
    /// Whether a thumbnail can be made of this type at all.
    pub thumb: bool,
    /// Width over height as shown (turned upright), when the size is known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub aspect: Option<f64>,
    /// Names the thumbnail's content: it changes when the original, its
    /// recorded orientation or the way thumbnails are made does, and never
    /// otherwise, so an address carrying it can be cached forever.
    pub version: String,
}

/// A photo of a person.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct PersonItem {
    #[serde(flatten)]
    pub item: TimelineItem,
    /// Their faces on it, which `face.reject` takes out: nearly always one. Not
    /// `faces`, which a photo's detail has and which are everybody's.
    pub person_faces: Vec<index::PersonFace>,
}

/// A page of a person's photos.
#[derive(Debug)]
pub struct PersonPage {
    pub items: Vec<PersonItem>,
    pub next: Option<String>,
}

/// One of an asset's files, the primary unless another role was asked for,
/// opened for reading. Nothing above the store sees where it is.
pub struct Original {
    /// Positioned at the start of the file.
    pub reader: Box<dyn fotela_store::BlobRead>,
    /// Size in bytes, measured on the opened file.
    pub length: u64,
    /// The type recorded at import (decided by content).
    pub mime: String,
    /// The content hash, as text; names the bytes.
    pub content_hash: String,
    /// The file name it was imported under, if recorded.
    pub name: Option<String>,
}

impl std::fmt::Debug for Original {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Original")
            .field("length", &self.length)
            .field("mime", &self.mime)
            .field("content_hash", &self.content_hash)
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

/// An asset in the trash: what the timeline says of it, and when it goes.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct TrashItem {
    #[serde(flatten)]
    pub item: TimelineItem,
    /// When it was put in the trash, `YYYY-MM-DDTHH:MM:SSZ`.
    pub trashed_at: String,
    /// When an emptying may purge it: `trashed_at` plus [`crate::trash::RETENTION_DAYS`].
    pub kept_until: String,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct TrashPage {
    pub items: Vec<TrashItem>,
    /// Pass back as `after` for the next page. Absent on the last one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next: Option<String>,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct TimelinePage {
    pub items: Vec<TimelineItem>,
    /// Pass back as `after` for the next page. Absent on the last one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next: Option<String>,
}

/// An album with how many assets it holds and the first of them.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct AlbumSummary {
    pub album_id: String,
    pub title: String,
    pub count: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cover: Option<TimelineItem>,
    #[serde(skip)]
    pub shared: bool,
    #[serde(skip)]
    pub people: Vec<String>,
    /// The group ids the album is shown to (`album.grant_group`), sorted.
    #[serde(skip)]
    pub groups: Vec<String>,
    #[serde(skip)]
    pub changed_at: Option<String>,
    #[serde(skip)]
    pub changed_by: Option<String>,
}

/// An album shown to an account, and when it became shown to it.
#[derive(Debug, Clone, PartialEq)]
pub struct ShownAlbum {
    pub album: AlbumSummary,
    pub since: Option<String>,
}

/// What `Viewer::is_shown` asks about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shown<'a> {
    Album(&'a str),
    Asset(&'a str),
}

fn summary_of(a: index::AlbumRow) -> AlbumSummary {
    AlbumSummary {
        album_id: a.album_id,
        title: a.title,
        count: a.count,
        cover: a.cover.map(item_of),
        shared: a.shared,
        people: a.people,
        groups: a.groups,
        changed_at: a.changed_at,
        changed_by: a.changed_by,
    }
}

/// A tag with how many assets not in the trash carry it.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct TagSummary {
    pub name: String,
    pub count: u64,
}

/// Everything a thumbnail's bytes depend on: the original, how thumbnails
/// are made, and which way up the index says the picture goes. The last one
/// can change without the original changing, when a newer extractor reads
/// the orientation differently.
pub(crate) fn version_of(content_hash: &str, orientation: Option<u32>) -> String {
    format!(
        "{}-{THUMB_VERSION}-{}",
        &content_hash[..content_hash.len().min(8)],
        orientation.unwrap_or(0)
    )
}

/// What the timeline, a month and the trash say of one row.
pub(crate) fn item_of(r: index::TimelineRow) -> TimelineItem {
    TimelineItem {
        thumb: fotela_media::can_thumbnail(&r.mime),
        aspect: fotela_media::shown_aspect(&r.mime, r.width.zip(r.height), r.orientation, r.rotation),
        version: version_of(&r.content_hash, r.orientation),
        id: r.asset_id,
        captured: r.captured_local,
        mime: r.mime,
        duration_ms: r.duration_ms,
        name: r.original_name,
        live_video: r.live_video,
        favorite: r.favorite,
    }
}

fn parse_cursor(s: &str) -> Result<TimelineCursor> {
    let bad = || Error::Rejected(format!("{s:?} is not a timeline cursor"));
    let (ts, id) = s.split_once('.').ok_or_else(bad)?;
    let valid_id = !id.is_empty() && id.len() <= 64 && id.bytes().all(|b| b.is_ascii_alphanumeric());
    if !valid_id {
        return Err(bad());
    }
    Ok(TimelineCursor {
        sort_ts: ts.parse().map_err(|_| bad())?,
        asset_id: id.to_owned(),
    })
}

/// `YYYY-MM`, the month 01 to 12.
fn is_month(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 7
        && b[..4].iter().all(u8::is_ascii_digit)
        && b[4] == b'-'
        && matches!((b[5], b[6]), (b'0', b'1'..=b'9') | (b'1', b'0'..=b'2'))
}

fn parse_month_cursor(s: &str, month: &str) -> Result<index::MonthCursor> {
    let bad = || Error::Rejected(format!("{s:?} is not a month cursor"));
    let (at, id) = s.split_once('.').ok_or_else(bad)?;
    let valid_id = !id.is_empty() && id.len() <= 64 && id.bytes().all(|b| b.is_ascii_alphanumeric());
    let b = at.as_bytes();
    let shaped = b.len() == 19
        && b.iter().enumerate().all(|(i, c)| match i {
            4 | 7 => *c == b'-',
            10 => *c == b'T',
            13 | 16 => *c == b':',
            _ => c.is_ascii_digit(),
        });
    if !valid_id || !shaped || !at.starts_with(month) {
        return Err(bad());
    }
    Ok(index::MonthCursor {
        captured_local: at.to_owned(),
        asset_id: id.to_owned(),
    })
}

/// `s.<rank>.<asset_id>`, of a person's photos with the least sure first.
fn parse_unsure_cursor(s: &str) -> Result<index::UnsureCursor> {
    let bad = || Error::Rejected(format!("{s:?} is not a cursor of this order"));
    let rest = s.strip_prefix("s.").ok_or_else(bad)?;
    let (rank, id) = rest.split_once('.').ok_or_else(bad)?;
    if id.is_empty() || id.len() > 64 || !id.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return Err(bad());
    }
    Ok(index::UnsureCursor {
        rank: rank.parse().map_err(|_| bad())?,
        asset_id: id.to_owned(),
    })
}

/// `d.<captured_local>.<asset_id>` or `u.<sort_ts>.<asset_id>`.
fn parse_collection_cursor(s: &str) -> Result<index::CollectionCursor> {
    let bad = || Error::Rejected(format!("{s:?} is not a collection cursor"));
    let (kind, rest) = s.split_once('.').ok_or_else(bad)?;
    let (at, id) = rest.split_once('.').ok_or_else(bad)?;
    let valid_id = !id.is_empty() && id.len() <= 64 && id.bytes().all(|b| b.is_ascii_alphanumeric());
    if !valid_id {
        return Err(bad());
    }
    match kind {
        "d" => {
            let b = at.as_bytes();
            let shaped = b.len() == 19
                && b.iter().enumerate().all(|(i, c)| match i {
                    4 | 7 => *c == b'-',
                    10 => *c == b'T',
                    13 | 16 => *c == b':',
                    _ => c.is_ascii_digit(),
                });
            if !shaped {
                return Err(bad());
            }
            Ok(index::CollectionCursor::Dated {
                captured_local: at.to_owned(),
                asset_id: id.to_owned(),
            })
        }
        "u" => Ok(index::CollectionCursor::Undated {
            sort_ts: at.parse().map_err(|_| bad())?,
            asset_id: id.to_owned(),
        }),
        _ => Err(bad()),
    }
}

fn parse_trash_cursor(s: &str) -> Result<index::TrashCursor> {
    let bad = || Error::Rejected(format!("{s:?} is not a trash cursor"));
    let (at, id) = s.split_once('.').ok_or_else(bad)?;
    let valid_id = !id.is_empty() && id.len() <= 64 && id.bytes().all(|b| b.is_ascii_alphanumeric());
    if !valid_id || at.is_empty() || at.len() > 40 {
        return Err(bad());
    }
    Ok(index::TrashCursor {
        trashed_at: at.to_owned(),
        asset_id: id.to_owned(),
    })
}

/// Puts `new` in place of a published file in use: [`Viewer::replace_places`].
fn replace<T>(slot: &RwLock<Option<Arc<T>>>, new: Option<T>) -> bool {
    // The lock is released before the wait, so that nobody waits with this.
    let old = std::mem::replace(&mut *slot.write().unwrap(), new.map(Arc::new));
    let Some(mut old) = old else {
        return true;
    };
    let until = Instant::now() + Duration::from_secs(10);
    loop {
        match Arc::try_unwrap(old) {
            Ok(_closed) => return true,
            Err(still) if Instant::now() < until => old = still,
            Err(_) => return false,
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

impl Viewer {
    /// Fails if a writer holds the directory, and if the index is not up to
    /// date with the truth files: a viewer repairs nothing, and showing a
    /// stale index would show a library that does not exist.
    pub fn open(root: &Path, env: Env) -> Result<Self> {
        let instance = Instance::open_read_only(root, env)?;
        if let Some(why) = instance.index_lag()? {
            return Err(Error::Environment(format!(
                "the index is not up to date ({why}); run `fotela repair` first"
            )));
        }
        let index_file = instance.index_file().clone();
        let (store, index, libraries, lock) = instance.into_parts();
        Ok(Self {
            store: RwLock::new(store),
            index: Mutex::new(index.expect("checked by index_lag")),
            libraries: RwLock::new(libraries),
            index_file,
            places: RwLock::new(None),
            landmarks: RwLock::new(None),
            _lock: Some(lock),
        })
    }

    /// A viewer in the same process as the writer `instance`. Takes no lock (the
    /// process already holds the exclusive one) and has its own read-only index
    /// connection, so it sees each change once the writer has committed it.
    pub fn beside(instance: &Instance) -> Result<Self> {
        let durability = if instance.env.tuning.durable {
            fotela_store::Durability::Flush
        } else {
            fotela_store::Durability::Skip
        };
        let mut store = instance.store.beside(&instance.root, &instance.cache_dir, durability)?;
        store.share_vectors_with(&instance.store);
        let index = Index::open_read_only(instance.index_file())?
            .ok_or_else(|| Error::Environment("the index is missing or from another version".into()))?;
        Ok(Self {
            store: RwLock::new(store),
            index: Mutex::new(index),
            libraries: RwLock::new(instance.libraries.clone()),
            index_file: instance.index_file().clone(),
            places: RwLock::new(None),
            landmarks: RwLock::new(None),
            _lock: None,
        })
    }

    /// Read a library created after this viewer was opened, by the writer
    /// beside it (`Writer::run_mut`): its stores are opened, nothing is read
    /// or written, and every method then knows its slug. Its index rows are
    /// seen once the writer has committed them. Adding one it has is nothing.
    pub fn add_library(&self, doc: &LibraryDoc) {
        self.store.write().unwrap().open_library(doc);
        let mut libraries = self.libraries.write().unwrap();
        if !libraries.iter().any(|l| l.library_id == doc.library_id) {
            libraries.push(doc.clone());
            libraries.sort_by(|a, b| a.slug.cmp(&b.slug));
        }
    }

    /// The border file in use, if place names are on.
    pub fn places(&self) -> Option<Arc<Borders>> {
        self.places.read().unwrap().clone()
    }

    /// The landmark file in use, if landmarks are on.
    pub fn landmarks(&self) -> Option<Arc<Landmarks>> {
        self.landmarks.read().unwrap().clone()
    }

    /// Uses `new` from now on, or none. Returns once nobody reads the one before any more and it
    /// is closed (so that its file can be removed on Windows too), waiting 10 s at most: false
    /// when it is still being read then.
    pub fn replace_places(&self, new: Option<Borders>) -> bool {
        replace(&self.places, new)
    }

    /// [`Viewer::replace_places`] of the landmark file.
    pub fn replace_landmarks(&self, new: Option<Landmarks>) -> bool {
        replace(&self.landmarks, new)
    }

    /// The stores, for one call: never held across another call to this.
    pub(crate) fn stores(&self) -> RwLockReadGuard<'_, Stores> {
        self.store.read().unwrap()
    }

    /// Bytes free for thumbnails and what else is made from the photos; `None` where that is not
    /// known (not Unix).
    pub fn derived_space(&self) -> Result<Option<u64>> {
        Ok(self.stores().derived_space()?.map(|(free, _)| free))
    }

    /// A read-only connection to the index of its own, for work that runs
    /// beside the requests (finding faces) and must not hold up theirs.
    pub fn reader(&self) -> Result<IndexReader> {
        let index = Index::open_read_only(&self.index_file)?
            .ok_or_else(|| Error::Environment("the index is missing or from another version".into()))?;
        Ok(IndexReader { index, seen: None })
    }

    /// The assets of `slug` carrying the tag whose folded form is `fold`, not counting the trash.
    pub(crate) fn assets_tagged(&self, slug: &str, fold: &str) -> Result<Vec<index::TaggedAsset>> {
        let lib = &self.library(slug)?;
        Ok(index::assets_tagged(self.index.lock().unwrap().conn(), lib, fold)?)
    }

    pub(crate) fn library(&self, slug: &str) -> Result<LibraryId> {
        self.libraries
            .read()
            .unwrap()
            .iter()
            .find(|l| l.slug.as_str() == slug)
            .map(|l| l.library_id.clone())
            .ok_or_else(|| Error::Rejected(format!("no library {slug:?}")))
    }

    pub fn libraries(&self) -> Result<Vec<LibrarySummary>> {
        let libraries = self.libraries.read().unwrap().clone();
        let ix = self.index.lock().unwrap();
        let mut out = Vec::new();
        for lib in &libraries {
            let (dated, undated) = index::timeline_counts(ix.conn(), &lib.library_id)?;
            // A guest's file left out is a writer's business: a reader's count leaves it out.
            let trashed = index::trash_count(ix.conn(), &lib.library_id, false)?;
            let trashed_with_waiting = index::trash_count(ix.conn(), &lib.library_id, true)?;
            out.push(LibrarySummary {
                slug: lib.slug.to_string(),
                name: lib.name.clone(),
                dated,
                undated,
                trashed,
                trashed_with_waiting,
            });
        }
        Ok(out)
    }

    /// What the caches take (see [`CacheBytes`]). Walks `derived/`, which is
    /// slow on a large library: not for every request, and not on an async runtime.
    pub fn cache_bytes(&self) -> CacheBytes {
        let index = ["", "-wal", "-shm"]
            .into_iter()
            .filter_map(|suffix| {
                let mut path = self.index_file.path().as_os_str().to_owned();
                path.push(suffix);
                std::fs::metadata(path).ok()
            })
            .map(|meta| meta.len())
            .sum();
        let derived = self.store.read().unwrap().derived_bytes();
        CacheBytes { index, derived }
    }

    /// What `fotela status` says of each library, from the index alone (see [`LibraryCounts`]).
    pub fn library_counts(&self) -> Result<Vec<LibraryCounts>> {
        let libraries = self.libraries.read().unwrap().clone();
        let ix = self.index.lock().unwrap();
        let mut out = Vec::new();
        for lib in &libraries {
            let counts = index::counts(ix.conn(), &lib.library_id)?;
            out.push(LibraryCounts {
                slug: lib.slug.to_string(),
                library_id: lib.library_id.to_string(),
                name: lib.name.clone(),
                assets: counts.assets,
                trashed: counts.trashed,
                blobs: counts.blobs,
                bytes: counts.bytes,
                albums: counts.albums,
                journal_seq: counts.applied_seq,
            });
        }
        Ok(out)
    }

    /// One page, newest first. `undated` selects the assets with no capture
    /// time, which are listed apart from the timeline proper.
    pub fn timeline(&self, slug: &str, undated: bool, after: Option<&str>, limit: u32) -> Result<TimelinePage> {
        let lib = &self.library(slug)?;
        let after = after.map(parse_cursor).transpose()?;
        let limit = limit.clamp(1, MAX_PAGE);
        // One row more than asked for tells whether there is a next page.
        let mut rows = index::timeline(self.index.lock().unwrap().conn(), lib, undated, after.as_ref(), limit + 1)?;
        let more = rows.len() > limit as usize;
        rows.truncate(limit as usize);
        let next = rows
            .last()
            .filter(|_| more)
            .map(|last| format!("{}.{}", last.sort_ts, last.asset_id));
        let items = rows.into_iter().map(item_of).collect();
        Ok(TimelinePage { items, next })
    }

    /// The months of the dated timeline of `slug`, newest first, with their counts.
    pub fn months(&self, slug: &str) -> Result<Vec<index::MonthCount>> {
        let lib = &self.library(slug)?;
        Ok(index::months(self.index.lock().unwrap().conn(), lib)?)
    }

    /// One page of one month (`YYYY-MM`) of the dated timeline, newest first by the wall clock.
    pub fn month(&self, slug: &str, month: &str, after: Option<&str>, limit: u32) -> Result<TimelinePage> {
        let lib = &self.library(slug)?;
        if !is_month(month) {
            return Err(Error::Rejected(format!("{month:?} is not a month (YYYY-MM)")));
        }
        let after = after.map(|s| parse_month_cursor(s, month)).transpose()?;
        let limit = limit.clamp(1, MAX_PAGE);
        let mut rows = index::month(self.index.lock().unwrap().conn(), lib, month, after.as_ref(), limit + 1)?;
        let more = rows.len() > limit as usize;
        rows.truncate(limit as usize);
        let next = rows
            .last()
            .filter(|_| more)
            .map(|last| format!("{}.{}", last.captured_local.as_deref().unwrap_or_default(), last.asset_id));
        let items = rows.into_iter().map(item_of).collect();
        Ok(TimelinePage { items, next })
    }

    /// Whether `which` can be asked about: an album or a person the library lacks, or whose id
    /// cannot be one, cannot.
    pub(crate) fn has_collection(&self, lib: &LibraryId, which: &Collection) -> Result<bool> {
        let (Collection::Album(id) | Collection::Person(id)) = which else {
            return Ok(true);
        };
        if !fotela_protocol::journal::valid_id(id) {
            return Ok(false);
        }
        let ix = self.index.lock().unwrap();
        Ok(match which {
            Collection::Person(_) => index::has_person(ix.conn(), lib, id)?,
            _ => index::has_album(ix.conn(), lib, id)?,
        })
    }

    /// One page of a collection of `slug`: dated before undated, newest first.
    /// `None` for an album the library does not have; a tag nobody carries is an empty page.
    pub fn collection(&self, slug: &str, which: &Collection, after: Option<&str>, limit: u32) -> Result<Option<TimelinePage>> {
        let lib = &self.library(slug)?;
        self.collection_in(lib, which, after, limit)
    }

    /// One page of the photos of a person of `slug`, each with the faces on it that are theirs: in
    /// the order of [`Viewer::collection`], or with `unsure` those matched with the least similarity
    /// first and those somebody named last. `None` for a person the library does not have.
    pub fn person_photos(
        &self,
        slug: &str,
        person_id: &str,
        unsure: bool,
        after: Option<&str>,
        limit: u32,
    ) -> Result<Option<PersonPage>> {
        let lib = &self.library(slug)?;
        let which = Collection::Person(person_id.to_owned());
        let page = if unsure {
            let after = after.map(parse_unsure_cursor).transpose()?;
            let limit = limit.clamp(1, MAX_PAGE);
            if !self.has_collection(lib, &which)? {
                return Ok(None);
            }
            let mut rows =
                index::person_unsure_first(self.index.lock().unwrap().conn(), lib, person_id, after.as_ref(), limit + 1)?;
            let more = rows.len() > limit as usize;
            rows.truncate(limit as usize);
            let next = rows
                .last()
                .filter(|_| more)
                .map(|(_, c)| format!("s.{}.{}", c.rank, c.asset_id));
            Some(TimelinePage {
                items: rows.into_iter().map(|(row, _)| item_of(row)).collect(),
                next,
            })
        } else {
            self.collection_in(lib, &which, after, limit)?
        };
        let Some(TimelinePage { items, next }) = page else {
            return Ok(None);
        };
        let ids: Vec<String> = items.iter().map(|i| i.id.clone()).collect();
        let mut faces = index::person_faces_on(self.index.lock().unwrap().conn(), person_id, &ids)?;
        let items = items
            .into_iter()
            .map(|item| PersonItem {
                person_faces: faces.remove(&item.id).unwrap_or_default(),
                item,
            })
            .collect();
        Ok(Some(PersonPage { items, next }))
    }

    fn collection_in(
        &self,
        lib: &LibraryId,
        which: &Collection,
        after: Option<&str>,
        limit: u32,
    ) -> Result<Option<TimelinePage>> {
        let after = after.map(parse_collection_cursor).transpose()?;
        let limit = limit.clamp(1, MAX_PAGE);
        if !self.has_collection(lib, which)? {
            return Ok(None);
        }
        let mut rows = index::collection(self.index.lock().unwrap().conn(), lib, which, after.as_ref(), limit + 1)?;
        let more = rows.len() > limit as usize;
        rows.truncate(limit as usize);
        let next = rows.last().filter(|_| more).map(|last| match &last.captured_local {
            Some(at) => format!("d.{at}.{}", last.asset_id),
            None => format!("u.{}.{}", last.sort_ts, last.asset_id),
        });
        let items = rows.into_iter().map(item_of).collect();
        Ok(Some(TimelinePage { items, next }))
    }

    /// One album by id, from any library. `None` when there is none.
    pub fn album_by_id(&self, album_id: &str) -> Result<Option<AlbumSummary>> {
        let found = index::album_by_id(self.index.lock().unwrap().conn(), album_id)?;
        Ok(found.map(|(_, a)| summary_of(a)))
    }

    /// The library of an album. `None` when there is no such album.
    pub fn album_library(&self, album_id: &str) -> Result<Option<LibraryId>> {
        Ok(index::album_library(self.index.lock().unwrap().conn(), album_id)?)
    }

    /// A page of one album, in the order and with the cursors of [`Viewer::collection`].
    /// `None` when there is no such album.
    pub fn album_page(&self, album_id: &str, after: Option<&str>, limit: u32) -> Result<Option<TimelinePage>> {
        let Some(lib) = self.album_library(album_id)? else {
            return Ok(None);
        };
        self.collection_in(&lib, &Collection::Album(album_id.to_string()), after, limit)
    }

    /// The albums shown to an account, across libraries, by title (as the index orders them).
    pub fn shown_albums(&self, account_id: &str) -> Result<Vec<AlbumSummary>> {
        let rows = index::shown_albums(self.index.lock().unwrap().conn(), account_id)?;
        Ok(rows.into_iter().map(|(_, a)| summary_of(a)).collect())
    }

    /// The albums shown to an account in `groups` (and not left by it), across libraries, by
    /// title; with each the time it became shown to the account (RFC 3339, as the journal
    /// writes it).
    pub fn shown_albums_to(&self, account_id: &str, groups: &[String]) -> Result<Vec<ShownAlbum>> {
        let rows = index::shown_albums_to(self.index.lock().unwrap().conn(), account_id, groups)?;
        Ok(rows
            .into_iter()
            .map(|(_, a, since)| ShownAlbum {
                album: summary_of(a),
                since,
            })
            .collect())
    }

    /// Whether the album, or the asset, is shown to the account.
    pub fn is_shown(&self, account_id: &str, what: Shown<'_>) -> Result<bool> {
        self.is_shown_to(account_id, &[], what)
    }

    /// Whether the album, or the asset, is shown to the account in `groups`.
    pub fn is_shown_to(&self, account_id: &str, groups: &[String], what: Shown<'_>) -> Result<bool> {
        let index = self.index.lock().unwrap();
        Ok(match what {
            Shown::Album(id) => index::album_shown_to(index.conn(), id, account_id, groups)?,
            Shown::Asset(id) => index::asset_shown_to(index.conn(), id, account_id, groups)?,
        })
    }

    /// Every id of the collection, in the order of [`Viewer::collection`]. `None` as there.
    pub fn collection_ids(&self, slug: &str, which: &Collection) -> Result<Option<Vec<String>>> {
        let lib = &self.library(slug)?;
        if !self.has_collection(lib, which)? {
            return Ok(None);
        }
        Ok(Some(index::collection_ids(self.index.lock().unwrap().conn(), lib, which)?))
    }

    /// The albums of `slug`, by title.
    pub fn albums(&self, slug: &str) -> Result<Vec<AlbumSummary>> {
        let lib = &self.library(slug)?;
        let rows = index::albums(self.index.lock().unwrap().conn(), lib)?;
        Ok(rows.into_iter().map(summary_of).collect())
    }

    /// The tags of `slug` that some asset not in the trash carries.
    pub fn tags(&self, slug: &str) -> Result<Vec<TagSummary>> {
        let lib = &self.library(slug)?;
        let rows = index::tags(self.index.lock().unwrap().conn(), lib)?;
        Ok(rows
            .into_iter()
            .map(|t| TagSummary {
                name: t.name,
                count: t.count,
            })
            .collect())
    }

    /// One page of the trash of `slug`, most recently trashed first; guests' waiting files that
    /// were left out only `with_waiting` (for the library's writers).
    pub fn trash(&self, slug: &str, after: Option<&str>, limit: u32, with_waiting: bool) -> Result<TrashPage> {
        let lib = &self.library(slug)?;
        let after = after.map(parse_trash_cursor).transpose()?;
        let limit = limit.clamp(1, MAX_PAGE);
        let mut rows = index::trash(
            self.index.lock().unwrap().conn(),
            lib,
            after.as_ref(),
            limit + 1,
            with_waiting,
        )?;
        let more = rows.len() > limit as usize;
        rows.truncate(limit as usize);
        let next = rows
            .last()
            .filter(|_| more)
            .map(|last| format!("{}.{}", last.trashed_at, last.row.asset_id));
        let mut items = Vec::new();
        for t in rows {
            let trashed_at = Timestamp::parse(&t.trashed_at)
                .ok_or_else(|| Error::Damaged(format!("the index holds a time that does not parse: {:?}", t.trashed_at)))?;
            let kept_until =
                Timestamp::from_unix_seconds(trashed_at.unix_seconds() + i64::from(crate::trash::RETENTION_DAYS) * 86_400);
            items.push(TrashItem {
                item: item_of(t.row),
                trashed_at: t.trashed_at,
                kept_until: kept_until.to_string(),
            });
        }
        Ok(TrashPage { items, next })
    }

    /// Those of `ids` that are assets of `slug` in the trash.
    pub fn trashed_among(&self, slug: &str, ids: &[String]) -> Result<Vec<String>> {
        let lib = &self.library(slug)?;
        Ok(index::trashed_among(self.index.lock().unwrap().conn(), lib, ids)?)
    }

    /// The primary file of `asset_id`, opened. `None` when there is no such
    /// asset, it is in the trash, or the id is not well formed (any string
    /// is accepted and simply not found).
    pub fn original(&self, asset_id: &str) -> Result<Option<Original>> {
        self.original_of(asset_id, fotela_protocol::sidecar::role::PRIMARY)
    }

    /// Whether the file at a blob's place in a library that cannot be
    /// written to (an external one) is plainly no longer the file that was
    /// indexed: it is gone, or has another size. The user may change such a
    /// file at any time, and until the next scan the index still names it;
    /// showing it under the old content hash would show the wrong picture.
    /// A change that keeps the size is only found by a scan.
    pub(crate) fn no_longer_that_file(&self, blob: &index::PrimaryBlob) -> Result<bool> {
        if self.stores().capabilities(&blob.library_id).writable {
            return Ok(false);
        }
        let stat = self.stores().stat(&blob.library_id, &blob.locator)?;
        Ok(stat.is_none_or(|stat| stat.len != blob.size))
    }

    /// Whether `e` says a file of a library that cannot be written to (an
    /// external one) is not there: an unmounted folder, or a file removed
    /// since the last scan. In an internal library that is damage.
    pub(crate) fn folder_is_gone(&self, lib: &LibraryId, e: &fotela_store::StoreError) -> bool {
        matches!(e, fotela_store::StoreError::Io { source, .. } if source.kind() == std::io::ErrorKind::NotFound)
            && !self.stores().capabilities(lib).writable
    }

    /// Which of these contents a library lacks, and which of those were
    /// purged (an upload of purged content is refused, so a client should
    /// stop offering it). Content the library has is in neither list but in
    /// `found`, with its asset; each list keeps the order given.
    pub fn hashes(&self, slug: &str, hashes: &[ContentHash]) -> Result<HashReport> {
        let lib = &self.library(slug)?;
        let index = self.index.lock().unwrap();
        let conn = index.conn();
        let mut report = HashReport::default();
        for hash in hashes {
            if index::is_purged(conn, lib, hash)? {
                report.purged.push(hash.clone());
            } else if index::trashed_with(conn, lib, hash)?.is_some() {
                report.trashed.push(hash.clone());
            } else if let Some(row) = index::find_blob(conn, lib, hash)? {
                report.found.insert(hash.to_string(), row.asset_id);
            } else {
                report.missing.push(hash.clone());
            }
        }
        Ok(report)
    }

    /// The asset of a library that holds this content, if any.
    pub fn asset_with(&self, slug: &str, hash: &ContentHash) -> Result<Option<String>> {
        let lib = &self.library(slug)?;
        let index = self.index.lock().unwrap();
        Ok(index::find_blob(index.conn(), lib, hash)?.map(|row| row.asset_id))
    }

    /// The collect link `link_id` as the index has it, removed or not.
    pub fn collect_link(&self, link_id: &str) -> Result<Option<index::CollectRow>> {
        let index = self.index.lock().unwrap();
        Ok(index::collect_link(index.conn(), link_id)?)
    }

    /// The album's collect link that is not removed, if it has one.
    pub fn album_collect_link(&self, album_id: &str) -> Result<Option<index::CollectRow>> {
        let index = self.index.lock().unwrap();
        Ok(index::album_collect_link(index.conn(), album_id)?)
    }

    /// How many files came through a collect link, and their bytes, the trash included.
    pub fn collect_usage(&self, link_id: &str) -> Result<(u64, u64)> {
        let index = self.index.lock().unwrap();
        Ok(index::collect_usage(index.conn(), link_id)?)
    }

    /// The files of the album's collect links that wait for a writer, oldest first; `None` when
    /// there is no such album.
    pub fn waiting_in_album(&self, album_id: &str) -> Result<Option<Vec<index::GuestAsset>>> {
        let index = self.index.lock().unwrap();
        let Some((lib, _)) = index::album_by_id(index.conn(), album_id)? else {
            return Ok(None);
        };
        Ok(Some(index::waiting_in_album(index.conn(), &lib, album_id)?))
    }

    /// The version `/t/` answers for a guest's file, as a list gives it; `None` when no thumbnail
    /// can be made of it. Read from the index: nothing is decoded.
    pub fn guest_version(asset: &index::GuestAsset) -> Option<String> {
        fotela_media::can_thumbnail(&asset.mime).then(|| version_of(&asset.content_hash, asset.orientation))
    }

    /// What one guest added through one link, not in the trash, oldest first.
    pub fn guest_assets(&self, link_id: &str, guest_id: &str) -> Result<Vec<index::GuestAsset>> {
        let index = self.index.lock().unwrap();
        Ok(index::guest_assets(index.conn(), link_id, guest_id)?)
    }

    /// The library of `asset_id`, and whether it is a guest's file that waits for a writer.
    pub fn library_and_waiting_of(&self, asset_id: &str) -> Result<Option<(LibraryId, bool)>> {
        let index = self.index.lock().unwrap();
        let Some(lib) = index::asset_library(index.conn(), asset_id)? else {
            return Ok(None);
        };
        let id = index::resolve_alias(index.conn(), &lib, asset_id)?;
        Ok(Some((lib, index::asset_waiting(index.conn(), &id)?)))
    }

    /// The library `asset_id` belongs to (the id of a merged asset answers with the library of the
    /// asset it was merged into). Reads the index only: no file is opened and no decoder runs.
    pub fn library_of(&self, asset_id: &str) -> Result<Option<LibraryId>> {
        let index = self.index.lock().unwrap();
        Ok(index::asset_library(index.conn(), asset_id)?)
    }

    /// The file of `asset_id` with this role, opened; the id of a merged
    /// asset opens the asset it was merged into. `None` when there is no such
    /// asset, it is in the trash, or it has no file of that role.
    pub fn original_of(&self, asset_id: &str, role: &str) -> Result<Option<Original>> {
        let (blob, lost) = {
            let index = self.index.lock().unwrap();
            let Some(blob) = index::PrimaryBlob::with_role(index.conn(), asset_id, role)? else {
                return Ok(None);
            };
            let lost = index::asset_has_tag(index.conn(), &blob.asset_id, ORIGINAL_MISSING)?;
            (blob, lost)
        };
        if lost || self.no_longer_that_file(&blob)? {
            return Ok(None);
        }
        let opened = self.stores().open(&blob.library_id, &blob.locator);
        let mut reader = match opened {
            Ok(reader) => reader,
            Err(e) if self.folder_is_gone(&blob.library_id, &e) => return Ok(None),
            Err(e) => return Err(e.into()),
        };
        let measure = |e: std::io::Error| {
            Error::Store(fotela_store::StoreError::Other(format!(
                "cannot measure the original of {asset_id}: {e}"
            )))
        };
        let length = reader.seek(SeekFrom::End(0)).map_err(measure)?;
        reader.seek(SeekFrom::Start(0)).map_err(measure)?;
        Ok(Some(Original {
            reader,
            length,
            mime: blob.mime,
            content_hash: blob.content_hash.as_str().to_owned(),
            name: blob.original_name,
        }))
    }

    /// The thumbnail of an asset's primary blob, made now if it is not in
    /// the cache yet. `None` when there is no such asset, or none can be
    /// made of it (an unsupported type, or a file that does not decode);
    /// nothing is cached in that case, so support added later takes effect.
    /// A provisional thumbnail (see [`Thumb::provisional`]) is returned but
    /// not cached, so a better one is made once a better decoder is there.
    pub fn thumbnail(&self, asset_id: &str, size: ThumbSize) -> Result<Option<Thumb>> {
        self.thumbnail_of(asset_id, size, false, true)
    }

    /// The same, or with `trashed` the same as [`Viewer::trashed_thumbnail`], if it was made
    /// before. Nothing is decoded and no original is read.
    pub fn kept_thumbnail(&self, asset_id: &str, size: ThumbSize, trashed: bool) -> Result<Option<Thumb>> {
        self.thumbnail_of(asset_id, size, trashed, false)
    }

    /// The thumbnail of an asset that is in the trash, as [`Viewer::thumbnail`] makes
    /// one of an asset that is not. `None` when the asset is not in the trash.
    pub fn trashed_thumbnail(&self, asset_id: &str, size: ThumbSize) -> Result<Option<Thumb>> {
        self.thumbnail_of(asset_id, size, true, true)
    }

    fn thumbnail_of(&self, asset_id: &str, size: ThumbSize, trashed: bool, make: bool) -> Result<Option<Thumb>> {
        let (blob, lost) = {
            let index = self.index.lock().unwrap();
            let found = if trashed {
                index::PrimaryBlob::in_trash(index.conn(), asset_id)?
            } else {
                index::primary_blob(index.conn(), asset_id)?
            };
            let Some(blob) = found else {
                return Ok(None);
            };
            let lost = index::asset_has_tag(index.conn(), &blob.asset_id, ORIGINAL_MISSING)?;
            (blob, lost)
        };
        if !fotela_media::can_thumbnail(&blob.mime) {
            return Ok(None);
        }
        let version = version_of(blob.content_hash.as_str(), blob.orientation);
        let kind = size.kind(blob.orientation);
        let cached = self.stores().get_derived(&blob.library_id, &kind, &blob.content_hash)?;
        if let Some(bytes) = cached {
            return Ok(Some(Thumb {
                bytes,
                version,
                provisional: false,
            }));
        }
        if !make || lost || self.no_longer_that_file(&blob)? {
            return Ok(None);
        }
        let before = self.failed_reads();
        let original = match self.open_in_place(&blob.library_id, &blob.locator) {
            Ok(original) => original,
            Err(e) if self.folder_is_gone(&blob.library_id, &e) => return Ok(None),
            Err(e) => return Err(e.into()),
        };
        let stored = fotela_media::Stored {
            orientation: blob.orientation,
            size: blob.dimensions,
            duration_ms: blob.duration_ms,
        };
        match fotela_media::thumbnail(original, &blob.mime, stored, size.edge()) {
            Ok(made) => {
                let bytes = made.jpeg;
                if !made.provisional {
                    self.stores()
                        .put_derived(&blob.library_id, &kind, &blob.content_hash, &bytes)?;
                    // Purged while it was being made: the purge removed what
                    // was there then, so this one has to go as well.
                    let there = index::find_blob(self.index.lock().unwrap().conn(), &blob.library_id, &blob.content_hash)?;
                    if there.is_none() {
                        let _ = self.stores().remove_derived(&blob.library_id, &blob.content_hash);
                        return Ok(None);
                    }
                }
                Ok(Some(Thumb {
                    bytes,
                    version,
                    provisional: made.provisional,
                }))
            }
            Err(ThumbError::Unsupported(_) | ThumbError::Decode(_) | ThumbError::Decoder(_)) => {
                self.storage_answered_since(before)?;
                Ok(None)
            }
        }
    }

    /// A full-size upright JPEG copy of a HEIC or DNG photo, made now and never stored, and
    /// the file name to save it as. `None` when there is no such asset, it is in the trash,
    /// no copy can be made of its type, the original is lost, or it does not decode.
    pub fn jpeg_copy(&self, asset_id: &str) -> Result<Option<(Vec<u8>, String)>> {
        let (blob, lost) = {
            let index = self.index.lock().unwrap();
            let Some(blob) = index::primary_blob(index.conn(), asset_id)? else {
                return Ok(None);
            };
            let lost = index::asset_has_tag(index.conn(), &blob.asset_id, ORIGINAL_MISSING)?;
            (blob, lost)
        };
        if !fotela_media::can_copy(&blob.mime) || lost || self.no_longer_that_file(&blob)? {
            return Ok(None);
        }
        let before = self.failed_reads();
        let original = match self.open_in_place(&blob.library_id, &blob.locator) {
            Ok(original) => original,
            Err(e) if self.folder_is_gone(&blob.library_id, &e) => return Ok(None),
            Err(e) => return Err(e.into()),
        };
        let stored = fotela_media::Stored {
            orientation: blob.orientation,
            size: blob.dimensions,
            duration_ms: blob.duration_ms,
        };
        match fotela_media::thumbnail(original, &blob.mime, stored, u32::MAX) {
            Ok(made) => Ok(Some((made.jpeg, copy_name(blob.original_name.as_deref(), &blob.asset_id)))),
            Err(ThumbError::Unsupported(_) | ThumbError::Decode(_) | ThumbError::Decoder(_)) => {
                self.storage_answered_since(before)?;
                Ok(None)
            }
        }
    }
}

/// The name a JPEG copy is saved as: the original's name with its extension replaced by
/// `.jpg`, or `<asset_id>.jpg` when there is no name.
fn copy_name(name: Option<&str>, asset_id: &str) -> String {
    let stem = name
        .map(|n| match n.rfind('.') {
            Some(i) if i > 0 => &n[..i],
            _ => n,
        })
        .filter(|s| !s.is_empty())
        .unwrap_or(asset_id);
    format!("{stem}.jpg")
}

/// The program HEIC photos are decoded by, described for people, if a
/// working one came with fotela or is installed. Finding out runs each
/// candidate once.
pub fn heif_decoder() -> Option<String> {
    fotela_media::heif_decoder().map(|d| d.describe())
}

/// The program DNG photos are developed by, described for people, if the
/// one that comes with fotela was found and passed its check. Finding out
/// runs it once.
pub fn raw_helper() -> Option<String> {
    fotela_media::raw_helper().map(|h| h.describe())
}

/// The program video frames are taken by, described for people, if a
/// working one came with fotela or is installed. Finding out runs each
/// candidate once.
pub fn video_decoder() -> Option<String> {
    fotela_media::video_decoder().map(|d| d.describe())
}

#[cfg(test)]
mod copy_name_tests {
    use super::copy_name;

    #[test]
    fn a_copy_is_named_after_the_original_with_a_jpg_extension() {
        assert_eq!(copy_name(Some("IMG_1.HEIC"), "a1"), "IMG_1.jpg");
        assert_eq!(copy_name(Some("a.b.dng"), "a1"), "a.b.jpg");
        assert_eq!(copy_name(Some("noext"), "a1"), "noext.jpg");
        assert_eq!(copy_name(Some(".hidden"), "a1"), ".hidden.jpg");
        assert_eq!(copy_name(None, "a1"), "a1.jpg");
        assert_eq!(copy_name(Some(""), "a1"), "a1.jpg");
    }
}

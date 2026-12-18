//! Giving a library's photos their vectors, one photo at a time.
//!
//! A photo gets one vector per model identity: its upright picture decoded
//! as its thumbnails are ([`fotela_media::upright`]), at the preview's 1440
//! pixels, in memory; nothing is written for it but the vector. A photo
//! turned another way since gets a new one.

use crate::scan::ORIGINAL_MISSING;
use crate::{IndexReader, Result, Viewer};
use fotela_index::{self as index, Filters, SearchCandidate};
use fotela_media::search::{HelperFailure, PHOTO_EDGE, SearchEngine};
use fotela_protocol::{ContentHash, LibraryId};
use fotela_store::{BlobStore, VectorSpace, VectorStore, VectorTable};
use std::collections::{HashSet, VecDeque};
use std::io::BufReader;
use std::sync::Arc;

/// The version of the decoding of the pixels a vector is made from, kept
/// with each vector: a later change of decoding can find the vectors an
/// older one made and make them again, deliberately.
pub const PIXELS: u8 = 1;

/// What became of the photo [`LibraryVectors::embed`] took.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Embedded {
    /// Its vector was stored.
    Stored,
    /// No picture can be made of it (a file that does not decode, a type
    /// with no decoder here, an original that is missing). It is not taken
    /// again while this value lives; nothing is stored, so a decoder added
    /// later takes effect.
    Unreadable(String),
    /// It changed or went while it was taken; the next refresh sees it as it
    /// is now.
    Gone,
    /// The helper failed on it. The photo stays next; the caller decides
    /// whether to try again or [`LibraryVectors::skip`] it, or, when the
    /// connection to a remote helper was at fault, to wait for it.
    Helper(HelperFailure),
    /// Every photo has its vector.
    Nothing,
}

/// One library's vectors under one model identity.
pub struct LibraryVectors {
    library_id: LibraryId,
    table: Arc<VectorTable>,
    /// The photos a search can find, as last read.
    total: u64,
    /// Of those, the ones with their vector.
    done: u64,
    /// Photos no picture can be made of: not taken again while this value lives.
    skipped: HashSet<ContentHash>,
    /// Photos the helper failed on: not taken again until [`LibraryVectors::retry`].
    failed: HashSet<ContentHash>,
    /// The photos still without a vector, newest first.
    todo: VecDeque<SearchCandidate>,
}

/// The orientation a photo is turned upright with, as a vector keeps it.
pub(super) fn orientation(c: &SearchCandidate) -> u8 {
    c.orientation.and_then(|o| u8::try_from(o).ok()).unwrap_or(0)
}

impl LibraryVectors {
    /// The vectors of `library_id` in `space`; nothing is read from the
    /// index until [`LibraryVectors::refresh`].
    pub fn open(viewer: &Viewer, library_id: LibraryId, space: &VectorSpace) -> Result<LibraryVectors> {
        let table = viewer.stores().vectors(&library_id, space)?;
        Ok(LibraryVectors {
            library_id,
            table,
            total: 0,
            done: 0,
            skipped: HashSet::new(),
            failed: HashSet::new(),
            todo: VecDeque::new(),
        })
    }

    pub fn library_id(&self) -> &LibraryId {
        &self.library_id
    }

    pub fn table(&self) -> &Arc<VectorTable> {
        &self.table
    }

    /// Reads the list of photos again: those without a vector, or turned
    /// otherwise than when theirs was made, are to be taken.
    pub fn refresh(&mut self, reader: &IndexReader) -> Result<()> {
        let fresh = index::search_candidates(reader.conn(), &self.library_id, &Filters::default())?;
        self.total = fresh.len() as u64;
        let has = |c: &SearchCandidate| {
            self.table
                .get(&c.content_hash)
                .is_some_and(|s| s.orientation == orientation(c))
        };
        self.done = fresh.iter().filter(|c| has(c)).count() as u64;
        let mut seen = HashSet::new();
        self.todo = fresh
            .into_iter()
            .filter(|c| {
                !self.skipped.contains(&c.content_hash)
                    && !self.failed.contains(&c.content_hash)
                    && !has(c)
                    && seen.insert(c.content_hash.clone())
            })
            .collect();
        Ok(())
    }

    /// How many photos have their vector, and how many a search can find.
    /// A photo no picture can be made of has none.
    pub fn progress(&self) -> (u64, u64) {
        (self.done.min(self.total), self.total)
    }

    /// How many photos were passed over: no picture could be made of them,
    /// or the helper failed on them. They are taken again by a new value, as
    /// when the server starts again.
    pub fn passed_over(&self) -> u64 {
        (self.skipped.len() + self.failed.len()) as u64
    }

    /// Whether the helper failed on a photo that was passed over.
    pub fn has_failed(&self) -> bool {
        !self.failed.is_empty()
    }

    /// The photos the helper failed on are taken again at the next refresh.
    pub fn retry(&mut self) {
        self.failed.clear();
    }

    /// Whether a photo is left to take.
    pub fn has_next(&self) -> bool {
        !self.todo.is_empty()
    }

    /// Gives up on the next photo, which the helper failed on, until
    /// [`LibraryVectors::retry`].
    pub fn skip(&mut self) {
        if let Some(c) = self.todo.pop_front() {
            self.failed.insert(c.content_hash);
        }
    }

    /// Gives the next photo its vector.
    pub fn embed(&mut self, viewer: &Viewer, reader: &IndexReader, engine: &SearchEngine) -> Result<Embedded> {
        let Some(c) = self.todo.front().cloned() else {
            return Ok(Embedded::Nothing);
        };
        let embedded = self.embed_one(viewer, reader, engine, &c)?;
        match &embedded {
            Embedded::Stored => {
                self.todo.pop_front();
                self.done += 1;
            }
            Embedded::Gone => {
                self.todo.pop_front();
            }
            Embedded::Unreadable(_) => {
                if let Some(c) = self.todo.pop_front() {
                    self.skipped.insert(c.content_hash);
                }
            }
            Embedded::Helper(_) | Embedded::Nothing => {}
        }
        Ok(embedded)
    }

    fn embed_one(
        &mut self,
        viewer: &Viewer,
        reader: &IndexReader,
        engine: &SearchEngine,
        c: &SearchCandidate,
    ) -> Result<Embedded> {
        if engine.identity() != self.table.space().identity() {
            return Ok(Embedded::Helper(HelperFailure {
                trouble: None,
                message: format!("the helper runs {}, not {}", engine.identity(), self.table.space().identity()),
            }));
        }
        let conn = reader.conn();
        let Some(blob) = index::primary_blob(conn, &c.asset_id)? else {
            return Ok(Embedded::Gone);
        };
        if blob.content_hash != c.content_hash || blob.orientation != c.orientation {
            return Ok(Embedded::Gone);
        }
        if index::asset_has_tag(conn, &blob.asset_id, ORIGINAL_MISSING)? || viewer.no_longer_that_file(&blob)? {
            return Ok(Embedded::Unreadable("the original is missing".into()));
        }
        let original = match viewer.stores().open(&blob.library_id, &blob.locator) {
            Ok(file) => BufReader::new(file),
            Err(e) if viewer.folder_is_gone(&blob.library_id, &e) => {
                return Ok(Embedded::Unreadable("the library's folder is not there".into()));
            }
            // Gone from the disk without being purged: `verify` says so; it has no picture.
            Err(fotela_store::StoreError::Io { source, .. }) if source.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Embedded::Unreadable("the original is missing".into()));
            }
            Err(e) => return Err(e.into()),
        };
        let stored = fotela_media::Stored {
            orientation: blob.orientation,
            size: blob.dimensions,
            duration_ms: blob.duration_ms,
        };
        let picture = match fotela_media::upright(original, &blob.mime, stored, PHOTO_EDGE) {
            Ok(picture) => picture,
            Err(e) => return Ok(Embedded::Unreadable(e.to_string())),
        };
        let vector = match engine.photo(&picture) {
            Ok(vector) => vector,
            Err(why) => return Ok(Embedded::Helper(why)),
        };
        self.table.append(&c.content_hash, orientation(c), PIXELS, &vector)?;
        // Purged while it was taken: the purge removed what was there then,
        // so this has to go as well.
        if index::find_blob(conn, &self.library_id, &c.content_hash)?.is_none() {
            self.table.kill(&c.content_hash)?;
            return Ok(Embedded::Gone);
        }
        Ok(Embedded::Stored)
    }
}

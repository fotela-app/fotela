//! Giving a library's photos their vectors, one photo at a time.
//!
//! A photo gets one vector per model identity: its upright picture decoded
//! as its thumbnails are ([`fotela_media::upright`]), at the preview's 1440
//! pixels, in memory; nothing is written for it but the vector. A photo
//! turned another way since gets a new one.

use crate::photo::{Opened, Original};
use crate::scan::ORIGINAL_MISSING;
use crate::{IndexReader, Result, Viewer};
use fotela_index::{self as index, Filters, SearchCandidate};
use fotela_media::search::{HelperFailure, PHOTO_EDGE, SearchEngine};
use fotela_protocol::{ContentHash, LibraryId};
use fotela_store::{BlobStore, VectorSpace, VectorStore, VectorTable};
use std::collections::{HashSet, VecDeque};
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
    /// The photos still without a vector, newest first, without those that are out.
    todo: VecDeque<SearchCandidate>,
    /// The photos being given one.
    out: Vec<Out>,
}

/// A photo that [`LibraryVectors::begin`] gave.
struct Out {
    candidate: SearchCandidate,
    /// Whether it is still in the list, as it was when it was given.
    listed: bool,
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
            out: Vec::new(),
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
        let mut todo: VecDeque<SearchCandidate> = fresh
            .into_iter()
            .filter(|c| {
                !self.skipped.contains(&c.content_hash)
                    && !self.failed.contains(&c.content_hash)
                    && !has(c)
                    && seen.insert(c.content_hash.clone())
            })
            .collect();
        for out in &mut self.out {
            let at = todo.iter().position(|c| same(c, &out.candidate));
            out.listed = at.is_some();
            at.map(|at| todo.remove(at));
        }
        self.todo = todo;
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
        let Some(c) = self.begin() else {
            return Ok(Embedded::Nothing);
        };
        let embedded = self.embed_one(viewer, reader, engine, &c);
        match &embedded {
            Ok(Embedded::Stored | Embedded::Gone) => {}
            Ok(Embedded::Unreadable(_)) => self.pass_over(&c),
            Ok(Embedded::Helper(_) | Embedded::Nothing) | Err(_) => self.give_back(c),
        }
        embedded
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
        let original = match self.open_original(viewer, reader, c)? {
            Opened::Original(original) => original,
            Opened::Unreadable(why) => return Ok(Embedded::Unreadable(why)),
            Opened::Gone => {
                self.let_go(c);
                return Ok(Embedded::Gone);
            }
        };
        let picture = match fotela_media::upright(original.reader, &original.mime, original.stored, PHOTO_EDGE) {
            Ok(picture) => picture,
            Err(e) => return Ok(Embedded::Unreadable(e.to_string())),
        };
        match engine.photo(&picture) {
            Ok(vector) => self.store(reader, c, &vector),
            Err(why) => Ok(Embedded::Helper(why)),
        }
    }

    /// Takes the next photo, to be given its vector elsewhere. Several can be out at once, and
    /// none is given out twice. Each ends with one of [`store`](LibraryVectors::store),
    /// [`give_back`](LibraryVectors::give_back), [`pass_over`](LibraryVectors::pass_over) and
    /// [`let_go`](LibraryVectors::let_go).
    pub fn begin(&mut self) -> Option<SearchCandidate> {
        let c = self.todo.pop_front()?;
        self.out.push(Out {
            candidate: c.clone(),
            listed: true,
        });
        Some(c)
    }

    /// Opens the original of a photo that [`begin`](LibraryVectors::begin) gave.
    pub fn open_original(&self, viewer: &Viewer, reader: &IndexReader, c: &SearchCandidate) -> Result<Opened> {
        let conn = reader.conn();
        let Some(blob) = index::primary_blob(conn, &c.asset_id)?.filter(|b| is_now(b, c)) else {
            return Ok(Opened::Gone);
        };
        if index::asset_has_tag(conn, &blob.asset_id, ORIGINAL_MISSING)? || viewer.no_longer_that_file(&blob)? {
            return Ok(Opened::Unreadable("the original is missing".into()));
        }
        match viewer.stores().open(&blob.library_id, &blob.locator) {
            Ok(file) => Ok(Opened::Original(Original::of(file, &blob))),
            Err(e) if viewer.folder_is_gone(&blob.library_id, &e) => {
                Ok(Opened::Unreadable("the library's folder is not there".into()))
            }
            // Gone from the disk without being purged: `verify` says so; it has no picture.
            Err(fotela_store::StoreError::Io { source, .. }) if source.kind() == std::io::ErrorKind::NotFound => {
                Ok(Opened::Unreadable("the original is missing".into()))
            }
            Err(e) => Err(e.into()),
        }
    }

    /// Keeps the vector of a photo that is out, made under this table's identity:
    /// [`Embedded::Stored`], or [`Embedded::Gone`] when it changed or went meanwhile, and then
    /// nothing is kept. After an error it is still out.
    pub fn store(&mut self, reader: &IndexReader, c: &SearchCandidate, vector: &[f32]) -> Result<Embedded> {
        let conn = reader.conn();
        if index::primary_blob(conn, &c.asset_id)?.is_none_or(|b| !is_now(&b, c)) {
            self.let_go(c);
            return Ok(Embedded::Gone);
        }
        self.table.append(&c.content_hash, orientation(c), PIXELS, vector)?;
        // Purged since it was asked: the purge removed what was there then,
        // so this has to go as well.
        if index::find_blob(conn, &self.library_id, &c.content_hash)?.is_none() {
            self.table.kill(&c.content_hash)?;
            self.let_go(c);
            return Ok(Embedded::Gone);
        }
        if self.no_longer_out(c) {
            self.done += 1;
        }
        Ok(Embedded::Stored)
    }

    /// Nothing came of a photo that is out: it is the next one again.
    pub fn give_back(&mut self, c: SearchCandidate) {
        // One that left the list, or is turned otherwise now, is not put back in it.
        if self.no_longer_out(&c) {
            self.todo.push_front(c);
        }
    }

    /// Gives up on a photo that is out, of which no picture can be made, while this value lives.
    pub fn pass_over(&mut self, c: &SearchCandidate) {
        self.no_longer_out(c);
        self.skipped.insert(c.content_hash.clone());
    }

    /// Forgets a photo that is out: it changed or went, and the next refresh sees it as it is.
    pub fn let_go(&mut self, c: &SearchCandidate) {
        self.no_longer_out(c);
    }

    /// Whether `c` was out and is still in the list.
    fn no_longer_out(&mut self, c: &SearchCandidate) -> bool {
        let at = self.out.iter().position(|o| same(&o.candidate, c));
        at.is_some_and(|at| self.out.swap_remove(at).listed)
    }
}

/// Whether two candidates have the same vector: the same file, turned the same way.
fn same(a: &SearchCandidate, b: &SearchCandidate) -> bool {
    a.content_hash == b.content_hash && a.orientation == b.orientation
}

/// Whether an asset's primary file is still the photo `c`, turned the same way.
fn is_now(blob: &index::PrimaryBlob, c: &SearchCandidate) -> bool {
    blob.content_hash == c.content_hash && blob.orientation == c.orientation
}

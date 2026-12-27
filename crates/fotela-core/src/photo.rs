//! The original of a photo that something is to be made of, and the
//! thumbnails of one that were made elsewhere.

use crate::scan::ORIGINAL_MISSING;
use crate::view::ThumbSize;
use crate::{IndexReader, Result, Viewer};
use fotela_index::{self as index, ArrivedPhoto, PrimaryBlob};
use fotela_media::{InPlace, Stored};
use fotela_protocol::{ContentHash, LibraryId, Locator};
use fotela_store::{BlobRead, BlobStore, DerivedStore, StoreError, VectorSpace, VectorStore};

/// What there is to read of a photo that was chosen.
pub enum Opened {
    Original(Original),
    /// No picture can be made of it: the file is missing.
    Unreadable(String),
    /// It changed or went since it was chosen.
    Gone,
}

/// An original, and what a decoder has to know of it.
pub struct Original {
    pub reader: InPlace<Box<dyn BlobRead>>,
    pub mime: String,
    pub stored: Stored,
    /// The bytes of its file, as the index has them.
    pub bytes: u64,
}

/// A photo as it was chosen: which file, and which way it is turned.
#[derive(Debug, Clone, Copy)]
pub struct Chosen<'a> {
    pub asset_id: &'a str,
    pub content_hash: &'a ContentHash,
    pub orientation: Option<u32>,
}

impl Chosen<'_> {
    /// Whether `blob` is still that photo, turned the same way.
    fn is(&self, blob: &PrimaryBlob) -> bool {
        blob.content_hash == *self.content_hash && blob.orientation == self.orientation
    }

    /// Whether the asset's photo is still this one.
    pub(crate) fn is_now(&self, reader: &IndexReader) -> Result<bool> {
        Ok(index::primary_blob(reader.conn(), self.asset_id)?.is_some_and(|b| self.is(&b)))
    }
}

impl Viewer {
    /// Opens an original so that a decoder may read it itself where that is possible.
    pub(crate) fn open_in_place(&self, lib: &LibraryId, loc: &Locator) -> fotela_store::Result<InPlace<Box<dyn BlobRead>>> {
        let file = self.stores().open(lib, loc)?;
        let opened = file.plain_file().and_then(|f| f.try_clone().ok());
        Ok(InPlace::new(file, self.stores().readable_at(lib, loc)).with_opened(opened))
    }

    /// An error if reading originals failed because of their storage since [`Stores::failed_reads`]
    /// was `before`. A decoder says only that it could not read a file.
    ///
    /// [`Stores::failed_reads`]: fotela_store::Stores::failed_reads
    pub(crate) fn storage_answered_since(&self, before: u64) -> Result<()> {
        if self.stores().failed_reads() == before {
            return Ok(());
        }
        Err(StoreError::Unreachable("an original could not be read to its end".into()).into())
    }

    /// How often reading originals failed because of their storage.
    pub fn failed_reads(&self) -> u64 {
        self.stores().failed_reads()
    }

    /// Opens the original of a photo.
    pub fn open_photo(&self, reader: &IndexReader, photo: Chosen) -> Result<Opened> {
        let conn = reader.conn();
        let Some(blob) = index::primary_blob(conn, photo.asset_id)?.filter(|b| photo.is(b)) else {
            return Ok(Opened::Gone);
        };
        if index::asset_has_tag(conn, &blob.asset_id, ORIGINAL_MISSING)? || self.no_longer_that_file(&blob)? {
            return Ok(Opened::Unreadable("the original is missing".into()));
        }
        match self.open_in_place(&blob.library_id, &blob.locator) {
            Ok(reader) => Ok(Opened::Original(Original {
                reader,
                mime: blob.mime,
                stored: Stored {
                    orientation: blob.orientation,
                    size: blob.dimensions,
                    duration_ms: blob.duration_ms,
                },
                bytes: blob.size,
            })),
            Err(e) if self.folder_is_gone(&blob.library_id, &e) => {
                Ok(Opened::Unreadable("the library's folder is not there".into()))
            }
            // Gone from the disk without being purged: `verify` says so; it has no picture.
            Err(StoreError::Io { source, .. }) if source.kind() == std::io::ErrorKind::NotFound => {
                Ok(Opened::Unreadable("the original is missing".into()))
            }
            Err(e) => Err(e.into()),
        }
    }

    /// The photos of `lib`, the last to arrive first.
    pub fn photos_by_arrival(&self, reader: &IndexReader, lib: &LibraryId) -> Result<Vec<ArrivedPhoto>> {
        Ok(index::photos_by_arrival(reader.conn(), lib)?)
    }

    /// The sizes in which a photo turned this way has no thumbnail stored.
    pub fn lacks_thumbnails(&self, lib: &LibraryId, of: &ContentHash, orientation: Option<u32>) -> Result<Vec<ThumbSize>> {
        let mut lacks = Vec::new();
        for size in [ThumbSize::Tile, ThumbSize::Preview] {
            if !self.stores().has_derived(lib, &size.kind(orientation), of)? {
                lacks.push(size);
            }
        }
        Ok(lacks)
    }

    /// How much has to come from the storage of the originals to look at every photo of `lib` again:
    /// 0 where they are in the data directory. The few that were not moved yet are counted too.
    pub fn bytes_to_fetch(&self, lib: &LibraryId) -> Result<u64> {
        match self.stores().has_storage(lib) {
            true => Ok(index::photo_bytes(self.index.lock().unwrap().conn(), lib)?),
            false => Ok(0),
        }
    }

    /// Whether nothing more is to be made from this original: its thumbnails, its faces under
    /// `faces`, the version in use, and its vectors in `spaces`. With `make` the thumbnails are made
    /// now; otherwise somebody else makes them.
    pub fn is_used_up(
        &self,
        lib: &LibraryId,
        of: &ContentHash,
        faces: Option<&str>,
        spaces: &[VectorSpace],
        make: bool,
    ) -> Result<bool> {
        let blob = {
            let index = self.index.lock().unwrap();
            let Some(row) = index::find_blob(index.conn(), lib, of)? else {
                return Ok(true);
            };
            // Nothing is made from one in the trash, nor from the video of a Live Photo.
            index::primary_blob(index.conn(), &row.asset_id)?.filter(|blob| blob.content_hash == *of)
        };
        let Some(blob) = blob else { return Ok(true) };
        if fotela_media::can_thumbnail(&blob.mime) {
            for size in self.lacks_thumbnails(lib, of, blob.orientation)? {
                if !make {
                    return Ok(false);
                }
                // One that cannot be made is not made later either.
                self.thumbnail(&blob.asset_id, size)?;
            }
        }
        if !blob.mime.starts_with("image/") {
            return Ok(true);
        }
        let stores = self.stores();
        if let Some(version) = faces
            && !stores.has_derived(lib, &crate::faces::kind(version), of)?
        {
            return Ok(false);
        }
        for space in spaces {
            if stores.vectors(lib, space)?.get(of).is_none() {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Keeps a thumbnail made elsewhere, one that is not provisional. Says whether it did: not of a
    /// photo that changed or went since it was chosen.
    pub fn keep_thumbnail(
        &self,
        reader: &IndexReader,
        lib: &LibraryId,
        photo: Chosen,
        size: ThumbSize,
        jpeg: &[u8],
    ) -> Result<bool> {
        if !photo.is_now(reader)? {
            return Ok(false);
        }
        let of = photo.content_hash;
        self.stores().put_derived(lib, &size.kind(photo.orientation), of, jpeg)?;
        // Purged meanwhile: the purge removed what was there then, so this has to go as well.
        if index::find_blob(reader.conn(), lib, of)?.is_none() {
            let _ = self.stores().remove_derived(lib, of);
            return Ok(false);
        }
        Ok(true)
    }
}

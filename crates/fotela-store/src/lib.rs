//! Storage layer (design doc §4).
//!
//! Everything above this crate sees blobs and metadata only through
//! [`BlobStore`] and [`MetaStore`]. Paths never leave this crate: callers get
//! opaque [`Locator`]s and [`SidecarKey`]s and hand them back unchanged.

pub mod backup;
mod derived;
mod external;
pub mod face_models;
mod fence;
mod fskind;
mod fsutil;
pub mod kept_file;
pub mod lock_state;
pub mod places;
mod plain;
mod probe;
mod published;
pub mod s3;
mod sealed;
pub mod search_folder;
mod stores;
mod upload;
mod vectors;
mod waiting;

#[cfg(any(test, feature = "conformance"))]
pub mod conformance;

pub use external::{ExternalEntry, ExternalStore};
pub use face_models::{FaceModelFile, FaceModelsFolder};
pub use fence::{Fence, LEASE_LOST, STOPPING_TEXT};
pub use fotela_seal::{Cost, Passphrase, RecoveryCode, SealError, Typed, WeakPassphrase};
pub use fskind::{FsFamily, FsKind, fs_kind};
pub use kept_file::KeptFile;
pub use places::{PlacesFile, PlacesFolder, PlacesSource};
pub use plain::{Durability, PlainStore};
pub use probe::{FsChecks, PROBE_PREFIX, ProbeCheck, ProbeOps, RealOps, probe_dir};
pub use published::{InstallError, PublishedFile, PublishedSource};
pub use sealed::{
    InFolder, KEYRING, Keys, Known, Moved, ORIGINALS_KEY, Owner, Promised, SealedStore, Storage, Turn, Waiting, Waits,
};
pub use search_folder::SearchFolder;
pub use stores::Stores;
pub use upload::{GuestMark, UPLOAD_PREFIX, UploadArea, UploadEntry, UploadId, UploadState, UploadWrite};
pub use vectors::{MAX_DIM, Slot, VectorSpace, VectorStore, VectorTable};

use fotela_protocol::{AssetId, ContentHash, FormatError, LibraryId, LocalDateTime, Locator, SidecarKey};
use fotela_seal::Scope;
use std::fs::File;
use std::io::{Read, Seek};
use std::path::PathBuf;

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("{}: {source}", path.display())]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("unknown library {0}")]
    UnknownLibrary(String),
    #[error("invalid locator or key {0:?}")]
    BadKey(String),
    #[error("this store does not support {0}")]
    Unsupported(&'static str),
    #[error("journal of library {library} is damaged: {detail}")]
    Journal { library: String, detail: String },
    #[error(transparent)]
    Format(#[from] FormatError),
    #[error("{0}")]
    Other(String),
    #[error("the passphrase or the recovery code is wrong")]
    WrongPassphrase,
    /// The fence is closed: this process must not write the truth any more.
    #[error("{0}")]
    Fenced(&'static str),
    /// Nothing is known of the original that was asked for: it lies in a storage that does not
    /// answer, or not as it should. Nothing here is damaged.
    #[error("the storage of the originals: {0}")]
    Unreachable(String),
}

impl StoreError {
    /// `Unreachable`, when an open original could not be read because its storage did not answer.
    pub fn away(e: &std::io::Error) -> Option<Self> {
        s3::fault_in(e).map(|fault| StoreError::Unreachable(fault.to_string()))
    }

    /// A sealed file is there and does not open. In a plaintext library the same damage shows only
    /// when the bytes are parsed, so whoever goes on past a file that does not parse asks this too.
    pub fn is_damage(&self) -> bool {
        matches!(self, StoreError::Io { source, .. } if is_damage(source))
    }
}

fn is_damage(e: &std::io::Error) -> bool {
    let seal = e.get_ref().and_then(|e| e.downcast_ref::<SealError>());
    seal.is_some_and(|e| !matches!(e, SealError::Random | SealError::WrongPassphrase))
}

pub type Result<T> = std::result::Result<T, StoreError>;

/// An original or a staged file, opened for reading.
pub trait BlobRead: Read + Seek + Send {
    /// The open file itself, when its bytes are the bytes of the original, so that a decoder can
    /// read it without a copy. It shares its position with this reader.
    fn plain_file(&self) -> Option<&File> {
        None
    }
}

impl BlobRead for File {
    fn plain_file(&self) -> Option<&File> {
        Some(self)
    }
}

/// Data written to the staging area, hashed, not yet named.
/// Dropping it removes the staged file.
#[derive(Debug)]
pub struct Staged {
    pub(crate) path: PathBuf,
    pub(crate) hash: ContentHash,
    pub(crate) len: u64,
    /// The key its content is sealed under, in an encrypted library.
    pub(crate) seal: Option<Scope>,
}

impl Staged {
    pub(crate) fn open(&self) -> Result<Box<dyn BlobRead>> {
        waiting::open(&self.path, self.seal.as_ref())
    }
    pub fn content_hash(&self) -> &ContentHash {
        &self.hash
    }
    pub fn len(&self) -> u64 {
        self.len
    }
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }
}

impl Drop for Staged {
    fn drop(&mut self) {
        // After a successful commit the path no longer exists; ignore that.
        let _ = std::fs::remove_file(&self.path);
    }
}

/// What the store needs to choose a name (design doc §5.2).
#[derive(Debug, Clone)]
pub struct NameHint {
    /// Wall-clock capture time recorded in the file. `None` puts the blob
    /// under `undated/`.
    pub captured: Option<LocalDateTime>,
    /// Canonical lower-case extension decided by content sniffing.
    pub ext: &'static str,
    /// For a non-primary blob paired within the same import: reuse the file
    /// stem of this (primary) blob.
    pub stem_of: Option<Locator>,
    /// How many times this content was purged from the library before. A store that makes the
    /// name from the content takes another one each time, so that a purged name never comes back.
    pub purged: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Committed {
    pub locator: Locator,
    /// The very same content was already at the final location (for example
    /// an orphan left by an interrupted import). Nothing new was written.
    pub already_present: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BlobStat {
    /// Plaintext size.
    pub len: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Capabilities {
    pub writable: bool,
    pub deletable: bool,
}

pub trait BlobStore: Send + Sync {
    /// Step one: stream `src` into the staging area, computing its content
    /// hash on the way. The staging area is on the same file system as the
    /// final location.
    fn stage(&self, lib: &LibraryId, src: &mut dyn Read) -> Result<Staged>;

    /// Read staged data back (to sniff its type and extract metadata).
    fn open_staged(&self, staged: &Staged) -> Result<Box<dyn BlobRead>>;

    /// Flush the contents of staged files to stable storage. Must be called
    /// before `commit` (design doc §6.2): a file at its final path is then
    /// always complete.
    fn sync_staged(&self, staged: &[&Staged]) -> Result<()>;

    /// Step two: name the staged data and move it into place. Atomic, never
    /// overwrites. If the destination holds the same content the existing
    /// locator is returned with `already_present`; if it holds different
    /// content a longer name is tried.
    fn commit(&self, lib: &LibraryId, staged: Staged, name: &NameHint) -> Result<Committed>;

    /// Put staged data back at a locator handed out earlier, replacing
    /// whatever is there. Used to heal a missing or damaged blob when the
    /// same content is imported again (design doc §6.2, step 2b).
    fn restore(&self, lib: &LibraryId, staged: Staged, loc: &Locator) -> Result<()>;

    fn discard(&self, staged: Staged) -> Result<()>;

    fn open(&self, lib: &LibraryId, loc: &Locator) -> Result<Box<dyn BlobRead>>;
    /// `None` when the blob does not exist.
    fn stat(&self, lib: &LibraryId, loc: &Locator) -> Result<Option<BlobStat>>;
    /// Deleting something that is already gone is not an error.
    fn delete(&self, lib: &LibraryId, loc: &Locator) -> Result<()>;
    /// Every blob of the library, in a stable order.
    fn list(&self, lib: &LibraryId) -> Result<Box<dyn Iterator<Item = Result<Locator>> + '_>>;

    /// Flush the directory entries created or removed since the last call.
    fn sync_dirs(&self, lib: &LibraryId) -> Result<()>;

    /// Remove leftovers of interrupted writes. Called once at startup by the
    /// (single) writer.
    fn clear_staging(&self, lib: &LibraryId) -> Result<()>;

    /// What this store can do for `lib`.
    fn capabilities(&self, lib: &LibraryId) -> Capabilities;
}

/// Where a whole-file document lives.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DocScope {
    /// The data directory itself (`instance.json`, `config.toml`).
    Instance,
    /// `meta/<slug>/` of one library.
    Library(LibraryId),
    /// `meta/system/`: what belongs to the whole data directory and is truth,
    /// not configuration (accounts). No library can have the slug `system`.
    System,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JournalEntry {
    /// The sequence number implied by the record's position.
    pub seq: u64,
    /// One record, without the line terminator.
    pub bytes: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SegmentInfo {
    pub name: String,
    pub first_seq: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct JournalInfo {
    /// 0 when the journal is empty.
    pub last_seq: u64,
    pub segments: Vec<SegmentInfo>,
    /// Records and bytes in the current (unsealed) segment.
    pub tail_records: u64,
    pub tail_bytes: u64,
}

/// One segment of a journal, for checking the chain.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SegmentText {
    /// Its whole lines, the header's first.
    pub text: Vec<u8>,
    /// It ends in something that is no whole line.
    pub torn: bool,
    /// What the header of the next segment says of it once it is closed.
    pub digest: ContentHash,
}

pub trait MetaStore: Send + Sync {
    // --- sidecars: the key is fixed at asset creation; writes are atomic.
    fn sidecar_key(&self, lib: &LibraryId, primary: &Locator, asset: &AssetId) -> Result<SidecarKey>;
    fn put_sidecar(&self, lib: &LibraryId, key: &SidecarKey, bytes: &[u8]) -> Result<()>;
    fn get_sidecar(&self, lib: &LibraryId, key: &SidecarKey) -> Result<Option<Vec<u8>>>;
    fn delete_sidecar(&self, lib: &LibraryId, key: &SidecarKey) -> Result<()>;
    /// Every sidecar key of the library, sorted.
    fn list_sidecars(&self, lib: &LibraryId) -> Result<Box<dyn Iterator<Item = Result<SidecarKey>> + '_>>;

    // --- journal: append only. Sequence numbers are positional: the n-th
    // record ever appended has seq n.
    /// Truncate a torn tail left by a crash and drop temporary files.
    /// Returns the number of bytes cut off. Writer-only, at startup.
    fn journal_recover(&self, lib: &LibraryId) -> Result<u64>;
    fn journal_info(&self, lib: &LibraryId) -> Result<JournalInfo>;
    /// Durable when this returns. Returns the seq of the last record written.
    fn journal_append(&self, lib: &LibraryId, records: &[Vec<u8>]) -> Result<u64>;
    /// Records with `seq >= from_seq`, in order. A torn last line of the
    /// current segment is silently left out.
    fn journal_read(&self, lib: &LibraryId, from_seq: u64) -> Result<Box<dyn Iterator<Item = Result<JournalEntry>> + '_>>;
    /// Close the current segment and start the next one, whose header records
    /// the digest of the one just closed. No-op on an empty segment.
    fn journal_seal_segment(&self, lib: &LibraryId) -> Result<()>;
    /// The segment of this name (of [`JournalInfo::segments`]); `None` when it is gone.
    fn journal_segment(&self, lib: &LibraryId, name: &str) -> Result<Option<SegmentText>>;

    // --- whole-file documents, atomic.
    fn put_doc(&self, scope: &DocScope, name: &str, bytes: &[u8]) -> Result<()>;
    fn get_doc(&self, scope: &DocScope, name: &str) -> Result<Option<Vec<u8>>>;
    fn delete_doc(&self, scope: &DocScope, name: &str) -> Result<()>;
    /// The documents directly inside `folder`, each as `"<folder>/<file>"`,
    /// sorted; valid for `get_doc`. Names starting with `.` and sub-folders
    /// are left out; a folder that does not exist is an empty list.
    fn list_docs(&self, scope: &DocScope, folder: &str) -> Result<Vec<String>>;
}

/// Things computed from originals: thumbnails now, vectors later.
///
/// A cache. Everything in it can be deleted at any time and is recomputed on
/// demand, so nothing here is flushed to stable storage and nothing has to
/// be enumerable. An entry is addressed by the content hash of the blob it
/// was derived from plus a `kind` (`[a-z0-9-]{1,32}`) chosen by the caller;
/// the kind carries the caller's own version, so changing how something is
/// computed means using a new kind.
pub trait DerivedStore: Send + Sync {
    /// Atomic: a concurrent reader sees the old entry, none, or the new one.
    fn put_derived(&self, lib: &LibraryId, kind: &str, of: &ContentHash, bytes: &[u8]) -> Result<()>;
    /// `None` when there is no such entry.
    fn get_derived(&self, lib: &LibraryId, kind: &str, of: &ContentHash) -> Result<Option<Vec<u8>>>;
    /// Whether there is such an entry, without reading it.
    fn has_derived(&self, lib: &LibraryId, kind: &str, of: &ContentHash) -> Result<bool>;
    /// The kinds of `lib` whose name starts with `prefix` that have an entry, and how many each has.
    fn derived_kinds(&self, lib: &LibraryId, prefix: &str) -> Result<Vec<(String, u64)>>;
    /// Remove the entry of `of` under every kind of `lib`, and say how many
    /// were removed. Entries already gone are not an error.
    fn remove_derived(&self, lib: &LibraryId, of: &ContentHash) -> Result<u32>;
    /// Remove every entry of `lib` under each kind whose name starts with
    /// `prefix` (`faces-` takes the faces of every model version), and the
    /// kinds' folders, and say how many entries were removed.
    fn remove_derived_kinds(&self, lib: &LibraryId, prefix: &str) -> Result<u32>;
}

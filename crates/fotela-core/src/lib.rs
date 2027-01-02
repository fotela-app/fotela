//! The core of fotela: everything between the command line and the storage,
//! media and index layers.
//!
//! Three rules hold throughout (design doc §2):
//!
//! 1. The truth is the originals and the files under `meta/`. The index and
//!    `derived/` can be deleted at any time.
//! 2. Nothing here touches a path inside the data directory; blobs and
//!    metadata go through `BlobStore` / `MetaStore`.
//! 3. Truth files are written first, the index last. Whatever a crash leaves
//!    behind is either repaired on the next start or reported by `verify`.

pub mod accounts;
pub mod backup;
pub mod bring;
mod changes;
mod config;
mod detail;
mod dirlock;
mod env;
pub mod faces;
pub mod failpoint;
pub mod family;
mod import;
mod instance;
mod landmarks;
mod lease;
pub mod links;
mod merge;
pub mod mover;
mod ops;
mod pair;
pub mod photo;
mod places;
mod rebuild;
mod reextract;
mod repair;
mod scan;
pub mod search;
pub mod sharing;
pub mod similar;
pub mod takeout;
pub mod time_zone;
pub mod trash;
pub mod upload;
mod verify;
mod view;
pub mod watch;
pub mod writer;

pub use changes::{AlbumEntry, ChangeEntry, Changes, ChangesPage, feed_view};
pub use config::{
    Fixable, FixedSettings, OperatorSettings, PORT_ZERO, SearchHelperSettings, ServeSettings, SetAside, SignInSettings,
    WorkerSettings, operator_settings_at, set_aside,
};
pub use detail::{AlbumFile, AssetDetail};
pub use env::{AskPassphrase, Clock, Env, IdSource, LockChoice, OriginalsChoice, StorageOptions, SystemClock, SystemIds, Tuning};
pub use fotela_index::{CollectRow, GuestAsset, Looked, Marked, Placed, Position};
pub use fotela_media::{THUMB_VERSION, can_thumbnail, remote, worker};
pub use fotela_store::{BlobRead, Passphrase, RecoveryCode, Typed};
pub use fotela_store::{
    FaceModelFile, FaceModelsFolder, InstallError, PlacesFile, PlacesFolder, PlacesSource, PublishedFile, PublishedSource,
};
pub use fotela_store::{FsChecks, FsFamily, FsKind, s3};
pub use import::{FileOutcome, ImportReport, Skipped, StagedFile, UnitFile};
pub use instance::{ExternalFolder, Instance, LibraryStatus, Located, LookOnly, Opener, Resolved, Status};
pub use landmarks::{Landmarks, known as known_landmarks};
pub use lease::LeaseHandle;
pub use merge::{MergePair, MergeReport, Merged};
pub use ops::{Batched, GroupItem, ItemResult, MAX_BATCH, Submitted};
pub use pair::{PairReport, PairSkipped};
pub use places::{Borders, Place, PlaceName, known as known_places};
pub use rebuild::RebuildReport;
pub use reextract::{Held, ReextractReport};
pub use repair::AdoptReport;
pub use scan::{ORIGINAL_MISSING, ScanOptions, ScanReport, ScanRun};
pub use verify::{Issue, VerifyOptions, VerifyReport};
pub use view::{
    AlbumSummary, CacheBytes, Collection, HashReport, IndexReader, LibraryCounts, LibrarySummary, MAX_PAGE, Original, PersonItem,
    PersonPage, Shown, ShownAlbum, TagSummary, Thumb, ThumbSize, TimelineItem, TimelinePage, Viewer, heif_decoder, raw_helper,
    video_decoder,
};
pub use writer::Writer;

use std::path::PathBuf;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Store(fotela_store::StoreError),
    #[error(transparent)]
    Index(#[from] fotela_index::IndexError),
    #[error(transparent)]
    Format(#[from] fotela_protocol::FormatError),
    #[error("{}: {source}", path.display())]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    /// The data directory is not usable as asked (missing, wrong mode, held
    /// by another process, ...).
    #[error("{0}")]
    Environment(String),
    /// The request itself is wrong (unknown library, invalid operation, ...).
    #[error("{0}")]
    Rejected(String),
    /// Whoever runs the server has it look only: nothing in a library is added, changed or deleted.
    /// Not [`Error::Rejected`], which is about what was asked.
    #[error("nothing can be changed for now: this library can only be looked at and downloaded")]
    LookOnly,
    /// Too many originals wait to be moved to their storage. What was to come is fine, and has to
    /// come later.
    #[error("the storage of the originals is behind: nothing more is taken in until some of what waits has moved there")]
    StorageBehind,
    /// Truth files are damaged in a way that needs a human.
    #[error("{0}")]
    Damaged(String),
}

impl Error {
    /// The storage of the originals cannot be reached, which says nothing about an original.
    pub fn is_storage_away(&self) -> bool {
        matches!(self, Error::Store(fotela_store::StoreError::Unreachable(_)))
    }

    /// What was asked is refused and nothing was done: no reason for a server's writer to stop.
    pub fn is_refusal(&self) -> bool {
        self.is_storage_away() || matches!(self, Error::Rejected(_) | Error::LookOnly | Error::StorageBehind)
    }
}

impl From<fotela_store::StoreError> for Error {
    fn from(e: fotela_store::StoreError) -> Self {
        match e.is_damage() {
            true => Error::Damaged(e.to_string()),
            false => Error::Store(e),
        }
    }
}

impl From<rusqlite::Error> for Error {
    fn from(e: rusqlite::Error) -> Self {
        Error::Index(e.into())
    }
}

pub type Result<T> = std::result::Result<T, Error>;

pub(crate) fn io_err(path: &std::path::Path) -> impl FnOnce(std::io::Error) -> Error + '_ {
    move |source| Error::Io {
        path: path.to_owned(),
        source,
    }
}

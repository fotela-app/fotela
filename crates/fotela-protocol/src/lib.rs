//! On-disk formats and public data structures of fotela.
//!
//! This crate does no IO. Everything here is part of the durable format
//! (design doc §11): changing the meaning of an existing field means migrating
//! user data, so additions only.

pub mod accounts;
pub mod backup;
pub mod family;
pub mod ids;
pub mod instance;
pub mod journal;
pub mod links;
pub mod originals_list;
pub mod sidecar;
pub mod time;
pub mod trash;

pub use accounts::{ACCOUNTS_VERSION, Account, AccountsDoc, DEVICE_BY_CODE, Device, Grant, Group, Level, Role};
pub use backup::{BACKUP_DOC, BackupDoc, BackupTags, Part};
pub use family::{FAMILY_VERSION, FamilyDoc, Member, Picture, Relation};
pub use ids::{
    AccountId, AssetId, ContentHash, DeviceId, GroupId, IdError, InstanceId, LibraryId, LinkId, Locator, MemberId, SidecarKey,
    Slug,
};
pub use instance::{InstanceDoc, LibraryDoc, Mode};
pub use journal::{Op, PrevSegment, Record, SegmentHeader};
pub use links::{LINKS_VERSION, Link, LinkRelation, LinksDoc};
pub use originals_list::{CopyState, ListedOriginal, ORIGINALS_LIST, OriginalsList};
pub use sidecar::{BlobEntry, Exif, Exposure, Gps, Sidecar, SidecarFile, Source, Stub};
pub use time::{LocalDateTime, Timestamp};
pub use trash::{Leftover, Outcome, Planned, TRASH_FOLDER, TrashRun};

/// Version of the whole data-directory format, stored in `instance.json`.
/// A program refuses to open a directory whose version is newer than this.
pub const FORMAT_VERSION: u32 = 1;

/// Version of the metadata extractor. Bumped when re-extraction would produce
/// different facts; `fotela reextract` then rewrites older sidecars.
///
/// * 1: P0, facts from EXIF and the video container only.
/// * 2: the width and height of JPEG, PNG, GIF and WebP come from the file
///   header, read without decoding pixels, and win over an EXIF size.
/// * 3: Apple's content identifier (`exif.content_identifier`) is read from
///   pictures (the Apple MakerNote) and QuickTime videos.
/// * 4: a video's quarter turn (`exif.rotation`) is read from its track's
///   display matrix.
/// * 5: a picture's lens and exposure (`exif.lens_model` to
///   `exif.exposure_bias_ev`) are read from its EXIF.
pub const EXTRACTOR_VERSION: u32 = 5;

#[derive(Debug, thiserror::Error)]
pub enum FormatError {
    #[error("invalid JSON: {0}")]
    Json(#[from] serde_json::Error),
    #[error("unsupported {what} version {found} (this build understands up to {max})")]
    Version { what: &'static str, found: u64, max: u32 },
    #[error("{0}")]
    Invalid(String),
}

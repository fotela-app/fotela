//! What Google Takeout's JSON files say, and which media file each describes.
//!
//! Nothing here does IO: the caller passes in bytes and file names.

pub mod album;
pub mod pair;
pub mod sidecar;

/// The second tag of an asset whose Takeout taken time lies within a day of
/// its upload time: on real exports these are often scanning or upload
/// sessions rather than capture times, so they are marked to be told apart.
pub const DATE_NEAR_UPLOAD: &str = "date near upload";

/// How close to the upload time a taken time is "near upload", in seconds.
pub const NEAR_UPLOAD_SECONDS: i64 = 24 * 60 * 60;

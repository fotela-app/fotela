//! Google Takeout: what its JSON files say, which media file each describes, and the source that
//! reads an unpacked export.
//!
//! `album`, `pair` and `sidecar` do no IO: the caller passes in bytes and file names. `source`
//! reads the export from disk and writes nothing.

pub mod album;
pub mod pair;
pub mod sidecar;
mod source;

pub use source::{ABOUT, Takeout};

/// The second tag of an asset whose Takeout taken time lies within a day of
/// its upload time: on real exports these are often scanning or upload
/// sessions rather than capture times, so they are marked to be told apart.
pub const DATE_NEAR_UPLOAD: &str = "date near upload";

/// How close to the upload time a taken time is "near upload", in seconds.
pub const NEAR_UPLOAD_SECONDS: i64 = 24 * 60 * 60;

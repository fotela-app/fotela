//! Whether two pictures are the same one, and which of them holds more: what the search for
//! similar photos asks of pictures. Nothing here knows of libraries, times or names.

pub mod fingerprint;
pub mod lineup;
pub mod quality;

/// Another limit or another step in here is another version: what was found under the old one is
/// looked at again.
pub const VERSION: u32 = 1;

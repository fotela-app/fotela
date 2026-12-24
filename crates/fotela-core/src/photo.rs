//! The original of a photo that something is to be made of.

use fotela_index::PrimaryBlob;
use fotela_media::Stored;
use fotela_store::BlobRead;
use std::io::BufReader;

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
    pub reader: BufReader<Box<dyn BlobRead>>,
    pub mime: String,
    pub stored: Stored,
}

impl Original {
    pub(crate) fn of(file: Box<dyn BlobRead>, blob: &PrimaryBlob) -> Original {
        Original {
            reader: BufReader::new(file),
            mime: blob.mime.clone(),
            stored: Stored {
                orientation: blob.orientation,
                size: blob.dimensions,
                duration_ms: blob.duration_ms,
            },
        }
    }
}

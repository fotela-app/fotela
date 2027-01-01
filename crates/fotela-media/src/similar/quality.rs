//! How much real detail an original holds, so that of copies of one picture the best can be named:
//! a small photo blown up, or a large one saved badly, does not win for its pixels.

use crate::{Source, Stored, ThumbError};
use std::cmp::Ordering;

/// What was measured of one original.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Quality {}

impl Quality {
    /// The better is the greater. Equal: of like quality.
    pub fn compare(&self, _other: &Quality) -> Ordering {
        unimplemented!("similar-photos 05")
    }
}

/// Measures an original at its full size. A DNG is not measured: whoever calls knows its place.
pub fn measure<R: Source>(_original: R, _mime: &str, _stored: Stored) -> Result<Quality, ThumbError> {
    unimplemented!("similar-photos 05")
}

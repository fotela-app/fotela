//! Laying one thumbnail over another: whether the two are one picture of which one was cropped, was
//! given borders or was slightly turned.

use image::RgbImage;

/// A thumbnail made ready to be laid over others: in grey, with its corner points.
pub struct Prepared {}

/// Which of two pictures shows the whole of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Whole {
    /// Neither is known to show more than the other.
    Neither,
    First,
    Second,
}

/// Two pictures that are one.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LinedUp {
    /// How well they agree where they overlap, at most 1.
    pub score: f32,
    pub whole: Whole,
}

pub fn prepare(_tile: &RgbImage) -> Prepared {
    unimplemented!("similar-photos 04")
}

/// How `first` lies over `second`; none when they are not one picture.
pub fn line_up(_first: &Prepared, _second: &Prepared) -> Option<LinedUp> {
    unimplemented!("similar-photos 04")
}

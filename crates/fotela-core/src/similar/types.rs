//! What the parts of the search for similar photos hand one another. Every `usize` is a place in
//! the list of [`SimilarPhoto`](fotela_index::SimilarPhoto)s the value was made from.

use fotela_media::similar::lineup::Whole;
use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// The same picture.
    Copies,
    /// Different pictures of one moment.
    Shots,
}

/// How two photos of a group of copies match.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum How {
    Fingerprint,
    LinedUp,
    /// The pictures are alike, and so may be two shots of a fast burst: the files record the same
    /// second and the same number of pixels.
    SameSecond,
    /// A RAW and the camera's own picture of the same shot, or a copy of that picture.
    Raw,
}

/// Why a photo is the recommended one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    MostDetail,
    Raw,
    HasDetails,
    HasVideo,
    WholePicture,
    Sharpest,
    OnlyDifferenceIsSize,
    ImportedFirst,
}

/// Why a group is not settled together with many others unless a person includes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Uncertain {
    LinedUp,
    SameSecond,
    KeptBefore,
    RawPair,
    /// Of shots: which one is the sharpest is not known, as the detail of one or more of them
    /// cannot be measured (a RAW is not).
    NotMeasured,
}

/// Two pictures that came out as the same one, before their times are looked at. `a` < `b`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pair {
    pub a: usize,
    pub b: usize,
    pub by: By,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum By {
    Fingerprint,
    /// With which of `a` (first) and `b` (second) shows the whole picture.
    LinedUp(Whole),
}

/// Two photos of a group of copies that match. `a` < `b`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Match {
    pub a: usize,
    pub b: usize,
    pub how: How,
    pub whole: Whole,
}

/// Photos that belong together.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cluster {
    pub kind: Kind,
    /// Two or more, ascending.
    pub photos: Vec<usize>,
    /// None for shots: each was compared with the first alone.
    pub matches: Vec<Match>,
    /// Each RAW with its picture.
    pub raw_pairs: Vec<(usize, usize)>,
}

/// The photo each choice keeps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Choices {
    pub recommended: usize,
    pub largest: usize,
    pub smallest: usize,
    pub best: usize,
    /// Why `recommended` is.
    pub reason: Reason,
}

/// Photos a person is asked about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group {
    /// The smallest asset id in it.
    pub id: String,
    pub cluster: Cluster,
    pub choices: Choices,
    /// Ascending, without repeats.
    pub uncertain: Vec<Uncertain>,
    /// The pairs of it that a person chose to keep together before.
    pub kept_with: Vec<(usize, usize)>,
    /// The journal number of the last such decision about two or more of its photos, or 0.
    pub decided: u64,
}

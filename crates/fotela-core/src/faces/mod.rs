//! Faces: questions to ask a person, from the faces a detector found and the
//! decisions people have made (the face-clustering change, decisions 1, 2, 5,
//! 6 and 8).
//!
//! A person makes and names people; which other photos they are in is matched.
//! Nothing here reads or writes anything: the caller hands in the detected faces
//! and the decisions from the index, [`attach`] lands each recorded decision on a
//! face found now, and [`propose`] returns the faces that match a named person (a
//! [`Suggestion`]), which count as theirs without being asked about until someone
//! says otherwise ([`matches`]), and the questions "Who is this?" (a [`Group`]).
//! Only faces people named are what others are compared with. Neither ever contradicts a
//! decision: two faces of one asset are two people, a face rejected for a
//! person is never suggested for them, and an assigned face is never asked
//! about again. The same input gives the same proposal, whatever its order.

mod attach;
mod cluster;
mod library;
mod matched;
mod propose;
mod shown;
mod suggest;
mod vectors;

pub use attach::{Attached, attach};
pub use library::{LibraryFaces, Looked, candidates};
pub use matched::{Difference, difference, matches};
pub use propose::propose;
pub use shown::{AssetFaces, FaceState, Person, ShownFace, face_jpeg, shown_faces};

/// The helper and its models, for those above this crate.
pub use fotela_index::{FaceDecision, FaceDecisions, FaceMatch, FaceSettings, PersonFace, Verdict};
pub use fotela_media::faces::{
    DESCRIBE_SIDE, DIR_ENV, FaceEngine, FaceHelper, FaceModel, Found, PhotoFaces, found_in, helper_in, model_of_version,
    this_helper,
};

use fotela_protocol::journal::FaceRef;

/// What fotela publishes of `model`, for `serve` to download when an administrator asks; none for
/// one that ships with fotela. `scripts/face-models/pins.sh` has the same file.
pub fn published(model: FaceModel) -> Option<fotela_store::FaceModelFile> {
    match model {
        FaceModel::SFace => None,
        FaceModel::EdgeFace => Some(fotela_store::FaceModelFile {
            name: model.file().to_owned(),
            published: fotela_store::PublishedFile {
                id: "face-edgeface-1".to_owned(),
                url: "https://github.com/fotela-app/fotela/releases/download/face-edgeface-1/edgeface_base.onnx.gz".to_owned(),
                size: 67_692_913,
                sha256: "537aa22c9bf55b0d2fff8fd7db20f4962b986019f2f105b441e41586a2514f86".to_owned(),
                unpacked: 73_084_324,
            },
            notice: include_str!("../../../../scripts/face-models/NOTICE-EdgeFace").to_owned(),
        }),
    }
}

/// The derived kind of a model version (`sface-d7911c85` gives
/// `faces-sface-d7911c85`): vectors of two versions are never compared, so
/// each has its own entries.
pub fn kind(version: &str) -> String {
    format!("faces-{version}")
}

/// One face a detector found, and its vector from the recognition model.
#[derive(Debug, Clone, PartialEq)]
pub struct Detected {
    /// Its asset and its box, in the journal's units (1/10000 of the
    /// displayed width and height).
    pub face: FaceRef,
    /// The recognition model's vector, unit length. A vector that is not of
    /// the model's dimension, or not finite and non-zero, sets the face aside.
    pub vector: Vec<f32>,
    /// The detector's confidence, 0 to 1.
    pub score: f32,
    /// The box's shorter side in pixels of the photo at full size, as shown
    /// upright. When the photo's size is not known, in pixels of the picture
    /// the vector was computed from (the preview, or a cut from the original
    /// for a face small there), which says less: a far-away face cut again
    /// reads as large.
    pub short_side_px: u32,
    /// The box's shorter side as a share of the photo's shorter side; `None`
    /// when the photo's size is not known.
    pub share: Option<f32>,
    /// When the asset was taken, on one scale for the whole library (the
    /// index's `sort_ts`, say); only differences count. `None` for an
    /// undated asset.
    pub captured: Option<i64>,
}

/// How one recognition model is operated. Every threshold is a cosine
/// similarity between unit vectors.
///
/// **Uncalibrated.** These are starting values chosen by reasoning, not
/// measured on labelled faces; task 1.1 of the change calibrates them. They
/// lean towards precision, because a missed match costs a later question and
/// a wrong one costs a person's trust:
///
/// - OpenCV documents 0.363 as SFace's match threshold, and ArcFace-family
///   models such as EdgeFace are commonly operated near 0.3 to 0.4. Those are
///   verification points for one pair; every value here is above them.
/// - The first pass joins single pairs and its joins chain, so a false match
///   rate that is harmless for one pair is not harmless over a library's
///   10^9 pairs. Similarities between unrelated vectors spread as
///   1/sqrt(dimension), twice as wide at SFace's 128 as at EdgeFace's 512, so
///   SFace's first pass starts higher.
/// - The second pass and the suggestions compare a face or a group with many
///   faces at once (a median, a mean of the nearest references), which is
///   steadier than one pair, so they start lower than the first pass, at 0.5
///   for both models. In the one real-library measurement found (Immich,
///   84,332 pairs of different people, ArcFace-family antelopev2), no pair was
///   matched at 0.5 and three were at 0.45.
/// - The detector is YuNet for both models; 0.9 keeps its confident
///   detections only.
/// - A face too small to see clearly is not asked about: under 44 pixels in
///   the photo at full size (upscaled about two and a half times to the
///   112-pixel recognition input), or under 3% of the photo's shorter side
///   (someone far away, mostly a stranger). On one real library (2026-12-07)
///   this pair sets aside 4 of the 346 faces named by hand, and 95 of the
///   1,342 others the detector is sure of; see `docs/architecture/faces.md`.
///   At 48 pixels Michael Collins, 48 pixels across in the Apollo 11
///   photograph the helper is checked on, would sit on the bar.
/// - Two faces of one person at 0.9 or more are near-identical (a burst, the
///   same moment twice): asked about once, which on one real library
///   (2026-12-07) asked about the same faces in fewer questions; see
///   `docs/architecture/faces.md`.
/// - Three faces make a group, as in the measured Immich library
///   (`minFaces` = 3).
/// - The collapse guard follows Immich issues #12450 (about 200 unrelated
///   photos merged into one person) and #25546 (45,000 of 60,000 faces
///   tagged as one person).
#[derive(Debug, Clone, PartialEq)]
pub struct Params {
    /// The length of the model's vectors.
    pub dimension: usize,
    /// A face the detector is less sure of takes no part.
    pub min_score: f32,
    /// A face with a shorter side, in pixels of the photo at full size,
    /// takes no part...
    pub min_face_px: u32,
    /// ...nor one whose shorter side is a smaller share of the photo's.
    pub min_face_share: f32,
    /// The first pass joins two faces at or above this.
    pub first_pass: f32,
    /// The second pass merges two groups whose median similarity is at or
    /// above this.
    pub merge: f32,
    /// A face is suggested for a person whose references it matches at or
    /// above this...
    pub suggest: f32,
    /// ...and at least this much better than it matches anyone else.
    pub suggest_margin: f32,
    /// A face suggested for a person that matches another face suggested for
    /// them at or above this is asked about with it, in one question (the
    /// frames of a burst, say).
    pub alike: f32,
    /// A smaller group is not offered.
    pub min_group: usize,
    /// A set of faces whose mean pairwise similarity is above this has
    /// collapsed...
    pub collapse_cohesion: f32,
    /// ...when it holds at least this many faces: a burst of a few frames of
    /// one face is near-identical too, and is no collapse.
    pub collapse_cohesion_from: usize,
    /// A group holding more than this share of the faces taking part has
    /// collapsed...
    pub collapse_share: f32,
    /// ...when at least this many faces take part.
    pub collapse_share_from: usize,
}

impl Params {
    /// The starting values for a face model `faces.model` may name, `None`
    /// for a model this build does not know.
    pub fn for_model(model: &str) -> Option<Params> {
        let (dimension, first_pass, merge, suggest) = match model {
            "sface" => (128, 0.60, 0.50, 0.50),
            "edgeface" => (512, 0.55, 0.50, 0.50),
            _ => return None,
        };
        Some(Params {
            dimension,
            min_score: 0.9,
            min_face_px: 44,
            min_face_share: 0.03,
            first_pass,
            merge,
            suggest,
            suggest_margin: 0.05,
            alike: 0.9,
            min_group: 3,
            collapse_cohesion: 0.95,
            collapse_cohesion_from: 10,
            collapse_share: 0.5,
            collapse_share_from: 200,
        })
    }

    /// Why `face` cannot be seen clearly enough to ask about, if it cannot:
    /// the detector is not sure of it ([`Reason::LowScore`]), or it is small
    /// ([`Reason::Small`]). The one bar for the proposal and for the faces a
    /// photo's detail shows.
    pub fn unclear(&self, face: &Detected) -> Option<Reason> {
        if face.score.is_nan() || face.score < self.min_score {
            Some(Reason::LowScore)
        } else if face.short_side_px < self.min_face_px || face.share.is_some_and(|s| s < self.min_face_share) {
            Some(Reason::Small)
        } else {
            None
        }
    }
}

/// What to ask a person about a library's faces. A face is in at most one
/// of `suggestions` (asked about or alike), `groups` and `set_aside`; a face
/// a person assigned or ignored is in none. Every list is sorted, so the same input always gives
/// the same proposal.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Proposal {
    /// "Is this Mum?", by person id.
    pub suggestions: Vec<Suggestion>,
    /// "Who is this?", the largest first.
    pub groups: Vec<Group>,
    /// Faces nobody decided about that are not asked about, and why, by face.
    pub set_aside: Vec<SetAside>,
    /// Recorded decisions that landed on no face found now, for a person to
    /// look at: never dropped.
    pub unmatched: FaceDecisions,
    /// (the face found, the skipped box as recorded), as [`Attached::skipped`]:
    /// a skipped face takes part as any other, and is asked about apart.
    pub skipped: Vec<(FaceRef, FaceRef)>,
}

/// Faces that may be one person who has references.
#[derive(Debug, Clone, PartialEq)]
pub struct Suggestion {
    pub person_id: String,
    /// One question each, the most similar first. At most one face per asset,
    /// counting those alike.
    pub faces: Vec<Asked>,
}

impl Suggestion {
    /// The similarity of the most similar face.
    pub fn best(&self) -> f32 {
        self.faces[0].similarity
    }

    /// Every face suggested, each asked about or alike.
    pub fn every_face(&self) -> impl Iterator<Item = &FaceRef> {
        self.faces.iter().flat_map(Asked::every_face)
    }
}

/// "Is this Mum?" about one face, and the faces near-identical to it
/// ([`Params::alike`]) that the same answer answers.
#[derive(Debug, Clone, PartialEq)]
pub struct Asked {
    pub face: FaceRef,
    /// How closely the face matches the person's nearest references.
    pub similarity: f32,
    /// Faces of other assets, the most like `face` first: at most
    /// [`ALIKE_AT_MOST`].
    pub alike: Vec<Scored>,
}

impl Asked {
    /// The face asked about, then those alike.
    pub fn every_face(&self) -> impl Iterator<Item = &FaceRef> {
        std::iter::once(&self.face).chain(self.alike.iter().map(|a| &a.face))
    }
}

/// A question about a face lists this many faces alike at most; more make
/// another question.
pub const ALIKE_AT_MOST: usize = 8;

#[derive(Debug, Clone, PartialEq)]
pub struct Scored {
    pub face: FaceRef,
    /// How closely the face matches the person's nearest references.
    pub similarity: f32,
}

/// Faces that may be one person nobody has named, no two on one asset.
#[derive(Debug, Clone, PartialEq)]
pub struct Group {
    /// In (asset, box) order.
    pub faces: Vec<FaceRef>,
    /// The mean similarity of the group's pairs of faces.
    pub cohesion: f32,
}

impl Group {
    /// The group's first face, which names it for as long as the group keeps
    /// that face.
    pub fn id(&self) -> &FaceRef {
        &self.faces[0]
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SetAside {
    pub face: FaceRef,
    pub reason: Reason,
}

/// Why a face nobody decided about is not asked about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Reason {
    /// Another detection of the asset has the same box; the two cannot be
    /// told apart.
    SameBox,
    /// Its vector is not of the model's dimension, or not finite and non-zero.
    Vector,
    /// The detector's score is below [`Params::min_score`].
    LowScore,
    /// Its shorter side is below [`Params::min_face_px`], or below
    /// [`Params::min_face_share`] of the photo's.
    Small,
    /// It is in a group, or a person's suggestions, whose vectors barely
    /// differ ([`Params::collapse_cohesion`]).
    NearIdentical,
    /// It is in a group holding too large a share of the library's faces
    /// ([`Params::collapse_share`]).
    TooLarge,
}

#[cfg(test)]
mod tests {
    use super::kind;

    #[test]
    fn each_model_version_has_its_own_kind() {
        assert_eq!(kind("sface-d7911c85"), "faces-sface-d7911c85");
        assert!(kind("edgeface-233ad9e1").len() <= 32);
    }
}

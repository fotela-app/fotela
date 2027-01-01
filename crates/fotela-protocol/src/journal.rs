//! Operation journal (design doc §5.4): per-library, segmented JSON Lines.
//!
//! Frozen with v1: the record envelope, the segment header, and the meaning
//! of the operations below. New operations may be added; readers skip what
//! they do not know.

use crate::{ContentHash, FormatError, Timestamp};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub const JOURNAL_VERSION: u32 = 1;

/// Field names accepted by `field.set` / `field.clear`.
pub mod field {
    /// Value: a string.
    pub const TITLE: &str = "title";
    /// Value: a string.
    pub const DESCRIPTION: &str = "description";
    /// Value: `{"local": "YYYY-MM-DDTHH:MM:SS", "offset_min": <int, optional>}`.
    pub const CAPTURED: &str = "captured";
    /// Value: `{"lat": <number>, "lon": <number>}`.
    pub const GPS: &str = "gps";
    /// Value: an integer from 1 to 5. Added in web-icloud-look (2026-12).
    pub const RATING: &str = "rating";
    pub const ALL: [&str; 5] = [TITLE, DESCRIPTION, CAPTURED, GPS, RATING];
}

pub fn segment_file_name(first_seq: u64) -> String {
    format!("seg-{first_seq:012}.jsonl")
}

/// The `first_seq` encoded in a segment file name.
pub fn parse_segment_file_name(name: &str) -> Option<u64> {
    let digits = name.strip_prefix("seg-")?.strip_suffix(".jsonl")?;
    if digits.len() == 12 && digits.bytes().all(|c| c.is_ascii_digit()) {
        digits.parse().ok()
    } else {
        None
    }
}

/// First line of every segment file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SegmentHeader {
    /// Always `"segment"`.
    #[serde(rename = "type")]
    pub kind: String,
    pub v: u32,
    pub first_seq: u64,
    /// Digest of the previous, now sealed, segment. Absent in the first one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prev: Option<PrevSegment>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrevSegment {
    pub name: String,
    pub records: u64,
    pub last_seq: u64,
    /// BLAKE3 of the whole previous segment file, hex.
    pub blake3: String,
}

impl SegmentHeader {
    pub fn new(first_seq: u64, prev: Option<PrevSegment>) -> Self {
        Self {
            kind: "segment".into(),
            v: JOURNAL_VERSION,
            first_seq,
            prev,
        }
    }

    /// One line, with the trailing newline.
    pub fn to_line(&self) -> Vec<u8> {
        let mut out = serde_json::to_vec(self).expect("header serialises");
        out.push(b'\n');
        out
    }

    pub fn parse(line: &[u8]) -> Result<Self, FormatError> {
        let h: Self = serde_json::from_slice(line)?;
        if h.kind != "segment" {
            return Err(FormatError::Invalid(format!("segment header has type {:?}", h.kind)));
        }
        if h.v == 0 || h.v > JOURNAL_VERSION {
            return Err(FormatError::Version {
                what: "journal segment",
                found: h.v as u64,
                max: JOURNAL_VERSION,
            });
        }
        Ok(h)
    }
}

/// One journal record.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Record {
    pub v: u32,
    /// Monotonic within a library, starting at 1, no gaps.
    pub seq: u64,
    pub ts: Timestamp,
    /// Who made it: `user:<account_id>` (a session or a device), `web` (the
    /// page with no account), `user:local` and `cli` (commands), `scan`,
    /// `takeout`, `time-zone`, `trash`, `recovery`. Free text; nothing parses it.
    pub actor: String,
    /// Client-chosen idempotency key (a ULID).
    pub op_id: String,
    pub op: String,
    pub args: Value,
}

impl Record {
    /// One line, without the trailing newline.
    pub fn to_line(&self) -> Vec<u8> {
        serde_json::to_vec(self).expect("record serialises")
    }

    pub fn parse(line: &[u8]) -> Result<Self, FormatError> {
        let r: Self = serde_json::from_slice(line)?;
        if r.v == 0 || r.v > JOURNAL_VERSION {
            return Err(FormatError::Version {
                what: "journal record",
                found: r.v as u64,
                max: JOURNAL_VERSION,
            });
        }
        Ok(r)
    }

    /// `Ok(None)` when the operation is one this build does not know.
    pub fn parsed_op(&self) -> Result<Option<Op>, FormatError> {
        Op::parse(&self.op, &self.args)
    }
}

/// The most faces one record may name: as many as the assets of one batch.
pub const MAX_FACES: usize = 1000;

/// The most photos one `asset.distinct` may name.
pub const MAX_DISTINCT: usize = 1000;

/// The longest name a person may have, in characters, once trimmed.
pub const MAX_PERSON_NAME: usize = 200;

/// The longest name of a face model, in characters.
pub const MAX_FACE_MODEL: usize = 32;

/// Whether `model` may name a face model: 1 to [`MAX_FACE_MODEL`] of `[a-z0-9-]`.
pub fn valid_face_model(model: &str) -> bool {
    !model.is_empty()
        && model.len() <= MAX_FACE_MODEL
        && model
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
}

/// The actor of what a guest causes through a collect link: `link:<link_id>`
/// (an account's is `user:<account_id>`). Added in family-and-friends (2026-12).
pub const LINK_ACTOR: &str = "link:";

/// The actor of what a guest causes through the collect link `link_id`.
pub fn link_actor(link_id: &str) -> String {
    format!("{LINK_ACTOR}{link_id}")
}

/// The link id of a `link:<link_id>` actor; `None` for any other actor.
pub fn actor_link(actor: &str) -> Option<&str> {
    actor.strip_prefix(LINK_ACTOR).filter(|id| crate::ids::is_ulid(id))
}

/// The longest name a guest may give, in characters.
pub const MAX_GUEST_NAME: usize = 64;

/// Whether `name` may be a guest's name: 1 to [`MAX_GUEST_NAME`] characters,
/// none of them a control character, not only spaces. It stays in the journal
/// for good.
pub fn valid_guest_name(name: &str) -> bool {
    let n = name.chars().count();
    (1..=MAX_GUEST_NAME).contains(&n) && !name.trim().is_empty() && !name.chars().any(char::is_control)
}

/// Whether `id` is a guest id: 32 lower-case hexadecimal characters.
pub fn valid_guest_id(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}

/// Whether `id` may name an album or a person: 1 to 64 of `[A-Za-z0-9_-]`.
pub fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
}

/// Where a face is in its asset: a rectangle from the top left corner, in
/// units of 1/10000 of the asset's displayed width and height (after
/// orientation). Written `[x, y, w, h]`. Every value of this type has at
/// least one unit of width and height and lies inside the picture.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "[u16; 4]", into = "[u16; 4]")]
pub struct FaceBox {
    x: u16,
    y: u16,
    w: u16,
    h: u16,
}

impl FaceBox {
    /// The picture's width and height in a box's units.
    pub const FULL: u16 = 10_000;

    /// `None` unless the box has some width and height and lies inside the picture.
    pub fn new(x: u16, y: u16, w: u16, h: u16) -> Option<Self> {
        let inside = |at: u16, len: u16| len >= 1 && u32::from(at) + u32::from(len) <= u32::from(Self::FULL);
        (inside(x, w) && inside(y, h)).then_some(Self { x, y, w, h })
    }
}

impl TryFrom<[u16; 4]> for FaceBox {
    type Error = String;
    fn try_from([x, y, w, h]: [u16; 4]) -> Result<Self, String> {
        Self::new(x, y, w, h).ok_or_else(|| format!("the face box [{x}, {y}, {w}, {h}] has no size or is not inside the picture"))
    }
}

impl From<FaceBox> for [u16; 4] {
    fn from(b: FaceBox) -> Self {
        [b.x, b.y, b.w, b.h]
    }
}

/// One face: its asset and where it is in it, `{"asset": ..., "box": [x, y, w, h]}`.
/// A face is named this way, never by a model's identifier, so that decisions
/// outlive the model that found the face.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct FaceRef {
    pub asset: String,
    #[serde(rename = "box")]
    pub face_box: FaceBox,
}

/// The journal's operations: those of P0 and the ones marked as added
/// later. Asset, album and person ids are kept as plain strings: replay must
/// tolerate references to things that no longer exist.
#[derive(Debug, Clone, PartialEq)]
pub enum Op {
    TagAdd {
        assets: Vec<String>,
        tag: String,
    },
    TagRemove {
        assets: Vec<String>,
        tag: String,
    },
    FavoriteSet {
        assets: Vec<String>,
        value: bool,
    },
    AlbumCreate {
        album_id: String,
        title: String,
    },
    AlbumRename {
        album_id: String,
        title: String,
    },
    AlbumDelete {
        album_id: String,
    },
    AlbumAdd {
        album_id: String,
        assets: Vec<String>,
    },
    AlbumRemove {
        album_id: String,
        assets: Vec<String>,
    },
    /// Switches showing the album to the accounts named on it on or off; the
    /// list is kept either way. Added in share-albums (2026-12).
    AlbumShare {
        album_id: String,
        shared: bool,
    },
    /// Names an account the album is shown to while sharing is on. `level`
    /// is `reader`, the only level there is so far; ids and the level are
    /// kept as written, and checked where they are applied.
    AlbumGrant {
        album_id: String,
        account_id: String,
        level: String,
    },
    /// Takes an account off the album.
    AlbumRevoke {
        album_id: String,
        account_id: String,
    },
    /// Makes the album's collect link `link_id` or, for one already made,
    /// states its whole state again: when it ends (`None`: never), whether it
    /// is on, whether a guest's files wait for a writer (`review`), and
    /// whether guests see the album. The token is never here (`links.json`).
    /// Added in family-and-friends (2026-12), with the three below.
    AlbumCollect {
        album_id: String,
        link_id: String,
        ends: Option<crate::Timestamp>,
        on: bool,
        review: bool,
        guests_see: bool,
    },
    /// Removes a collect link for good: its id never works again.
    AlbumCollectRemove {
        album_id: String,
        link_id: String,
    },
    /// The asset came through a collect link, from the guest `guest_id` (a
    /// hash of the guest's secret) who gave `name`; `waiting` while a writer
    /// has not let it in.
    AssetGuest {
        asset_id: String,
        album_id: String,
        link_id: String,
        guest_id: String,
        name: String,
        waiting: bool,
    },
    /// A writer lets a waiting asset in.
    AssetRelease {
        asset_id: String,
    },
    /// Names a group of accounts (`groups` in the account document) the album
    /// is shown to while sharing is on; who is in the group is read when a
    /// request is answered. `level` is `reader`. Added in family-and-friends
    /// (2026-12).
    AlbumGrantGroup {
        album_id: String,
        group_id: String,
        level: String,
    },
    /// Takes a group off the album.
    AlbumRevokeGroup {
        album_id: String,
        group_id: String,
    },
    /// The account named stops being shown the album, whatever grant shows it,
    /// until an `album.grant` names it again. Sent only by that account.
    AlbumLeave {
        album_id: String,
        account_id: String,
    },
    FieldSet {
        asset: String,
        name: String,
        value: Value,
    },
    FieldClear {
        asset: String,
        name: String,
    },
    AssetTrash {
        assets: Vec<String>,
    },
    AssetRestore {
        assets: Vec<String>,
    },
    AssetPurge {
        asset: String,
        content_hashes: Vec<ContentHash>,
    },
    /// Names a new person of the library. Added in face-clustering (2026-12),
    /// with the nine below.
    PersonCreate {
        person_id: String,
        name: String,
    },
    PersonRename {
        person_id: String,
        name: String,
    },
    /// Moves every decision about `person_id` to `into`. The old id then
    /// stands for `into`.
    PersonMerge {
        person_id: String,
        into: String,
    },
    /// Forgets a person and every decision about them.
    PersonDelete {
        person_id: String,
    },
    /// This person is that member of the family (`meta/system/family.json`).
    /// A person has one member at most; the member may be one the library
    /// cannot otherwise see. Added in family-and-friends (2026-12).
    PersonLink {
        person_id: String,
        member_id: String,
    },
    /// This person is no member of the family.
    PersonUnlink {
        person_id: String,
    },
    /// These faces are this person. A face is one person's at most.
    FaceAssign {
        person_id: String,
        faces: Vec<FaceRef>,
    },
    /// These faces are not this person.
    FaceReject {
        person_id: String,
        faces: Vec<FaceRef>,
    },
    /// Takes back an assignment or a rejection of these faces for this person.
    FaceClear {
        person_id: String,
        faces: Vec<FaceRef>,
    },
    /// These faces are not to be named (not a face, or a stranger); `value`
    /// false takes that back.
    FaceIgnore {
        faces: Vec<FaceRef>,
        value: bool,
    },
    /// These faces were asked about, and the person chose to come back to
    /// them later; `value` false takes that back. A later assignment,
    /// rejection or ignoring of a face ends its skip. Added in face-clustering
    /// (2026-12-07), after the ten above.
    FaceSkip {
        faces: Vec<FaceRef>,
        value: bool,
    },
    /// The library's face switch.
    FacesEnable {
        value: bool,
    },
    /// The library's face model, kept as written: a later build may know
    /// more models than `sface` and `edgeface`, so what a value means is
    /// decided where it is used.
    FacesModel {
        model: String,
    },
    /// These photos were seen together and are all to stay: they are not asked about as similar
    /// again. Added in similar-photos (2026-12-31), as is taking it back.
    AssetDistinct {
        /// Given by whoever records it; taking it back names it.
        distinct_id: String,
        assets: Vec<String>,
    },
    /// Takes back that `asset.distinct` and no other (written as the same operation with `value`
    /// false).
    AssetDistinctClear {
        distinct_id: String,
    },
}

#[derive(Deserialize)]
struct AssetsTag {
    assets: Vec<String>,
    tag: String,
}
#[derive(Deserialize)]
struct AssetsValue {
    assets: Vec<String>,
    value: bool,
}
#[derive(Deserialize)]
struct AlbumTitle {
    album_id: String,
    title: String,
}
#[derive(Deserialize)]
struct AlbumOnly {
    album_id: String,
}
#[derive(Deserialize)]
struct AlbumAssets {
    album_id: String,
    assets: Vec<String>,
}
#[derive(Deserialize)]
struct AlbumShared {
    album_id: String,
    shared: bool,
}
#[derive(Deserialize)]
struct AlbumAccountLevel {
    album_id: String,
    account_id: String,
    level: String,
}
#[derive(Deserialize)]
struct AlbumAccount {
    album_id: String,
    account_id: String,
}
#[derive(Deserialize)]
struct AlbumCollectArgs {
    album_id: String,
    link_id: String,
    ends: Option<crate::Timestamp>,
    on: bool,
    review: bool,
    guests_see: bool,
}
#[derive(Deserialize)]
struct AlbumLink {
    album_id: String,
    link_id: String,
}
#[derive(Deserialize)]
struct AssetGuestArgs {
    asset_id: String,
    album_id: String,
    link_id: String,
    guest_id: String,
    name: String,
    waiting: bool,
}
#[derive(Deserialize)]
struct AssetOnly {
    asset_id: String,
}
#[derive(Deserialize)]
struct AlbumGroupLevel {
    album_id: String,
    group_id: String,
    level: String,
}
#[derive(Deserialize)]
struct AlbumGroup {
    album_id: String,
    group_id: String,
}
#[derive(Deserialize)]
struct FieldValue {
    asset: String,
    name: String,
    value: Value,
}
#[derive(Deserialize)]
struct FieldOnly {
    asset: String,
    name: String,
}
#[derive(Deserialize)]
struct AssetsOnly {
    assets: Vec<String>,
}
#[derive(Deserialize)]
struct Purge {
    asset: String,
    #[serde(default)]
    content_hashes: Vec<ContentHash>,
}
#[derive(Deserialize)]
struct PersonName {
    person_id: String,
    name: String,
}
#[derive(Deserialize)]
struct PersonOnly {
    person_id: String,
}
#[derive(Deserialize)]
struct PersonMember {
    person_id: String,
    member_id: String,
}
#[derive(Deserialize)]
struct PersonInto {
    person_id: String,
    into: String,
}
#[derive(Deserialize)]
struct PersonFaces {
    person_id: String,
    faces: Vec<FaceRef>,
}
#[derive(Deserialize)]
struct FacesValue {
    faces: Vec<FaceRef>,
    value: bool,
}
#[derive(Deserialize)]
struct ValueOnly {
    value: bool,
}
#[derive(Deserialize)]
struct ModelOnly {
    model: String,
}
#[derive(Deserialize)]
struct DistinctValue {
    distinct_id: String,
    value: bool,
}

impl Op {
    pub fn parse(op: &str, args: &Value) -> Result<Option<Self>, FormatError> {
        fn de<T: serde::de::DeserializeOwned>(args: &Value) -> Result<T, FormatError> {
            Ok(T::deserialize(args)?)
        }
        let parsed = match op {
            "tag.add" => {
                let a: AssetsTag = de(args)?;
                Op::TagAdd {
                    assets: a.assets,
                    tag: a.tag,
                }
            }
            "tag.remove" => {
                let a: AssetsTag = de(args)?;
                Op::TagRemove {
                    assets: a.assets,
                    tag: a.tag,
                }
            }
            "favorite.set" => {
                let a: AssetsValue = de(args)?;
                Op::FavoriteSet {
                    assets: a.assets,
                    value: a.value,
                }
            }
            "album.create" => {
                let a: AlbumTitle = de(args)?;
                Op::AlbumCreate {
                    album_id: a.album_id,
                    title: a.title,
                }
            }
            "album.rename" => {
                let a: AlbumTitle = de(args)?;
                Op::AlbumRename {
                    album_id: a.album_id,
                    title: a.title,
                }
            }
            "album.delete" => {
                let a: AlbumOnly = de(args)?;
                Op::AlbumDelete { album_id: a.album_id }
            }
            "album.add" => {
                let a: AlbumAssets = de(args)?;
                Op::AlbumAdd {
                    album_id: a.album_id,
                    assets: a.assets,
                }
            }
            "album.remove" => {
                let a: AlbumAssets = de(args)?;
                Op::AlbumRemove {
                    album_id: a.album_id,
                    assets: a.assets,
                }
            }
            "album.share" => {
                let a: AlbumShared = de(args)?;
                Op::AlbumShare {
                    album_id: a.album_id,
                    shared: a.shared,
                }
            }
            "album.grant" => {
                let a: AlbumAccountLevel = de(args)?;
                Op::AlbumGrant {
                    album_id: a.album_id,
                    account_id: a.account_id,
                    level: a.level,
                }
            }
            "album.revoke" => {
                let a: AlbumAccount = de(args)?;
                Op::AlbumRevoke {
                    album_id: a.album_id,
                    account_id: a.account_id,
                }
            }
            "album.collect" => {
                let a: AlbumCollectArgs = de(args)?;
                Op::AlbumCollect {
                    album_id: a.album_id,
                    link_id: a.link_id,
                    ends: a.ends,
                    on: a.on,
                    review: a.review,
                    guests_see: a.guests_see,
                }
            }
            "album.collect_remove" => {
                let a: AlbumLink = de(args)?;
                Op::AlbumCollectRemove {
                    album_id: a.album_id,
                    link_id: a.link_id,
                }
            }
            "asset.guest" => {
                let a: AssetGuestArgs = de(args)?;
                Op::AssetGuest {
                    asset_id: a.asset_id,
                    album_id: a.album_id,
                    link_id: a.link_id,
                    guest_id: a.guest_id,
                    name: a.name,
                    waiting: a.waiting,
                }
            }
            "asset.release" => Op::AssetRelease {
                asset_id: de::<AssetOnly>(args)?.asset_id,
            },
            "album.grant_group" => {
                let a: AlbumGroupLevel = de(args)?;
                Op::AlbumGrantGroup {
                    album_id: a.album_id,
                    group_id: a.group_id,
                    level: a.level,
                }
            }
            "album.revoke_group" => {
                let a: AlbumGroup = de(args)?;
                Op::AlbumRevokeGroup {
                    album_id: a.album_id,
                    group_id: a.group_id,
                }
            }
            "album.leave" => {
                let a: AlbumAccount = de(args)?;
                Op::AlbumLeave {
                    album_id: a.album_id,
                    account_id: a.account_id,
                }
            }
            "field.set" => {
                let a: FieldValue = de(args)?;
                Op::FieldSet {
                    asset: a.asset,
                    name: a.name,
                    value: a.value,
                }
            }
            "field.clear" => {
                let a: FieldOnly = de(args)?;
                Op::FieldClear {
                    asset: a.asset,
                    name: a.name,
                }
            }
            "asset.trash" => Op::AssetTrash {
                assets: de::<AssetsOnly>(args)?.assets,
            },
            "asset.restore" => Op::AssetRestore {
                assets: de::<AssetsOnly>(args)?.assets,
            },
            "asset.purge" => {
                let a: Purge = de(args)?;
                Op::AssetPurge {
                    asset: a.asset,
                    content_hashes: a.content_hashes,
                }
            }
            "person.create" => {
                let a: PersonName = de(args)?;
                Op::PersonCreate {
                    person_id: a.person_id,
                    name: a.name,
                }
            }
            "person.rename" => {
                let a: PersonName = de(args)?;
                Op::PersonRename {
                    person_id: a.person_id,
                    name: a.name,
                }
            }
            "person.merge" => {
                let a: PersonInto = de(args)?;
                Op::PersonMerge {
                    person_id: a.person_id,
                    into: a.into,
                }
            }
            "person.delete" => Op::PersonDelete {
                person_id: de::<PersonOnly>(args)?.person_id,
            },
            "person.link" => {
                let a: PersonMember = de(args)?;
                Op::PersonLink {
                    person_id: a.person_id,
                    member_id: a.member_id,
                }
            }
            "person.unlink" => Op::PersonUnlink {
                person_id: de::<PersonOnly>(args)?.person_id,
            },
            "face.assign" => {
                let a: PersonFaces = de(args)?;
                Op::FaceAssign {
                    person_id: a.person_id,
                    faces: a.faces,
                }
            }
            "face.reject" => {
                let a: PersonFaces = de(args)?;
                Op::FaceReject {
                    person_id: a.person_id,
                    faces: a.faces,
                }
            }
            "face.clear" => {
                let a: PersonFaces = de(args)?;
                Op::FaceClear {
                    person_id: a.person_id,
                    faces: a.faces,
                }
            }
            "face.ignore" => {
                let a: FacesValue = de(args)?;
                Op::FaceIgnore {
                    faces: a.faces,
                    value: a.value,
                }
            }
            "face.skip" => {
                let a: FacesValue = de(args)?;
                Op::FaceSkip {
                    faces: a.faces,
                    value: a.value,
                }
            }
            "faces.enable" => Op::FacesEnable {
                value: de::<ValueOnly>(args)?.value,
            },
            "faces.model" => Op::FacesModel {
                model: de::<ModelOnly>(args)?.model,
            },
            "asset.distinct" => {
                let DistinctValue { distinct_id, value } = de(args)?;
                if value {
                    Op::AssetDistinct {
                        distinct_id,
                        assets: de::<AssetsOnly>(args)?.assets,
                    }
                } else {
                    Op::AssetDistinctClear { distinct_id }
                }
            }
            _ => return Ok(None),
        };
        match parsed.malformed() {
            Some(why) => Err(FormatError::Invalid(why)),
            None => Ok(Some(parsed)),
        }
    }

    /// Why the operation can be neither recorded nor applied, for
    /// `asset.distinct` (an id that is not a ULID, fewer than two different
    /// photos or more than [`MAX_DISTINCT`]) and for the people and faces operations, whose arguments are checked when they are read:
    /// an id that is not 1 to 64 of `[A-Za-z0-9_-]`, a name that is blank or
    /// longer than [`MAX_PERSON_NAME`] characters once trimmed, no faces or
    /// more than [`MAX_FACES`], or a face model that is not 1 to
    /// [`MAX_FACE_MODEL`] of `[a-z0-9-]`. (A face's box is checked by its type.) `None`
    /// for the operations of P0 and `share-albums`, which are checked where
    /// they are applied, as they always were.
    pub fn malformed(&self) -> Option<String> {
        let id = |id: &str| (!valid_id(id)).then(|| format!("{id:?} is not 1 to 64 characters of [A-Za-z0-9_-]"));
        let name = |name: &str| {
            let n = name.trim().chars().count();
            (n == 0 || n > MAX_PERSON_NAME).then(|| format!("a person's name must be 1 to {MAX_PERSON_NAME} characters"))
        };
        let link = |link_id: &str| (!crate::ids::is_ulid(link_id)).then(|| format!("{link_id:?} is not a link id"));
        let distinct = |id: &str| (!crate::ids::is_ulid(id)).then(|| format!("{id:?} is not a distinct id"));
        let faces = |faces: &[FaceRef]| {
            (faces.is_empty() || faces.len() > MAX_FACES)
                .then(|| format!("{} faces; an operation names 1 to {MAX_FACES}", faces.len()))
        };
        match self {
            Op::PersonCreate { person_id, name: n } | Op::PersonRename { person_id, name: n } => {
                id(person_id).or_else(|| name(n))
            }
            Op::PersonMerge { person_id, into } => id(person_id).or_else(|| id(into)),
            Op::PersonDelete { person_id } | Op::PersonUnlink { person_id } => id(person_id),
            Op::AlbumCollect { album_id, link_id, .. } | Op::AlbumCollectRemove { album_id, link_id } => {
                id(album_id).or_else(|| link(link_id))
            }
            Op::AssetGuest {
                album_id,
                link_id,
                guest_id,
                name,
                ..
            } => id(album_id)
                .or_else(|| link(link_id))
                .or_else(|| (!valid_guest_id(guest_id)).then(|| format!("{guest_id:?} is not a guest id")))
                .or_else(|| {
                    (!valid_guest_name(name)).then(|| {
                        format!("a guest's name must be 1 to {MAX_GUEST_NAME} characters, none of them a control character")
                    })
                }),
            Op::AssetRelease { .. } => None,
            Op::PersonLink { person_id, member_id } => {
                id(person_id).or_else(|| (!crate::ids::is_ulid(member_id)).then(|| format!("{member_id:?} is not a member id")))
            }
            Op::FaceAssign { person_id, faces: f }
            | Op::FaceReject { person_id, faces: f }
            | Op::FaceClear { person_id, faces: f } => id(person_id).or_else(|| faces(f)),
            Op::FaceIgnore { faces: f, .. } | Op::FaceSkip { faces: f, .. } => faces(f),
            Op::FacesModel { model } => {
                (!valid_face_model(model)).then(|| format!("{model:?} is not 1 to {MAX_FACE_MODEL} characters of [a-z0-9-]"))
            }
            Op::AssetDistinct { distinct_id, assets } => distinct(distinct_id).or_else(|| {
                let different = assets.iter().collect::<std::collections::HashSet<_>>().len();
                (different < 2 || assets.len() > MAX_DISTINCT)
                    .then(|| format!("asset.distinct names 2 to {MAX_DISTINCT} different photos"))
            }),
            Op::AssetDistinctClear { distinct_id } => distinct(distinct_id),
            Op::FacesEnable { .. }
            | Op::TagAdd { .. }
            | Op::TagRemove { .. }
            | Op::FavoriteSet { .. }
            | Op::AlbumCreate { .. }
            | Op::AlbumRename { .. }
            | Op::AlbumDelete { .. }
            | Op::AlbumAdd { .. }
            | Op::AlbumRemove { .. }
            | Op::AlbumShare { .. }
            | Op::AlbumGrant { .. }
            | Op::AlbumRevoke { .. }
            | Op::AlbumGrantGroup { .. }
            | Op::AlbumRevokeGroup { .. }
            | Op::AlbumLeave { .. }
            | Op::FieldSet { .. }
            | Op::FieldClear { .. }
            | Op::AssetTrash { .. }
            | Op::AssetRestore { .. }
            | Op::AssetPurge { .. } => None,
        }
    }

    pub fn name(&self) -> &'static str {
        match self {
            Op::TagAdd { .. } => "tag.add",
            Op::TagRemove { .. } => "tag.remove",
            Op::FavoriteSet { .. } => "favorite.set",
            Op::AlbumCreate { .. } => "album.create",
            Op::AlbumRename { .. } => "album.rename",
            Op::AlbumDelete { .. } => "album.delete",
            Op::AlbumAdd { .. } => "album.add",
            Op::AlbumRemove { .. } => "album.remove",
            Op::AlbumShare { .. } => "album.share",
            Op::AlbumGrant { .. } => "album.grant",
            Op::AlbumRevoke { .. } => "album.revoke",
            Op::AlbumGrantGroup { .. } => "album.grant_group",
            Op::AlbumRevokeGroup { .. } => "album.revoke_group",
            Op::AlbumLeave { .. } => "album.leave",
            Op::AlbumCollect { .. } => "album.collect",
            Op::AlbumCollectRemove { .. } => "album.collect_remove",
            Op::AssetGuest { .. } => "asset.guest",
            Op::AssetRelease { .. } => "asset.release",
            Op::FieldSet { .. } => "field.set",
            Op::FieldClear { .. } => "field.clear",
            Op::AssetTrash { .. } => "asset.trash",
            Op::AssetRestore { .. } => "asset.restore",
            Op::AssetPurge { .. } => "asset.purge",
            Op::PersonCreate { .. } => "person.create",
            Op::PersonRename { .. } => "person.rename",
            Op::PersonMerge { .. } => "person.merge",
            Op::PersonDelete { .. } => "person.delete",
            Op::PersonLink { .. } => "person.link",
            Op::PersonUnlink { .. } => "person.unlink",
            Op::FaceAssign { .. } => "face.assign",
            Op::FaceReject { .. } => "face.reject",
            Op::FaceClear { .. } => "face.clear",
            Op::FaceIgnore { .. } => "face.ignore",
            Op::FaceSkip { .. } => "face.skip",
            Op::FacesEnable { .. } => "faces.enable",
            Op::FacesModel { .. } => "faces.model",
            Op::AssetDistinct { .. } | Op::AssetDistinctClear { .. } => "asset.distinct",
        }
    }

    pub fn args(&self) -> Value {
        match self {
            Op::TagAdd { assets, tag } | Op::TagRemove { assets, tag } => json!({"assets": assets, "tag": tag}),
            Op::FavoriteSet { assets, value } => json!({"assets": assets, "value": value}),
            Op::AlbumCreate { album_id, title } | Op::AlbumRename { album_id, title } => {
                json!({"album_id": album_id, "title": title})
            }
            Op::AlbumDelete { album_id } => json!({"album_id": album_id}),
            Op::AlbumAdd { album_id, assets } | Op::AlbumRemove { album_id, assets } => {
                json!({"album_id": album_id, "assets": assets})
            }
            Op::AlbumShare { album_id, shared } => json!({"album_id": album_id, "shared": shared}),
            Op::AlbumGrant {
                album_id,
                account_id,
                level,
            } => json!({"album_id": album_id, "account_id": account_id, "level": level}),
            Op::AlbumRevoke { album_id, account_id } | Op::AlbumLeave { album_id, account_id } => {
                json!({"album_id": album_id, "account_id": account_id})
            }
            Op::AlbumGrantGroup {
                album_id,
                group_id,
                level,
            } => json!({"album_id": album_id, "group_id": group_id, "level": level}),
            Op::AlbumRevokeGroup { album_id, group_id } => json!({"album_id": album_id, "group_id": group_id}),
            Op::AlbumCollect {
                album_id,
                link_id,
                ends,
                on,
                review,
                guests_see,
            } => {
                json!({"album_id": album_id, "link_id": link_id, "ends": ends, "on": on, "review": review, "guests_see": guests_see})
            }
            Op::AlbumCollectRemove { album_id, link_id } => json!({"album_id": album_id, "link_id": link_id}),
            Op::AssetGuest {
                asset_id,
                album_id,
                link_id,
                guest_id,
                name,
                waiting,
            } => {
                json!({"asset_id": asset_id, "album_id": album_id, "link_id": link_id, "guest_id": guest_id, "name": name, "waiting": waiting})
            }
            Op::AssetRelease { asset_id } => json!({"asset_id": asset_id}),
            Op::FieldSet { asset, name, value } => json!({"asset": asset, "name": name, "value": value}),
            Op::FieldClear { asset, name } => json!({"asset": asset, "name": name}),
            Op::AssetTrash { assets } | Op::AssetRestore { assets } => json!({"assets": assets}),
            Op::AssetPurge { asset, content_hashes } => json!({"asset": asset, "content_hashes": content_hashes}),
            Op::PersonCreate { person_id, name } | Op::PersonRename { person_id, name } => {
                json!({"person_id": person_id, "name": name})
            }
            Op::PersonMerge { person_id, into } => json!({"person_id": person_id, "into": into}),
            Op::PersonDelete { person_id } | Op::PersonUnlink { person_id } => json!({"person_id": person_id}),
            Op::PersonLink { person_id, member_id } => json!({"person_id": person_id, "member_id": member_id}),
            Op::FaceAssign { person_id, faces } | Op::FaceReject { person_id, faces } | Op::FaceClear { person_id, faces } => {
                json!({"person_id": person_id, "faces": faces})
            }
            Op::FaceIgnore { faces, value } | Op::FaceSkip { faces, value } => json!({"faces": faces, "value": value}),
            Op::FacesEnable { value } => json!({"value": value}),
            Op::FacesModel { model } => json!({"model": model}),
            Op::AssetDistinct { distinct_id, assets } => {
                json!({"distinct_id": distinct_id, "assets": assets, "value": true})
            }
            Op::AssetDistinctClear { distinct_id } => json!({"distinct_id": distinct_id, "value": false}),
        }
    }

    /// Every asset id this operation refers to.
    pub fn assets(&self) -> Vec<&str> {
        match self {
            Op::TagAdd { assets, .. }
            | Op::TagRemove { assets, .. }
            | Op::FavoriteSet { assets, .. }
            | Op::AlbumAdd { assets, .. }
            | Op::AlbumRemove { assets, .. }
            | Op::AssetTrash { assets }
            | Op::AssetRestore { assets }
            | Op::AssetDistinct { assets, .. } => assets.iter().map(String::as_str).collect(),
            Op::FieldSet { asset, .. } | Op::FieldClear { asset, .. } | Op::AssetPurge { asset, .. } => {
                vec![asset.as_str()]
            }
            Op::AssetGuest { asset_id, .. } | Op::AssetRelease { asset_id } => vec![asset_id.as_str()],
            Op::FaceAssign { faces, .. }
            | Op::FaceReject { faces, .. }
            | Op::FaceClear { faces, .. }
            | Op::FaceIgnore { faces, .. }
            | Op::FaceSkip { faces, .. } => faces.iter().map(|f| f.asset.as_str()).collect(),
            Op::AlbumCollect { .. }
            | Op::AlbumCollectRemove { .. }
            | Op::AlbumCreate { .. }
            | Op::AlbumRename { .. }
            | Op::AlbumDelete { .. }
            | Op::AlbumShare { .. }
            | Op::AlbumGrant { .. }
            | Op::AlbumRevoke { .. }
            | Op::AlbumGrantGroup { .. }
            | Op::AlbumRevokeGroup { .. }
            | Op::AlbumLeave { .. }
            | Op::PersonCreate { .. }
            | Op::PersonRename { .. }
            | Op::PersonMerge { .. }
            | Op::PersonDelete { .. }
            | Op::PersonLink { .. }
            | Op::PersonUnlink { .. }
            | Op::FacesEnable { .. }
            | Op::FacesModel { .. }
            | Op::AssetDistinctClear { .. } => Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn segment_names() {
        assert_eq!(segment_file_name(4097), "seg-000000004097.jsonl");
        assert_eq!(parse_segment_file_name("seg-000000004097.jsonl"), Some(4097));
        assert_eq!(parse_segment_file_name("seg-4097.jsonl"), None);
        assert_eq!(parse_segment_file_name("checkpoint-000000004096.json"), None);
    }

    #[test]
    fn golden_lines() {
        // Frozen with journal v1.
        let h = SegmentHeader::new(1, None);
        assert_eq!(h.to_line(), b"{\"type\":\"segment\",\"v\":1,\"first_seq\":1}\n");
        let h2 = SegmentHeader::new(
            4097,
            Some(PrevSegment {
                name: segment_file_name(1),
                records: 4096,
                last_seq: 4096,
                blake3: "00".into(),
            }),
        );
        assert_eq!(
            String::from_utf8(h2.to_line()).unwrap(),
            "{\"type\":\"segment\",\"v\":1,\"first_seq\":4097,\"prev\":{\"name\":\"seg-000000000001.jsonl\",\"records\":4096,\"last_seq\":4096,\"blake3\":\"00\"}}\n"
        );
        assert_eq!(SegmentHeader::parse(&h2.to_line()).unwrap(), h2);

        let op = Op::TagAdd {
            assets: vec!["01JDXK3M8Q4T7W2N5R9B6C0FHZ".into()],
            tag: "海边".into(),
        };
        let r = Record {
            v: 1,
            seq: 4098,
            ts: Timestamp::parse("2026-11-25T08:20:01Z").unwrap(),
            actor: "user:local".into(),
            op_id: "01JDXM00000000000000000000".into(),
            op: op.name().into(),
            args: op.args(),
        };
        assert_eq!(
            String::from_utf8(r.to_line()).unwrap(),
            "{\"v\":1,\"seq\":4098,\"ts\":\"2026-11-25T08:20:01Z\",\"actor\":\"user:local\",\"op_id\":\"01JDXM00000000000000000000\",\"op\":\"tag.add\",\"args\":{\"assets\":[\"01JDXK3M8Q4T7W2N5R9B6C0FHZ\"],\"tag\":\"海边\"}}"
        );
        let back = Record::parse(&r.to_line()).unwrap();
        assert_eq!(back.parsed_op().unwrap(), Some(op));
    }

    #[test]
    fn every_op_round_trips() {
        let a = || vec!["01JDXK3M8Q4T7W2N5R9B6C0FHZ".to_string()];
        let ops = vec![
            Op::TagAdd {
                assets: a(),
                tag: "x".into(),
            },
            Op::TagRemove {
                assets: a(),
                tag: "x".into(),
            },
            Op::FavoriteSet {
                assets: a(),
                value: true,
            },
            Op::AlbumCreate {
                album_id: "A".into(),
                title: "t".into(),
            },
            Op::AlbumRename {
                album_id: "A".into(),
                title: "u".into(),
            },
            Op::AlbumDelete { album_id: "A".into() },
            Op::AlbumAdd {
                album_id: "A".into(),
                assets: a(),
            },
            Op::AlbumRemove {
                album_id: "A".into(),
                assets: a(),
            },
            Op::AlbumShare {
                album_id: "A".into(),
                shared: true,
            },
            Op::AlbumGrant {
                album_id: "A".into(),
                account_id: "01JDXK3M8Q4T7W2N5R9B6C0FHZ".into(),
                level: "reader".into(),
            },
            Op::AlbumRevoke {
                album_id: "A".into(),
                account_id: "01JDXK3M8Q4T7W2N5R9B6C0FHZ".into(),
            },
            Op::AlbumGrantGroup {
                album_id: "A".into(),
                group_id: "01JDXK3M8Q4T7W2N5R9B6C0FHZ".into(),
                level: "reader".into(),
            },
            Op::AlbumRevokeGroup {
                album_id: "A".into(),
                group_id: "01JDXK3M8Q4T7W2N5R9B6C0FHZ".into(),
            },
            Op::AlbumLeave {
                album_id: "A".into(),
                account_id: "01JDXK3M8Q4T7W2N5R9B6C0FHZ".into(),
            },
            Op::FieldSet {
                asset: a().remove(0),
                name: "title".into(),
                value: json!("hi"),
            },
            Op::FieldClear {
                asset: a().remove(0),
                name: "title".into(),
            },
            Op::AssetTrash { assets: a() },
            Op::AssetRestore { assets: a() },
            Op::AssetPurge {
                asset: a().remove(0),
                content_hashes: vec![ContentHash::from_bytes(&[1; 32])],
            },
            Op::PersonCreate {
                person_id: "P".into(),
                name: "Anna".into(),
            },
            Op::PersonRename {
                person_id: "P".into(),
                name: "Anna B".into(),
            },
            Op::PersonMerge {
                person_id: "P".into(),
                into: "Q".into(),
            },
            Op::PersonDelete { person_id: "P".into() },
            Op::PersonLink {
                person_id: "P".into(),
                member_id: "01JDXS00000000000000000001".into(),
            },
            Op::PersonUnlink { person_id: "P".into() },
            Op::AlbumCollect {
                album_id: "A".into(),
                link_id: "01JDXT00000000000000000001".into(),
                ends: None,
                on: true,
                review: true,
                guests_see: false,
            },
            Op::AlbumCollectRemove {
                album_id: "A".into(),
                link_id: "01JDXT00000000000000000001".into(),
            },
            Op::AssetGuest {
                asset_id: a().remove(0),
                album_id: "A".into(),
                link_id: "01JDXT00000000000000000001".into(),
                guest_id: "0123456789abcdef0123456789abcdef".into(),
                name: "Rose".into(),
                waiting: true,
            },
            Op::AssetRelease { asset_id: a().remove(0) },
            Op::FaceAssign {
                person_id: "P".into(),
                faces: face(),
            },
            Op::FaceReject {
                person_id: "P".into(),
                faces: face(),
            },
            Op::FaceClear {
                person_id: "P".into(),
                faces: face(),
            },
            Op::FaceIgnore {
                faces: face(),
                value: true,
            },
            Op::FaceSkip {
                faces: face(),
                value: false,
            },
            Op::FacesEnable { value: true },
            Op::FacesModel {
                model: "edgeface".into(),
            },
        ];
        for op in ops {
            assert_eq!(Op::parse(op.name(), &op.args()).unwrap(), Some(op));
        }
    }

    fn face() -> Vec<FaceRef> {
        vec![FaceRef {
            asset: "01JDXK3M8Q4T7W2N5R9B6C0FHZ".into(),
            face_box: FaceBox::new(1200, 800, 950, 1300).unwrap(),
        }]
    }

    /// The ten operations as they are on disk. Changing a byte of these means
    /// journals written since face-clustering no longer read back the same.
    #[test]
    fn the_people_and_faces_operations_are_written_byte_for_byte_as_pinned() {
        let record = |seq: u64, op: &Op| Record {
            v: 1,
            seq,
            ts: Timestamp::parse("2026-12-04T10:00:00Z").unwrap(),
            actor: "user:01JDXK3M8Q4T7W2N5R9B6C0FHZ".into(),
            op_id: "01JDXM00000000000000000000".into(),
            op: op.name().into(),
            args: op.args(),
        };
        let anna = || "01JDXR00000000000000000001".to_string();
        let pinned = [
            (
                Op::PersonCreate {
                    person_id: anna(),
                    name: "Anna".into(),
                },
                r#"{"v":1,"seq":1,"ts":"2026-12-04T10:00:00Z","actor":"user:01JDXK3M8Q4T7W2N5R9B6C0FHZ","op_id":"01JDXM00000000000000000000","op":"person.create","args":{"name":"Anna","person_id":"01JDXR00000000000000000001"}}"#,
            ),
            (
                Op::PersonRename {
                    person_id: anna(),
                    name: "Zoë".into(),
                },
                r#"{"v":1,"seq":2,"ts":"2026-12-04T10:00:00Z","actor":"user:01JDXK3M8Q4T7W2N5R9B6C0FHZ","op_id":"01JDXM00000000000000000000","op":"person.rename","args":{"name":"Zoë","person_id":"01JDXR00000000000000000001"}}"#,
            ),
            (
                Op::PersonMerge {
                    person_id: "01JDXR00000000000000000002".into(),
                    into: anna(),
                },
                r#"{"v":1,"seq":3,"ts":"2026-12-04T10:00:00Z","actor":"user:01JDXK3M8Q4T7W2N5R9B6C0FHZ","op_id":"01JDXM00000000000000000000","op":"person.merge","args":{"into":"01JDXR00000000000000000001","person_id":"01JDXR00000000000000000002"}}"#,
            ),
            (
                Op::PersonDelete { person_id: anna() },
                r#"{"v":1,"seq":4,"ts":"2026-12-04T10:00:00Z","actor":"user:01JDXK3M8Q4T7W2N5R9B6C0FHZ","op_id":"01JDXM00000000000000000000","op":"person.delete","args":{"person_id":"01JDXR00000000000000000001"}}"#,
            ),
            (
                Op::FaceAssign {
                    person_id: anna(),
                    faces: face(),
                },
                r#"{"v":1,"seq":5,"ts":"2026-12-04T10:00:00Z","actor":"user:01JDXK3M8Q4T7W2N5R9B6C0FHZ","op_id":"01JDXM00000000000000000000","op":"face.assign","args":{"faces":[{"asset":"01JDXK3M8Q4T7W2N5R9B6C0FHZ","box":[1200,800,950,1300]}],"person_id":"01JDXR00000000000000000001"}}"#,
            ),
            (
                Op::FaceReject {
                    person_id: anna(),
                    faces: face(),
                },
                r#"{"v":1,"seq":6,"ts":"2026-12-04T10:00:00Z","actor":"user:01JDXK3M8Q4T7W2N5R9B6C0FHZ","op_id":"01JDXM00000000000000000000","op":"face.reject","args":{"faces":[{"asset":"01JDXK3M8Q4T7W2N5R9B6C0FHZ","box":[1200,800,950,1300]}],"person_id":"01JDXR00000000000000000001"}}"#,
            ),
            (
                Op::FaceClear {
                    person_id: anna(),
                    faces: face(),
                },
                r#"{"v":1,"seq":7,"ts":"2026-12-04T10:00:00Z","actor":"user:01JDXK3M8Q4T7W2N5R9B6C0FHZ","op_id":"01JDXM00000000000000000000","op":"face.clear","args":{"faces":[{"asset":"01JDXK3M8Q4T7W2N5R9B6C0FHZ","box":[1200,800,950,1300]}],"person_id":"01JDXR00000000000000000001"}}"#,
            ),
            (
                Op::FaceIgnore {
                    faces: face(),
                    value: true,
                },
                r#"{"v":1,"seq":8,"ts":"2026-12-04T10:00:00Z","actor":"user:01JDXK3M8Q4T7W2N5R9B6C0FHZ","op_id":"01JDXM00000000000000000000","op":"face.ignore","args":{"faces":[{"asset":"01JDXK3M8Q4T7W2N5R9B6C0FHZ","box":[1200,800,950,1300]}],"value":true}}"#,
            ),
            (
                Op::FacesEnable { value: true },
                r#"{"v":1,"seq":9,"ts":"2026-12-04T10:00:00Z","actor":"user:01JDXK3M8Q4T7W2N5R9B6C0FHZ","op_id":"01JDXM00000000000000000000","op":"faces.enable","args":{"value":true}}"#,
            ),
            (
                Op::FacesModel { model: "sface".into() },
                r#"{"v":1,"seq":10,"ts":"2026-12-04T10:00:00Z","actor":"user:01JDXK3M8Q4T7W2N5R9B6C0FHZ","op_id":"01JDXM00000000000000000000","op":"faces.model","args":{"model":"sface"}}"#,
            ),
        ];
        for (n, (op, line)) in pinned.into_iter().enumerate() {
            let r = record(n as u64 + 1, &op);
            assert_eq!(String::from_utf8(r.to_line()).unwrap(), line);
            assert_eq!(Record::parse(line.as_bytes()).unwrap().parsed_op().unwrap(), Some(op));
        }
    }

    /// `face.skip` as it is on disk, added after the ten: changing a byte of
    /// these means journals written since no longer read back the same.
    #[test]
    fn the_skip_operation_is_written_byte_for_byte_as_pinned() {
        let record = |seq: u64, op: &Op| Record {
            v: 1,
            seq,
            ts: Timestamp::parse("2026-12-07T10:00:00Z").unwrap(),
            actor: "user:01JDXK3M8Q4T7W2N5R9B6C0FHZ".into(),
            op_id: "01JDXM00000000000000000000".into(),
            op: op.name().into(),
            args: op.args(),
        };
        let pinned = [
            (
                Op::FaceSkip {
                    faces: face(),
                    value: true,
                },
                r#"{"v":1,"seq":11,"ts":"2026-12-07T10:00:00Z","actor":"user:01JDXK3M8Q4T7W2N5R9B6C0FHZ","op_id":"01JDXM00000000000000000000","op":"face.skip","args":{"faces":[{"asset":"01JDXK3M8Q4T7W2N5R9B6C0FHZ","box":[1200,800,950,1300]}],"value":true}}"#,
            ),
            (
                Op::FaceSkip {
                    faces: face(),
                    value: false,
                },
                r#"{"v":1,"seq":12,"ts":"2026-12-07T10:00:00Z","actor":"user:01JDXK3M8Q4T7W2N5R9B6C0FHZ","op_id":"01JDXM00000000000000000000","op":"face.skip","args":{"faces":[{"asset":"01JDXK3M8Q4T7W2N5R9B6C0FHZ","box":[1200,800,950,1300]}],"value":false}}"#,
            ),
        ];
        for (n, (op, line)) in pinned.into_iter().enumerate() {
            let r = record(n as u64 + 11, &op);
            assert_eq!(String::from_utf8(r.to_line()).unwrap(), line);
            assert_eq!(Record::parse(line.as_bytes()).unwrap().parsed_op().unwrap(), Some(op));
        }
        // Like every faces operation, it names 1 to 1000 faces.
        let none = json!({"faces": [], "value": true});
        assert!(matches!(Op::parse("face.skip", &none), Err(FormatError::Invalid(_))));
    }

    #[test]
    fn a_face_box_without_size_or_reaching_outside_the_picture_cannot_be_made() {
        assert!(FaceBox::new(0, 0, 10_000, 10_000).is_some());
        assert!(FaceBox::new(9_999, 9_999, 1, 1).is_some());
        assert!(FaceBox::new(0, 0, 0, 10).is_none(), "no width");
        assert!(FaceBox::new(0, 0, 10, 0).is_none(), "no height");
        assert!(FaceBox::new(9_000, 0, 1_001, 10).is_none(), "past the right edge");
        assert!(FaceBox::new(0, 9_999, 10, 2).is_none(), "past the bottom edge");
        // 60000 + 15536 is 10000 in 16 bits.
        assert!(FaceBox::new(60_000, 0, 15_536, 10).is_none());
        assert!(FaceBox::new(0, 60_000, 10, 15_536).is_none());
    }

    #[test]
    fn a_face_whose_box_is_not_four_whole_numbers_inside_the_picture_is_an_error() {
        let assign = |face: Value| Op::parse("face.assign", &json!({"person_id": "P", "faces": [face]}));
        let asset = "01JDXK3M8Q4T7W2N5R9B6C0FHZ";
        assert!(assign(json!({"asset": asset, "box": [0, 0, 10, 10]})).unwrap().is_some());
        for bad in [
            json!([0, 0, 10]),
            json!([0, 0, 10, 10, 10]),
            json!([-1, 0, 10, 10]),
            json!([0.5, 0, 10, 10]),
            json!([0, 0, 0, 10]),
            json!([9_000, 0, 2_000, 10]),
            json!([60_000, 0, 15_536, 10]),
            json!([0, 0, 70_000, 10]),
            json!({"x": 0, "y": 0, "w": 10, "h": 10}),
            json!(null),
        ] {
            assert!(assign(json!({"asset": asset, "box": bad})).is_err(), "{bad}");
        }
        assert!(assign(json!({"asset": asset})).is_err(), "no box");
        assert!(assign(json!({"box": [0, 0, 10, 10]})).is_err(), "no asset");
    }

    #[test]
    fn an_operation_naming_no_faces_or_more_than_a_thousand_is_an_error() {
        let faces = |n: usize| {
            json!(
                (0..n)
                    .map(|i| json!({"asset": format!("A{i}"), "box": [0, 0, 10, 10]}))
                    .collect::<Vec<_>>()
            )
        };
        for (name, args) in [
            ("face.assign", json!({"person_id": "P"})),
            ("face.reject", json!({"person_id": "P"})),
            ("face.clear", json!({"person_id": "P"})),
            ("face.ignore", json!({"value": true})),
        ] {
            let with = |n: usize| {
                let mut args = args.clone();
                args["faces"] = faces(n);
                Op::parse(name, &args)
            };
            assert!(with(1).unwrap().is_some(), "{name}");
            assert!(with(MAX_FACES).unwrap().is_some(), "{name}");
            assert!(with(0).is_err(), "{name} with none");
            assert!(with(MAX_FACES + 1).is_err(), "{name} with too many");
        }
    }

    #[test]
    fn a_person_name_that_is_blank_or_longer_than_two_hundred_characters_once_trimmed_is_an_error() {
        for name in ["person.create", "person.rename"] {
            let named = |n: &str| Op::parse(name, &json!({"person_id": "P", "name": n}));
            assert!(named("Anna").unwrap().is_some());
            assert!(named(&format!("  {}  ", "a".repeat(MAX_PERSON_NAME))).unwrap().is_some());
            // Characters, not bytes: each of these is three bytes.
            assert!(named(&"妈".repeat(MAX_PERSON_NAME)).unwrap().is_some());
            assert!(named("").is_err(), "{name}");
            assert!(named(" \t ").is_err(), "{name}");
            assert!(named(&"a".repeat(MAX_PERSON_NAME + 1)).is_err(), "{name}");
        }
    }

    #[test]
    fn a_person_id_that_an_album_could_not_have_is_an_error() {
        let face = json!([{"asset": "A", "box": [0, 0, 10, 10]}]);
        let long = "a".repeat(65);
        for bad in ["", "has space", "ä", long.as_str()] {
            assert!(Op::parse("person.create", &json!({"person_id": bad, "name": "Anna"})).is_err());
            assert!(Op::parse("person.rename", &json!({"person_id": bad, "name": "Anna"})).is_err());
            assert!(Op::parse("person.delete", &json!({"person_id": bad})).is_err());
            assert!(Op::parse("person.merge", &json!({"person_id": bad, "into": "Q"})).is_err());
            assert!(Op::parse("person.merge", &json!({"person_id": "P", "into": bad})).is_err());
            for name in ["face.assign", "face.reject", "face.clear"] {
                assert!(Op::parse(name, &json!({"person_id": bad, "faces": face})).is_err());
            }
        }
        assert!(
            Op::parse("person.create", &json!({"person_id": "a".repeat(64), "name": "Anna"}))
                .unwrap()
                .is_some()
        );
    }

    #[test]
    fn a_people_or_faces_operation_without_one_of_its_arguments_is_an_error() {
        let faces = json!([{"asset": "A", "box": [0, 0, 10, 10]}]);
        assert!(Op::parse("person.create", &json!({"person_id": "P"})).is_err());
        assert!(Op::parse("person.create", &json!({"name": "Anna"})).is_err());
        assert!(Op::parse("person.rename", &json!({"person_id": "P"})).is_err());
        assert!(Op::parse("person.merge", &json!({"person_id": "P"})).is_err());
        assert!(Op::parse("person.delete", &json!({})).is_err());
        assert!(Op::parse("face.assign", &json!({"faces": faces})).is_err());
        assert!(Op::parse("face.reject", &json!({"person_id": "P"})).is_err());
        assert!(Op::parse("face.clear", &json!({"faces": faces})).is_err());
        assert!(Op::parse("face.ignore", &json!({"faces": faces})).is_err());
        assert!(Op::parse("faces.enable", &json!({})).is_err());
        assert!(Op::parse("faces.enable", &json!({"value": "yes"})).is_err());
        assert!(Op::parse("faces.model", &json!({})).is_err());
        assert!(Op::parse("faces.model", &json!({"model": 3})).is_err());
        assert!(Op::parse("faces.model", &json!({"model": null})).is_err());
    }

    #[test]
    fn a_face_model_is_kept_as_written_when_it_is_one_to_thirty_two_of_lowercase_letters_digits_and_hyphens() {
        let model = |m: &str| Op::parse("faces.model", &json!({"model": m}));
        let longest = "a".repeat(MAX_FACE_MODEL);
        for good in ["sface", "edgeface", "arcface-r100", "9", "-", longest.as_str()] {
            assert_eq!(model(good).unwrap(), Some(Op::FacesModel { model: good.into() }), "{good}");
        }
        let too_long = "a".repeat(MAX_FACE_MODEL + 1);
        for bad in [
            "",
            "SFace",
            "edge_face",
            "edge face",
            " sface",
            "sface\n",
            "édgeface",
            "ｓface",
            too_long.as_str(),
        ] {
            assert!(model(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn the_operations_of_p0_and_share_albums_are_never_malformed_whatever_their_arguments() {
        // They are checked where they are applied, as before face-clustering.
        let odd = [
            Op::AlbumCreate {
                album_id: "has space".into(),
                title: String::new(),
            },
            Op::TagAdd {
                assets: Vec::new(),
                tag: String::new(),
            },
        ];
        for op in odd {
            assert_eq!(op.malformed(), None);
            assert_eq!(Op::parse(op.name(), &op.args()).unwrap(), Some(op));
        }
    }

    /// The three operations as they are on disk. Changing a byte of these means
    /// journals written since share-albums no longer read back the same.
    #[test]
    fn the_album_sharing_operations_are_written_byte_for_byte_as_pinned() {
        let record = |seq: u64, op: &Op| Record {
            v: 1,
            seq,
            ts: Timestamp::parse("2026-12-02T10:00:00Z").unwrap(),
            actor: "user:01JDXK3M8Q4T7W2N5R9B6C0FHZ".into(),
            op_id: "01JDXM00000000000000000000".into(),
            op: op.name().into(),
            args: op.args(),
        };
        let pinned = [
            (
                Op::AlbumShare {
                    album_id: "trip-2026".into(),
                    shared: true,
                },
                r#"{"v":1,"seq":1,"ts":"2026-12-02T10:00:00Z","actor":"user:01JDXK3M8Q4T7W2N5R9B6C0FHZ","op_id":"01JDXM00000000000000000000","op":"album.share","args":{"album_id":"trip-2026","shared":true}}"#,
            ),
            (
                Op::AlbumGrant {
                    album_id: "trip-2026".into(),
                    account_id: "01JDXP00000000000000000002".into(),
                    level: "reader".into(),
                },
                r#"{"v":1,"seq":2,"ts":"2026-12-02T10:00:00Z","actor":"user:01JDXK3M8Q4T7W2N5R9B6C0FHZ","op_id":"01JDXM00000000000000000000","op":"album.grant","args":{"account_id":"01JDXP00000000000000000002","album_id":"trip-2026","level":"reader"}}"#,
            ),
            (
                Op::AlbumRevoke {
                    album_id: "trip-2026".into(),
                    account_id: "01JDXP00000000000000000002".into(),
                },
                r#"{"v":1,"seq":3,"ts":"2026-12-02T10:00:00Z","actor":"user:01JDXK3M8Q4T7W2N5R9B6C0FHZ","op_id":"01JDXM00000000000000000000","op":"album.revoke","args":{"account_id":"01JDXP00000000000000000002","album_id":"trip-2026"}}"#,
            ),
        ];
        for (n, (op, line)) in pinned.into_iter().enumerate() {
            let r = record(n as u64 + 1, &op);
            assert_eq!(String::from_utf8(r.to_line()).unwrap(), line);
            assert_eq!(Record::parse(line.as_bytes()).unwrap().parsed_op().unwrap(), Some(op));
        }
    }

    /// A rating as it is on disk: `field.set` and `field.clear` with the field `rating`, the value a
    /// bare integer. Changing a byte of these means journals written since web-icloud-look no
    /// longer read back the same.
    #[test]
    fn a_rating_is_written_byte_for_byte_as_pinned() {
        let record = |seq: u64, op: &Op| Record {
            v: 1,
            seq,
            ts: Timestamp::parse("2026-12-10T10:00:00Z").unwrap(),
            actor: "user:01JDXK3M8Q4T7W2N5R9B6C0FHZ".into(),
            op_id: "01JDXM00000000000000000000".into(),
            op: op.name().into(),
            args: op.args(),
        };
        let pinned = [
            (
                Op::FieldSet {
                    asset: "01JDXK3M8Q4T7W2N5R9B6C0FHA".into(),
                    name: field::RATING.into(),
                    value: json!(4),
                },
                r#"{"v":1,"seq":1,"ts":"2026-12-10T10:00:00Z","actor":"user:01JDXK3M8Q4T7W2N5R9B6C0FHZ","op_id":"01JDXM00000000000000000000","op":"field.set","args":{"asset":"01JDXK3M8Q4T7W2N5R9B6C0FHA","name":"rating","value":4}}"#,
            ),
            (
                Op::FieldClear {
                    asset: "01JDXK3M8Q4T7W2N5R9B6C0FHA".into(),
                    name: field::RATING.into(),
                },
                r#"{"v":1,"seq":2,"ts":"2026-12-10T10:00:00Z","actor":"user:01JDXK3M8Q4T7W2N5R9B6C0FHZ","op_id":"01JDXM00000000000000000000","op":"field.clear","args":{"asset":"01JDXK3M8Q4T7W2N5R9B6C0FHA","name":"rating"}}"#,
            ),
        ];
        for (n, (op, line)) in pinned.into_iter().enumerate() {
            let r = record(n as u64 + 1, &op);
            assert_eq!(String::from_utf8(r.to_line()).unwrap(), line);
            assert_eq!(Record::parse(line.as_bytes()).unwrap().parsed_op().unwrap(), Some(op));
        }
        assert!(field::ALL.contains(&field::RATING));
    }

    #[test]
    fn an_album_sharing_operation_without_one_of_its_arguments_is_an_error() {
        assert!(Op::parse("album.share", &json!({"album_id": "A"})).is_err());
        assert!(Op::parse("album.grant", &json!({"album_id": "A", "account_id": "B"})).is_err());
        assert!(Op::parse("album.revoke", &json!({"album_id": "A"})).is_err());
    }

    /// The operations of groups and leaving as they are on disk (family-and-friends).
    #[test]
    fn the_group_and_leave_operations_are_written_byte_for_byte_as_pinned() {
        let record = |seq: u64, op: &Op| Record {
            v: 1,
            seq,
            ts: Timestamp::parse("2026-12-14T10:00:00Z").unwrap(),
            actor: "user:01JDXK3M8Q4T7W2N5R9B6C0FHZ".into(),
            op_id: "01JDXM00000000000000000000".into(),
            op: op.name().into(),
            args: op.args(),
        };
        let pinned = [
            (
                Op::AlbumGrantGroup {
                    album_id: "trip-2026".into(),
                    group_id: "01JDXQ00000000000000000003".into(),
                    level: "reader".into(),
                },
                r#"{"v":1,"seq":1,"ts":"2026-12-14T10:00:00Z","actor":"user:01JDXK3M8Q4T7W2N5R9B6C0FHZ","op_id":"01JDXM00000000000000000000","op":"album.grant_group","args":{"album_id":"trip-2026","group_id":"01JDXQ00000000000000000003","level":"reader"}}"#,
            ),
            (
                Op::AlbumRevokeGroup {
                    album_id: "trip-2026".into(),
                    group_id: "01JDXQ00000000000000000003".into(),
                },
                r#"{"v":1,"seq":2,"ts":"2026-12-14T10:00:00Z","actor":"user:01JDXK3M8Q4T7W2N5R9B6C0FHZ","op_id":"01JDXM00000000000000000000","op":"album.revoke_group","args":{"album_id":"trip-2026","group_id":"01JDXQ00000000000000000003"}}"#,
            ),
            (
                Op::AlbumLeave {
                    album_id: "trip-2026".into(),
                    account_id: "01JDXP00000000000000000002".into(),
                },
                r#"{"v":1,"seq":3,"ts":"2026-12-14T10:00:00Z","actor":"user:01JDXP00000000000000000002","op_id":"01JDXM00000000000000000000","op":"album.leave","args":{"account_id":"01JDXP00000000000000000002","album_id":"trip-2026"}}"#,
            ),
        ];
        for (n, (op, line)) in pinned.into_iter().enumerate() {
            let mut r = record(n as u64 + 1, &op);
            if let Op::AlbumLeave { account_id, .. } = &op {
                r.actor = format!("user:{account_id}");
            }
            assert_eq!(String::from_utf8(r.to_line()).unwrap(), line);
            assert_eq!(Record::parse(line.as_bytes()).unwrap().parsed_op().unwrap(), Some(op));
        }
    }

    #[test]
    fn a_group_or_leave_operation_without_one_of_its_arguments_is_an_error() {
        assert!(Op::parse("album.grant_group", &json!({"album_id": "A", "group_id": "B"})).is_err());
        assert!(Op::parse("album.revoke_group", &json!({"album_id": "A"})).is_err());
        assert!(Op::parse("album.leave", &json!({"account_id": "B"})).is_err());
    }

    /// A person linked to a family member, and unlinked, as it is on disk (family-and-friends).
    #[test]
    fn the_person_link_operations_are_written_byte_for_byte_as_pinned() {
        let record = |seq: u64, op: &Op| Record {
            v: 1,
            seq,
            ts: Timestamp::parse("2026-12-14T10:00:00Z").unwrap(),
            actor: "user:01JDXK3M8Q4T7W2N5R9B6C0FHZ".into(),
            op_id: "01JDXM00000000000000000000".into(),
            op: op.name().into(),
            args: op.args(),
        };
        let pinned = [
            (
                Op::PersonLink {
                    person_id: "01JDXR00000000000000000001".into(),
                    member_id: "01JDXS00000000000000000001".into(),
                },
                r#"{"v":1,"seq":1,"ts":"2026-12-14T10:00:00Z","actor":"user:01JDXK3M8Q4T7W2N5R9B6C0FHZ","op_id":"01JDXM00000000000000000000","op":"person.link","args":{"member_id":"01JDXS00000000000000000001","person_id":"01JDXR00000000000000000001"}}"#,
            ),
            (
                Op::PersonUnlink {
                    person_id: "01JDXR00000000000000000001".into(),
                },
                r#"{"v":1,"seq":2,"ts":"2026-12-14T10:00:00Z","actor":"user:01JDXK3M8Q4T7W2N5R9B6C0FHZ","op_id":"01JDXM00000000000000000000","op":"person.unlink","args":{"person_id":"01JDXR00000000000000000001"}}"#,
            ),
        ];
        for (n, (op, line)) in pinned.into_iter().enumerate() {
            let r = record(n as u64 + 1, &op);
            assert_eq!(String::from_utf8(r.to_line()).unwrap(), line);
            assert_eq!(Record::parse(line.as_bytes()).unwrap().parsed_op().unwrap(), Some(op));
        }
    }

    #[test]
    fn a_person_link_without_its_member_or_with_a_member_that_is_no_ulid_is_refused() {
        assert!(Op::parse("person.link", &json!({"person_id": "P"})).is_err());
        assert!(Op::parse("person.unlink", &json!({})).is_err());
        let bad = Op::PersonLink {
            person_id: "P".into(),
            member_id: "not-a-member".into(),
        };
        assert!(bad.malformed().is_some());
    }

    /// A collect link and what a guest adds through it, as they are on disk (family-and-friends).
    #[test]
    fn the_collect_operations_are_written_byte_for_byte_as_pinned() {
        let link = "01JDXT00000000000000000001";
        let record = |seq: u64, op: &Op, actor: &str| Record {
            v: 1,
            seq,
            ts: Timestamp::parse("2026-12-14T10:00:00Z").unwrap(),
            actor: actor.into(),
            op_id: "01JDXM00000000000000000000".into(),
            op: op.name().into(),
            args: op.args(),
        };
        let user = "user:01JDXK3M8Q4T7W2N5R9B6C0FHZ";
        let pinned = [
            (
                Op::AlbumCollect {
                    album_id: "trip-2026".into(),
                    link_id: link.into(),
                    ends: Some(Timestamp::parse("2027-01-13T10:00:00Z").unwrap()),
                    on: true,
                    review: true,
                    guests_see: false,
                },
                user.to_owned(),
                r#"{"v":1,"seq":1,"ts":"2026-12-14T10:00:00Z","actor":"user:01JDXK3M8Q4T7W2N5R9B6C0FHZ","op_id":"01JDXM00000000000000000000","op":"album.collect","args":{"album_id":"trip-2026","ends":"2027-01-13T10:00:00Z","guests_see":false,"link_id":"01JDXT00000000000000000001","on":true,"review":true}}"#,
            ),
            (
                Op::AlbumCollect {
                    album_id: "trip-2026".into(),
                    link_id: link.into(),
                    ends: None,
                    on: false,
                    review: false,
                    guests_see: true,
                },
                user.to_owned(),
                r#"{"v":1,"seq":2,"ts":"2026-12-14T10:00:00Z","actor":"user:01JDXK3M8Q4T7W2N5R9B6C0FHZ","op_id":"01JDXM00000000000000000000","op":"album.collect","args":{"album_id":"trip-2026","ends":null,"guests_see":true,"link_id":"01JDXT00000000000000000001","on":false,"review":false}}"#,
            ),
            (
                Op::AssetGuest {
                    asset_id: "01JDXK3M8Q4T7W2N5R9B6C0FHZ".into(),
                    album_id: "trip-2026".into(),
                    link_id: link.into(),
                    guest_id: "0123456789abcdef0123456789abcdef".into(),
                    name: "Rose 玫瑰".into(),
                    waiting: true,
                },
                link_actor(link),
                r#"{"v":1,"seq":3,"ts":"2026-12-14T10:00:00Z","actor":"link:01JDXT00000000000000000001","op_id":"01JDXM00000000000000000000","op":"asset.guest","args":{"album_id":"trip-2026","asset_id":"01JDXK3M8Q4T7W2N5R9B6C0FHZ","guest_id":"0123456789abcdef0123456789abcdef","link_id":"01JDXT00000000000000000001","name":"Rose 玫瑰","waiting":true}}"#,
            ),
            (
                Op::AssetRelease {
                    asset_id: "01JDXK3M8Q4T7W2N5R9B6C0FHZ".into(),
                },
                user.to_owned(),
                r#"{"v":1,"seq":4,"ts":"2026-12-14T10:00:00Z","actor":"user:01JDXK3M8Q4T7W2N5R9B6C0FHZ","op_id":"01JDXM00000000000000000000","op":"asset.release","args":{"asset_id":"01JDXK3M8Q4T7W2N5R9B6C0FHZ"}}"#,
            ),
            (
                Op::AlbumCollectRemove {
                    album_id: "trip-2026".into(),
                    link_id: link.into(),
                },
                user.to_owned(),
                r#"{"v":1,"seq":5,"ts":"2026-12-14T10:00:00Z","actor":"user:01JDXK3M8Q4T7W2N5R9B6C0FHZ","op_id":"01JDXM00000000000000000000","op":"album.collect_remove","args":{"album_id":"trip-2026","link_id":"01JDXT00000000000000000001"}}"#,
            ),
        ];
        for (n, (op, actor, line)) in pinned.into_iter().enumerate() {
            let r = record(n as u64 + 1, &op, &actor);
            assert_eq!(String::from_utf8(r.to_line()).unwrap(), line);
            assert_eq!(Record::parse(line.as_bytes()).unwrap().parsed_op().unwrap(), Some(op.clone()));
            assert_eq!(op.malformed(), None);
        }
    }

    #[test]
    fn a_guests_name_id_and_link_are_checked_and_the_link_actor_reads_back() {
        let guest = |guest_id: &str, name: &str, link_id: &str| Op::AssetGuest {
            asset_id: "X".into(),
            album_id: "A".into(),
            link_id: link_id.into(),
            guest_id: guest_id.into(),
            name: name.into(),
            waiting: false,
        };
        let id = "0123456789abcdef0123456789abcdef";
        let link = "01JDXT00000000000000000001";
        assert_eq!(guest(id, &"x".repeat(64), link).malformed(), None);
        assert!(guest(id, &"x".repeat(65), link).malformed().is_some());
        assert!(guest(id, "", link).malformed().is_some());
        assert!(guest(id, "   ", link).malformed().is_some());
        assert!(guest(id, "Rose\u{7}", link).malformed().is_some());
        assert!(guest(&id.to_uppercase(), "Rose", link).malformed().is_some());
        assert!(guest(&id[..31], "Rose", link).malformed().is_some());
        assert!(guest(id, "Rose", "not-a-link").malformed().is_some());
        assert!(Op::parse("album.collect", &json!({"album_id": "A", "link_id": link, "on": true})).is_err());
        assert!(Op::parse("asset.release", &json!({"asset": "X"})).is_err());
        assert_eq!(actor_link(&link_actor(link)), Some(link));
        assert_eq!(actor_link("user:01JDXK3M8Q4T7W2N5R9B6C0FHZ"), None);
        assert_eq!(actor_link("link:nope"), None);
    }

    /// `asset.distinct` as it is on disk: changing a byte of these means
    /// journals written since no longer read back the same.
    #[test]
    fn keeping_photos_together_and_taking_it_back_are_written_byte_for_byte_as_pinned() {
        let id = "01JDXV00000000000000000001";
        let pinned = [
            (
                Op::AssetDistinct {
                    distinct_id: id.into(),
                    assets: vec!["01JDXK3M8Q4T7W2N5R9B6C0FHZ".into(), "01JDXK3M8Q4T7W2N5R9B6C0FJ0".into()],
                },
                r#"{"v":1,"seq":1,"ts":"2026-12-31T10:00:00Z","actor":"user:01JDXK3M8Q4T7W2N5R9B6C0FHZ","op_id":"01JDXM00000000000000000000","op":"asset.distinct","args":{"assets":["01JDXK3M8Q4T7W2N5R9B6C0FHZ","01JDXK3M8Q4T7W2N5R9B6C0FJ0"],"distinct_id":"01JDXV00000000000000000001","value":true}}"#,
            ),
            (
                Op::AssetDistinctClear { distinct_id: id.into() },
                r#"{"v":1,"seq":2,"ts":"2026-12-31T10:00:00Z","actor":"user:01JDXK3M8Q4T7W2N5R9B6C0FHZ","op_id":"01JDXM00000000000000000000","op":"asset.distinct","args":{"distinct_id":"01JDXV00000000000000000001","value":false}}"#,
            ),
        ];
        for (n, (op, line)) in pinned.into_iter().enumerate() {
            let r = Record {
                v: 1,
                seq: n as u64 + 1,
                ts: Timestamp::parse("2026-12-31T10:00:00Z").unwrap(),
                actor: "user:01JDXK3M8Q4T7W2N5R9B6C0FHZ".into(),
                op_id: "01JDXM00000000000000000000".into(),
                op: op.name().into(),
                args: op.args(),
            };
            assert_eq!(String::from_utf8(r.to_line()).unwrap(), line);
            assert_eq!(Record::parse(line.as_bytes()).unwrap().parsed_op().unwrap(), Some(op));
        }
    }

    #[test]
    fn keeping_photos_together_names_two_to_a_thousand_different_photos_and_a_ulid() {
        let id = "01JDXV00000000000000000001";
        let parse = |args: Value| Op::parse("asset.distinct", &args);
        let many = |n: usize| (0..n).map(|i| format!("P{i}")).collect::<Vec<_>>();
        for n in [2, MAX_DISTINCT] {
            assert!(parse(json!({"distinct_id": id, "assets": many(n), "value": true})).is_ok());
        }
        for bad in [
            json!({"distinct_id": id, "assets": many(1), "value": true}),
            json!({"distinct_id": id, "assets": ["A", "A"], "value": true}),
            json!({"distinct_id": id, "assets": many(MAX_DISTINCT + 1), "value": true}),
            json!({"distinct_id": "mine", "assets": many(2), "value": true}),
            json!({"distinct_id": id, "value": true}),
            json!({"distinct_id": id, "assets": many(2)}),
            json!({"assets": many(2), "value": true}),
            json!({"distinct_id": "mine", "value": false}),
        ] {
            assert!(parse(bad.clone()).is_err(), "{bad}");
        }
    }

    #[test]
    fn unknown_op_is_not_an_error() {
        assert_eq!(Op::parse("person.name", &json!({"x": 1})).unwrap(), None);
        assert!(Op::parse("tag.add", &json!({"assets": "nope"})).is_err());
    }
}

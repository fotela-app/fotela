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
    pub const ALL: [&str; 4] = [TITLE, DESCRIPTION, CAPTURED, GPS];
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

/// The operations implemented in P0. Asset and album ids are kept as plain
/// strings: replay must tolerate references to things that no longer exist.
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

impl Op {
    pub fn parse(op: &str, args: &Value) -> Result<Option<Self>, FormatError> {
        fn de<T: serde::de::DeserializeOwned>(args: &Value) -> Result<T, FormatError> {
            Ok(T::deserialize(args)?)
        }
        Ok(Some(match op {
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
            _ => return Ok(None),
        }))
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
            Op::FieldSet { .. } => "field.set",
            Op::FieldClear { .. } => "field.clear",
            Op::AssetTrash { .. } => "asset.trash",
            Op::AssetRestore { .. } => "asset.restore",
            Op::AssetPurge { .. } => "asset.purge",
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
            Op::AlbumRevoke { album_id, account_id } => json!({"album_id": album_id, "account_id": account_id}),
            Op::FieldSet { asset, name, value } => json!({"asset": asset, "name": name, "value": value}),
            Op::FieldClear { asset, name } => json!({"asset": asset, "name": name}),
            Op::AssetTrash { assets } | Op::AssetRestore { assets } => json!({"assets": assets}),
            Op::AssetPurge { asset, content_hashes } => json!({"asset": asset, "content_hashes": content_hashes}),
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
            | Op::AssetRestore { assets } => assets.iter().map(String::as_str).collect(),
            Op::FieldSet { asset, .. } | Op::FieldClear { asset, .. } | Op::AssetPurge { asset, .. } => {
                vec![asset.as_str()]
            }
            Op::AlbumCreate { .. }
            | Op::AlbumRename { .. }
            | Op::AlbumDelete { .. }
            | Op::AlbumShare { .. }
            | Op::AlbumGrant { .. }
            | Op::AlbumRevoke { .. } => Vec::new(),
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
        ];
        for op in ops {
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

    #[test]
    fn an_album_sharing_operation_without_one_of_its_arguments_is_an_error() {
        assert!(Op::parse("album.share", &json!({"album_id": "A"})).is_err());
        assert!(Op::parse("album.grant", &json!({"album_id": "A", "account_id": "B"})).is_err());
        assert!(Op::parse("album.revoke", &json!({"album_id": "A"})).is_err());
    }

    #[test]
    fn unknown_op_is_not_an_error() {
        assert_eq!(Op::parse("person.name", &json!({"x": 1})).unwrap(), None);
        assert!(Op::parse("tag.add", &json!({"assets": "nope"})).is_err());
    }
}

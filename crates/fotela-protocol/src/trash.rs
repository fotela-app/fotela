//! `meta/<slug>/trash/<run id>.json`: what one emptying of the trash set out
//! to purge, and what became of it.
//!
//! The document is truth and an audit, never read by the index. It is
//! written before anything is removed and once more when the run ends; after
//! that it never changes. Byte rules, as for the sidecar:
//!
//! * UTF-8, two-space pretty printing, one trailing newline.
//! * Keys in the order of the struct fields below; keys this build does not
//!   know are kept and written after the known ones, sorted.
//! * What is not known yet is left out, never `null`: a run without
//!   `outcome` has not ended, or died.

use crate::{AssetId, ContentHash, FormatError, Locator, Timestamp};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const TRASH_RUN_VERSION: u32 = 1;

/// The folder of a library's metadata the documents are in.
pub const TRASH_FOLDER: &str = "trash";

/// An asset a run set out to purge.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Planned {
    pub asset_id: AssetId,
    pub trashed_at: Timestamp,
    /// Of all its files together.
    pub bytes: u64,
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
}

/// A file of a purged asset that could not be removed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Leftover {
    pub asset_id: AssetId,
    pub content_hash: ContentHash,
    pub locator: Locator,
    pub reason: String,
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
}

/// How a run ended.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Outcome {
    pub finished: Timestamp,
    pub purged: Vec<AssetId>,
    /// Planned, but no longer in the trash, or not for long enough, when its
    /// turn came.
    pub kept: Vec<AssetId>,
    pub leftovers: Vec<Leftover>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TrashRun {
    pub v: u32,
    /// A ULID; also the file's name.
    pub run_id: String,
    /// Who emptied, as journal records name them.
    pub actor: String,
    /// Only assets in the trash for at least this many seconds were planned.
    pub older_than_s: u64,
    pub started: Timestamp,
    pub planned: Vec<Planned>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outcome: Option<Outcome>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
}

impl TrashRun {
    /// The name the document has among the library's documents.
    pub fn doc_name(&self) -> String {
        format!("{TRASH_FOLDER}/{}.json", self.run_id)
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = serde_json::to_vec_pretty(self).expect("document serialises");
        out.push(b'\n');
        out
    }

    /// Refuses a document written by a newer format.
    pub fn parse(bytes: &[u8]) -> Result<Self, FormatError> {
        let value: serde_json::Value = serde_json::from_slice(bytes)?;
        let found = value
            .get("v")
            .and_then(|v| v.as_u64())
            .ok_or_else(|| FormatError::Invalid("a trash run has no version".into()))?;
        if found == 0 || found > TRASH_RUN_VERSION as u64 {
            return Err(FormatError::Version {
                what: "trash run",
                found,
                max: TRASH_RUN_VERSION,
            });
        }
        Ok(serde_json::from_value(value)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn begun() -> TrashRun {
        TrashRun {
            v: TRASH_RUN_VERSION,
            run_id: "00000000000000000000000009".into(),
            actor: "cli".into(),
            older_than_s: 2_592_000,
            started: Timestamp::from_unix_seconds(5_184_000),
            planned: vec![Planned {
                asset_id: AssetId::from_u128(1),
                trashed_at: Timestamp::from_unix_seconds(86_400),
                bytes: 1234,
                extra: BTreeMap::new(),
            }],
            outcome: None,
            extra: BTreeMap::new(),
        }
    }

    fn ended() -> TrashRun {
        TrashRun {
            outcome: Some(Outcome {
                finished: Timestamp::from_unix_seconds(5_184_001),
                purged: vec![AssetId::from_u128(1)],
                kept: vec![],
                leftovers: vec![Leftover {
                    asset_id: AssetId::from_u128(1),
                    content_hash: ContentHash::from_bytes(&[0xab; 32]),
                    locator: Locator::from_raw("p:1:2019/06/a.jpg"),
                    reason: "permission denied".into(),
                    extra: BTreeMap::new(),
                }],
                extra: BTreeMap::new(),
            }),
            ..begun()
        }
    }

    /// The document exactly as it is on disk, before and after the end.
    const BEGUN: &str = r#"{
  "v": 1,
  "run_id": "00000000000000000000000009",
  "actor": "cli",
  "older_than_s": 2592000,
  "started": "1970-03-02T00:00:00Z",
  "planned": [
    {
      "asset_id": "00000000000000000000000001",
      "trashed_at": "1970-01-02T00:00:00Z",
      "bytes": 1234
    }
  ]
}
"#;

    const ENDED: &str = r#"{
  "v": 1,
  "run_id": "00000000000000000000000009",
  "actor": "cli",
  "older_than_s": 2592000,
  "started": "1970-03-02T00:00:00Z",
  "planned": [
    {
      "asset_id": "00000000000000000000000001",
      "trashed_at": "1970-01-02T00:00:00Z",
      "bytes": 1234
    }
  ],
  "outcome": {
    "finished": "1970-03-02T00:00:01Z",
    "purged": [
      "00000000000000000000000001"
    ],
    "kept": [],
    "leftovers": [
      {
        "asset_id": "00000000000000000000000001",
        "content_hash": "abababababababababababababababababababababababababababababababab",
        "locator": "p:1:2019/06/a.jpg",
        "reason": "permission denied"
      }
    ]
  }
}
"#;

    #[test]
    fn the_document_is_written_byte_for_byte_as_pinned_and_reads_back() {
        for (run, golden) in [(begun(), BEGUN), (ended(), ENDED)] {
            assert_eq!(String::from_utf8(run.to_bytes()).unwrap(), golden);
            assert_eq!(TrashRun::parse(golden.as_bytes()).unwrap(), run);
        }
    }

    #[test]
    fn keys_this_build_does_not_know_are_kept_at_every_level() {
        let newer = ENDED
            .replace("  \"v\": 1,", "  \"zeta\": [1],\n  \"v\": 1,")
            .replace("      \"bytes\": 1234", "      \"bytes\": 1234,\n      \"name\": \"a\"")
            .replace("    \"kept\": [],", "    \"kept\": [],\n    \"host\": \"nas\",")
            .replace(
                "        \"reason\": \"permission denied\"",
                "        \"reason\": \"permission denied\",\n        \"tries\": 2",
            );
        let parsed = TrashRun::parse(newer.as_bytes()).unwrap();
        assert_eq!(parsed.extra["zeta"], serde_json::json!([1]));
        assert_eq!(parsed.planned[0].extra["name"], "a");
        let outcome = parsed.outcome.as_ref().unwrap();
        assert_eq!(outcome.extra["host"], "nas");
        assert_eq!(outcome.leftovers[0].extra["tries"], 2);
        assert_eq!(TrashRun::parse(&parsed.to_bytes()).unwrap(), parsed);
    }

    #[test]
    fn a_document_from_another_version_is_refused() {
        for v in ["0", "2", "99"] {
            let other = BEGUN.replace("\"v\": 1", &format!("\"v\": {v}"));
            assert!(
                matches!(TrashRun::parse(other.as_bytes()), Err(FormatError::Version { .. })),
                "v {v}"
            );
        }
        assert!(TrashRun::parse(BEGUN.replace("  \"v\": 1,\n", "").as_bytes()).is_err());
    }

    #[test]
    fn a_cut_off_document_does_not_parse() {
        for cut in [0, 1, ENDED.len() / 2, ENDED.len() - 3] {
            assert!(TrashRun::parse(&ENDED.as_bytes()[..cut]).is_err(), "cut at {cut}");
        }
    }

    #[test]
    fn the_document_is_named_after_its_run() {
        assert_eq!(begun().doc_name(), "trash/00000000000000000000000009.json");
    }
}

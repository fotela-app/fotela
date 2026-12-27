//! Where a data directory is backed up (`backup.json`), and the tags fotela
//! puts on the snapshots of a restic repository.
//!
//! The document is truth, kept beside `instance.json`, and is itself never
//! backed up: a restored copy must not go on writing into the backup of the
//! original. Byte rules, as for the sidecar: UTF-8, two-space pretty printing,
//! one trailing newline; keys in the order of the fields, keys this build does
//! not know kept after them, sorted; what is not there is left out, never `null`.
//!
//! The tags must stay readable: old backups carry them for good. A backup is
//! the snapshots with one backup id; it exists once it has a [`Part::Cut`],
//! which is made last.

use crate::{FormatError, InstanceId, Slug};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt;

pub const BACKUP_VERSION: u32 = 1;

/// The document's name, among the documents of the data directory.
pub const BACKUP_DOC: &str = "backup.json";

/// `backup.json`.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct BackupDoc {
    pub v: u32,
    /// The folder, as an absolute path.
    pub dir: String,
    /// The id of the repository in it. Another repository there, or none, is
    /// never written to.
    pub repo_id: String,
    /// Whether the files of external libraries are included.
    pub external: bool,
    /// The repository's password; none when it was made without.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub password: Option<String>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
}

/// Without the password, which must not end up in a log. Unknown keys could
/// be secrets of a newer version, so only their names are shown.
impl fmt::Debug for BackupDoc {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BackupDoc")
            .field("v", &self.v)
            .field("dir", &self.dir)
            .field("repo_id", &self.repo_id)
            .field("external", &self.external)
            .field("password", &self.password.as_ref().map(|_| "..."))
            .field("extra", &self.extra.keys())
            .finish()
    }
}

impl BackupDoc {
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = serde_json::to_vec_pretty(self).expect("document serialises");
        out.push(b'\n');
        out
    }

    /// Refuses a document written by a newer format. What is wrong is said
    /// without quoting the document.
    pub fn parse(bytes: &[u8]) -> Result<Self, FormatError> {
        let unreadable = || FormatError::Invalid(format!("{BACKUP_DOC} is not a document fotela can read"));
        let value: serde_json::Value = serde_json::from_slice(bytes).map_err(|_| unreadable())?;
        let found = value.get("v").and_then(|v| v.as_u64()).ok_or_else(unreadable)?;
        if found == 0 || found > BACKUP_VERSION as u64 {
            return Err(FormatError::Version {
                what: "backup document",
                found,
                max: BACKUP_VERSION,
            });
        }
        serde_json::from_value(value).map_err(|_| unreadable())
    }
}

/// What a snapshot holds.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Part {
    /// Originals, sidecars and sealed journal segments.
    Files,
    /// The files of one external library.
    External(Slug),
    /// Everything that changes in place. Made last: with it the backup exists.
    Cut,
}

/// The tags of one snapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackupTags {
    pub instance: InstanceId,
    /// A ULID, the same on every snapshot of one backup.
    pub backup: String,
    pub part: Part,
    /// On the cut only: whether every original was there and whole.
    pub complete: Option<bool>,
    /// On the cut of a backup with a list of originals: the bytes of the copies beside restic's
    /// files that are whole. For showing how much a backup holds without reading its list.
    pub copies: Option<u64>,
}

/// The mark of a snapshot made by fotela, with the version of these tags.
pub const TAG_FOTELA: &str = "fotela-1";
const COMPLETE: &str = "complete";
const INCOMPLETE: &str = "incomplete";
const COPIES: &str = "copies";

impl BackupTags {
    pub fn to_tags(&self) -> Vec<String> {
        let mut out = vec![
            TAG_FOTELA.to_owned(),
            format!("instance={}", self.instance),
            format!("backup={}", self.backup),
            match &self.part {
                Part::Files => "part=files".to_owned(),
                Part::Cut => "part=cut".to_owned(),
                Part::External(slug) => format!("part=external:{}", slug.as_str()),
            },
        ];
        match self.complete {
            Some(true) => out.push(COMPLETE.to_owned()),
            Some(false) => out.push(INCOMPLETE.to_owned()),
            None => {}
        }
        if let Some(bytes) = self.copies {
            out.push(format!("{COPIES}={bytes}"));
        }
        out
    }

    /// `None` for a snapshot that is not fotela's, or whose tags do not say
    /// what it is. Tags this build does not know are passed over.
    pub fn parse(tags: &[String]) -> Option<BackupTags> {
        let one = |key: &str| {
            let mut values = tags.iter().filter_map(|t| t.strip_prefix(key)?.strip_prefix('='));
            let value = values.next()?;
            // Two different answers are no answer.
            values.all(|v| v == value).then_some(value)
        };
        let has = |tag: &str| tags.iter().any(|t| t == tag);
        if !has(TAG_FOTELA) {
            return None;
        }
        let part = match one("part")? {
            "files" => Part::Files,
            "cut" => Part::Cut,
            other => Part::External(Slug::parse(other.strip_prefix("external:")?).ok()?),
        };
        let backup = one("backup")?;
        // A backup id is a ULID, as an instance id is.
        InstanceId::parse(backup).ok()?;
        Some(BackupTags {
            instance: InstanceId::parse(one("instance")?).ok()?,
            backup: backup.to_owned(),
            complete: match (&part, has(COMPLETE), has(INCOMPLETE)) {
                (Part::Cut, true, false) => Some(true),
                (Part::Cut, false, true) => Some(false),
                // A cut that does not say is taken for the worse.
                (Part::Cut, _, _) => Some(false),
                _ => None,
            },
            copies: one(COPIES).and_then(|bytes| bytes.parse().ok()).filter(|_| part == Part::Cut),
            part,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(password: Option<&str>) -> BackupDoc {
        BackupDoc {
            v: BACKUP_VERSION,
            dir: "/mnt/backup/fotela".into(),
            repo_id: "ab".repeat(32),
            external: false,
            password: password.map(str::to_owned),
            extra: BTreeMap::new(),
        }
    }

    const OPEN: &str = r#"{
  "v": 1,
  "dir": "/mnt/backup/fotela",
  "repo_id": "abababababababababababababababababababababababababababababababab",
  "external": false
}
"#;

    const LOCKED: &str = r#"{
  "v": 1,
  "dir": "/mnt/backup/fotela",
  "repo_id": "abababababababababababababababababababababababababababababababab",
  "external": false,
  "password": "correct horse"
}
"#;

    #[test]
    fn the_document_is_written_byte_for_byte_as_pinned_and_reads_back() {
        for (doc, golden) in [(doc(None), OPEN), (doc(Some("correct horse")), LOCKED)] {
            assert_eq!(String::from_utf8(doc.to_bytes()).unwrap(), golden);
            assert_eq!(BackupDoc::parse(golden.as_bytes()).unwrap(), doc);
        }
    }

    #[test]
    fn keys_this_build_does_not_know_are_kept() {
        let newer = OPEN.replace("  \"v\": 1,", "  \"zeta\": [1],\n  \"v\": 1,");
        let parsed = BackupDoc::parse(newer.as_bytes()).unwrap();
        assert_eq!(parsed.extra["zeta"], serde_json::json!([1]));
        assert_eq!(BackupDoc::parse(&parsed.to_bytes()).unwrap(), parsed);
    }

    #[test]
    fn a_document_from_another_version_and_a_cut_off_one_are_refused() {
        for v in ["0", "2", "99"] {
            let other = OPEN.replace("\"v\": 1", &format!("\"v\": {v}"));
            assert!(
                matches!(BackupDoc::parse(other.as_bytes()), Err(FormatError::Version { .. })),
                "v {v}"
            );
        }
        for cut in [0, 1, LOCKED.len() / 2, LOCKED.len() - 3] {
            assert!(BackupDoc::parse(&LOCKED.as_bytes()[..cut]).is_err(), "cut at {cut}");
        }
    }

    #[test]
    fn the_password_is_in_no_debug_text_and_no_error() {
        let mut held = doc(Some("correct horse"));
        held.extra.insert("other".into(), serde_json::json!("second secret"));
        let shown = format!("{held:?} {held:#?}");
        assert!(
            !shown.contains("correct horse") && !shown.contains("second secret"),
            "{shown}"
        );
        for bad in [
            LOCKED.replace("\"correct horse\"", "{\"correct horse\": 1}"),
            LOCKED.replace("\"external\": false", "\"external\": \"correct horse\""),
            LOCKED.replace("\"v\": 1", "\"v\": \"correct horse\""),
            LOCKED[..LOCKED.len() - 3].to_owned(),
        ] {
            let said = BackupDoc::parse(bad.as_bytes()).unwrap_err();
            assert!(!format!("{said} {said:?}").contains("correct horse"), "{said:?}");
        }
    }

    fn tags(part: Part, complete: Option<bool>) -> BackupTags {
        BackupTags {
            instance: InstanceId::from_u128(1),
            backup: "00000000000000000000000009".into(),
            part,
            complete,
            copies: None,
        }
    }

    #[test]
    fn the_tags_of_a_snapshot_are_as_pinned_and_read_back() {
        let external = Part::External(Slug::parse("trips").unwrap());
        for (tags, golden) in [
            (
                tags(Part::Files, None),
                "fotela-1 instance=00000000000000000000000001 backup=00000000000000000000000009 part=files",
            ),
            (
                tags(external, None),
                "fotela-1 instance=00000000000000000000000001 backup=00000000000000000000000009 part=external:trips",
            ),
            (
                tags(Part::Cut, Some(true)),
                "fotela-1 instance=00000000000000000000000001 backup=00000000000000000000000009 part=cut complete",
            ),
            (
                tags(Part::Cut, Some(false)),
                "fotela-1 instance=00000000000000000000000001 backup=00000000000000000000000009 part=cut incomplete",
            ),
        ] {
            assert_eq!(tags.to_tags().join(" "), golden);
            assert_eq!(BackupTags::parse(&tags.to_tags()).as_ref(), Some(&tags));
            // restic writes tags with commas between them, and keeps their order as it likes.
            assert!(tags.to_tags().iter().all(|t| !t.contains(',')));
            let mut turned = tags.to_tags();
            turned.reverse();
            turned.push("something-new".into());
            assert_eq!(BackupTags::parse(&turned), Some(tags));
        }
    }

    #[test]
    fn the_tag_with_the_size_of_the_copies_reads_back_and_a_cut_without_it_has_none() {
        let with = BackupTags {
            copies: Some(500_000_000_000),
            ..tags(Part::Cut, Some(true))
        };
        let golden = "fotela-1 instance=00000000000000000000000001 backup=00000000000000000000000009 part=cut complete copies=500000000000";
        assert_eq!(with.to_tags().join(" "), golden);
        assert_eq!(BackupTags::parse(&with.to_tags()), Some(with));
        let without = tags(Part::Cut, Some(true));
        assert_eq!(BackupTags::parse(&without.to_tags()).unwrap().copies, None);
        let mut files = tags(Part::Files, None).to_tags();
        files.push("copies=5".into());
        assert_eq!(BackupTags::parse(&files).unwrap().copies, None);
        let mut unclear = tags(Part::Cut, Some(true)).to_tags();
        unclear.push("copies=many".into());
        assert_eq!(BackupTags::parse(&unclear), Some(tags(Part::Cut, Some(true))));
    }

    #[test]
    fn a_snapshot_that_is_not_fotelas_or_does_not_say_what_it_is_has_no_tags() {
        let good = tags(Part::Files, None).to_tags();
        for without in 0..good.len() {
            let mut some = good.clone();
            some.remove(without);
            assert_eq!(BackupTags::parse(&some), None, "{some:?}");
        }
        assert_eq!(BackupTags::parse(&[]), None);
        for (from, to) in [
            ("part=files", "part=external:"),
            ("part=files", "part=external:../x"),
            ("part=files", "part=moon"),
            ("backup=00000000000000000000000009", "backup=../x"),
        ] {
            let bad: Vec<String> = good.iter().map(|t| t.replace(from, to)).collect();
            assert_eq!(BackupTags::parse(&bad), None, "{bad:?}");
        }
        let mut two = good;
        two.push("backup=00000000000000000000000008".into());
        assert_eq!(BackupTags::parse(&two), None);
    }

    #[test]
    fn a_cut_that_does_not_say_whether_it_is_complete_is_not() {
        for complete in [None, Some(true)] {
            let mut some = tags(Part::Cut, complete).to_tags();
            if complete.is_some() {
                some.push("incomplete".into());
            }
            assert_eq!(BackupTags::parse(&some).unwrap().complete, Some(false));
        }
    }
}

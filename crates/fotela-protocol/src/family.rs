//! `meta/system/family.json`: the family, people and how they are related
//! (OpenSpec change `family-and-friends`, design decision 6).
//!
//! The document is truth, not cache, and is rewritten whole on every change.
//! Byte rules, as for the account document:
//!
//! * UTF-8, two-space pretty printing, one trailing newline.
//! * Keys in the order of the struct fields below; keys this build does not
//!   know are kept and written after the known ones, sorted. A field that is
//!   absent or false is left out.
//! * A relation's `kind` is free text, so that a kind a later build adds is
//!   kept, not refused. The five known kinds are facts stated once:
//!   [`PARENT`] (`a` is `b`'s parent) and the symmetric [`PARTNER`],
//!   [`SIBLING`], [`FRIEND`] and [`RELATIVE`], stored with the smaller id as `a`.
//!   What one member is to another is worked out from these, never stored.

use crate::journal::FaceBox;
use crate::{AccountId, FormatError, LibraryId, MemberId};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const FAMILY_VERSION: u32 = 1;

/// `a` is `b`'s parent.
pub const PARENT: &str = "parent";
pub const PARTNER: &str = "partner";
pub const SIBLING: &str = "sibling";
pub const FRIEND: &str = "friend";
/// Related in a way the other kinds do not say.
pub const RELATIVE: &str = "relative";

/// The kinds this build knows, in the order above.
pub const KINDS: [&str; 5] = [PARENT, PARTNER, SIBLING, FRIEND, RELATIVE];

/// `rename` when only the member (or an administrator) may rename the people
/// in photos linked to them.
pub const RENAME_SELF: &str = "self";

fn no<T>(v: &Option<T>) -> bool {
    v.is_none()
}

fn not(v: &bool) -> bool {
    !v
}

/// One face shown as a member's picture: named as the journal names a face,
/// by its asset and box, in the library that holds it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Picture {
    pub library_id: LibraryId,
    pub asset_id: String,
    #[serde(rename = "box")]
    pub face_box: FaceBox,
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
}

/// A person of the family, with or without an account.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Member {
    pub member_id: MemberId,
    /// For a member with an account, the account's name when it was last
    /// written here; the account's name is the one shown.
    pub name: String,
    #[serde(default, skip_serializing_if = "no")]
    pub account_id: Option<AccountId>,
    /// `female` or `male`; only chooses words (mother or father).
    #[serde(default, skip_serializing_if = "no")]
    pub gender: Option<String>,
    /// Remembered: no longer living.
    #[serde(default, skip_serializing_if = "not")]
    pub memorial: bool,
    /// [`RENAME_SELF`], or absent.
    #[serde(default, skip_serializing_if = "no")]
    pub rename: Option<String>,
    #[serde(default, skip_serializing_if = "no")]
    pub picture: Option<Picture>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
}

impl Member {
    /// A member with a name and nothing else set.
    pub fn new(member_id: MemberId, name: &str) -> Self {
        Self {
            member_id,
            name: name.to_owned(),
            account_id: None,
            gender: None,
            memorial: false,
            rename: None,
            picture: None,
            extra: BTreeMap::new(),
        }
    }
}

/// One fact: `a` is `kind` to `b` (for [`PARENT`], `a` is `b`'s parent).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Relation {
    pub kind: String,
    pub a: MemberId,
    pub b: MemberId,
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
}

impl Relation {
    /// The fact as it is stored: a symmetric kind with the smaller id first.
    pub fn new(kind: &str, a: MemberId, b: MemberId) -> Self {
        let (a, b) = if kind != PARENT && b < a { (b, a) } else { (a, b) };
        Self {
            kind: kind.to_owned(),
            a,
            b,
            extra: BTreeMap::new(),
        }
    }

    /// Whether it states the same fact as `other`, whatever their unknown keys.
    pub fn same_fact(&self, other: &Relation) -> bool {
        self.kind == other.kind && self.a == other.a && self.b == other.b
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FamilyDoc {
    pub v: u32,
    pub members: Vec<Member>,
    pub relations: Vec<Relation>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
}

impl FamilyDoc {
    /// What a data directory without the file has.
    pub fn empty() -> Self {
        Self {
            v: FAMILY_VERSION,
            members: Vec::new(),
            relations: Vec::new(),
            extra: BTreeMap::new(),
        }
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = serde_json::to_vec_pretty(self).expect("document serialises");
        out.push(b'\n');
        out
    }

    /// Refuses a document written by a newer format, and one that does not
    /// parse: a damaged document is never taken as an empty family.
    pub fn parse(bytes: &[u8]) -> Result<Self, FormatError> {
        let value: serde_json::Value = serde_json::from_slice(bytes)?;
        let found = value
            .get("v")
            .and_then(|v| v.as_u64())
            .ok_or_else(|| FormatError::Invalid("family.json has no version".into()))?;
        if found == 0 || found > FAMILY_VERSION as u64 {
            return Err(FormatError::Version {
                what: "family.json",
                found,
                max: FAMILY_VERSION,
            });
        }
        Ok(serde_json::from_value(value)?)
    }

    pub fn member(&self, id: &MemberId) -> Option<&Member> {
        self.members.iter().find(|m| &m.member_id == id)
    }

    /// The member of an account, if it has one yet.
    pub fn member_of(&self, account: &AccountId) -> Option<&Member> {
        self.members.iter().find(|m| m.account_id.as_ref() == Some(account))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(n: u128) -> MemberId {
        MemberId::from_u128(n)
    }

    fn doc() -> FamilyDoc {
        let mut hua = Member::new(m(1), "Hua 华");
        hua.gender = Some("female".into());
        hua.memorial = true;
        hua.rename = Some(RENAME_SELF.into());
        hua.picture = Some(Picture {
            library_id: LibraryId::from_u128(7),
            asset_id: "01JDXK3M8Q4T7W2N5R9B6C0FHZ".into(),
            face_box: FaceBox::new(1200, 800, 950, 1300).unwrap(),
            extra: BTreeMap::new(),
        });
        let mut wei = Member::new(m(2), "Wei");
        wei.account_id = Some(AccountId::from_u128(9));
        FamilyDoc {
            members: vec![hua, wei, Member::new(m(3), "Lin")],
            relations: vec![Relation::new(PARENT, m(1), m(2)), Relation::new(SIBLING, m(3), m(2))],
            ..FamilyDoc::empty()
        }
    }

    /// The document exactly as it is on disk. Changing a byte of this means
    /// existing data directories no longer read back the same.
    const GOLDEN: &str = r#"{
  "v": 1,
  "members": [
    {
      "member_id": "00000000000000000000000001",
      "name": "Hua 华",
      "gender": "female",
      "memorial": true,
      "rename": "self",
      "picture": {
        "library_id": "00000000000000000000000007",
        "asset_id": "01JDXK3M8Q4T7W2N5R9B6C0FHZ",
        "box": [
          1200,
          800,
          950,
          1300
        ]
      }
    },
    {
      "member_id": "00000000000000000000000002",
      "name": "Wei",
      "account_id": "00000000000000000000000009"
    },
    {
      "member_id": "00000000000000000000000003",
      "name": "Lin"
    }
  ],
  "relations": [
    {
      "kind": "parent",
      "a": "00000000000000000000000001",
      "b": "00000000000000000000000002"
    },
    {
      "kind": "sibling",
      "a": "00000000000000000000000002",
      "b": "00000000000000000000000003"
    }
  ]
}
"#;

    #[test]
    fn the_document_is_written_byte_for_byte_as_pinned_and_reads_back() {
        assert_eq!(String::from_utf8(doc().to_bytes()).unwrap(), GOLDEN);
        assert_eq!(FamilyDoc::parse(GOLDEN.as_bytes()).unwrap(), doc());
    }

    #[test]
    fn an_empty_document_is_three_keys() {
        assert_eq!(
            String::from_utf8(FamilyDoc::empty().to_bytes()).unwrap(),
            "{\n  \"v\": 1,\n  \"members\": [],\n  \"relations\": []\n}\n"
        );
    }

    #[test]
    fn a_symmetric_fact_is_stored_with_the_smaller_id_first_and_a_parent_fact_as_said() {
        let s = Relation::new(PARTNER, m(5), m(4));
        assert_eq!((s.a.clone(), s.b.clone()), (m(4), m(5)));
        let p = Relation::new(PARENT, m(5), m(4));
        assert_eq!((p.a.clone(), p.b.clone()), (m(5), m(4)));
        assert!(s.same_fact(&Relation::new(PARTNER, m(4), m(5))));
    }

    #[test]
    fn keys_and_kinds_this_build_does_not_know_are_kept_at_every_level() {
        let newer = GOLDEN
            .replace("  \"v\": 1,", "  \"tree\": 1,\n  \"v\": 1,")
            .replace(
                "      \"name\": \"Lin\"\n",
                "      \"name\": \"Lin\",\n      \"born\": 1990\n",
            )
            .replace("\"kind\": \"sibling\"", "\"kind\": \"godparent\"");
        let parsed = FamilyDoc::parse(newer.as_bytes()).unwrap();
        assert_eq!(parsed.relations[1].kind, "godparent");
        assert_eq!(parsed.members[2].extra["born"], 1990);
        let written = String::from_utf8(parsed.to_bytes()).unwrap();
        assert_eq!(FamilyDoc::parse(written.as_bytes()).unwrap(), parsed);
        assert!(written.ends_with("  ],\n  \"tree\": 1\n}\n"));
    }

    #[test]
    fn a_newer_version_a_missing_version_and_a_cut_off_document_are_refused() {
        let newer = GOLDEN.replace("\"v\": 1", "\"v\": 2");
        assert!(matches!(
            FamilyDoc::parse(newer.as_bytes()),
            Err(FormatError::Version { found: 2, .. })
        ));
        assert!(FamilyDoc::parse(b"{\"members\": [], \"relations\": []}").is_err());
        assert!(FamilyDoc::parse(&GOLDEN.as_bytes()[..GOLDEN.len() / 2]).is_err());
    }

    #[test]
    fn a_picture_with_a_box_outside_the_photo_is_refused() {
        let bad = GOLDEN.replace("          1300\n", "          9999\n");
        assert!(FamilyDoc::parse(bad.as_bytes()).is_err());
    }
}

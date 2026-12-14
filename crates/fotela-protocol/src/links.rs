//! `meta/system/links.json`: the links that let a person in without an
//! account of theirs yet: invitations, reset links and collect links
//! (OpenSpec change `family-and-friends`).
//!
//! The document is truth, not cache, and is rewritten whole on every change.
//! Byte rules, as for the account document:
//!
//! * UTF-8, two-space pretty printing, one trailing newline.
//! * Keys in the order of the struct fields below; keys this build does not
//!   know are kept and written after the known ones, sorted. A field that is
//!   empty, absent or false is left out.
//! * `kind` is free text, so that a link of a kind a later build adds is
//!   kept, not refused.
//! * An invitation's or collect link's `token` is stored while the link is
//!   live, so that it can be shown again, and erased once it is used, ends,
//!   is taken back or is removed. A reset link is stored only as the BLAKE3
//!   hash of its token (`hash`).

use crate::{AccountId, FormatError, Grant, GroupId, LibraryId, LinkId, MemberId, Role, Timestamp};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt;

pub const LINKS_VERSION: u32 = 1;

/// A link by which a person joins with a login and password of their own.
pub const INVITATION: &str = "invitation";
/// A link by which an account's password is set anew.
pub const RESET: &str = "reset";
/// A link by which people without an account add photos to an album.
pub const COLLECT: &str = "collect";

fn no<T>(v: &Option<T>) -> bool {
    v.is_none()
}

fn not(v: &bool) -> bool {
    !v
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Link {
    pub link_id: LinkId,
    /// [`INVITATION`], [`RESET`], [`COLLECT`], or a kind a later build knows.
    pub kind: String,
    pub created: Timestamp,
    /// The account that made it.
    #[serde(default, skip_serializing_if = "no")]
    pub by: Option<AccountId>,
    /// When it stops working. Absent: never.
    #[serde(default, skip_serializing_if = "no")]
    pub ends: Option<Timestamp>,
    #[serde(default, skip_serializing_if = "no")]
    pub used: Option<Timestamp>,
    /// When an administrator took it back.
    #[serde(default, skip_serializing_if = "no")]
    pub withdrawn: Option<Timestamp>,
    /// The token itself, while the link is live (invitation, collect).
    #[serde(default, skip_serializing_if = "no")]
    pub token: Option<String>,
    /// `blake3:` and 64 lower-case hexadecimal characters: the hash of a reset
    /// link's token. Never the token.
    #[serde(default, skip_serializing_if = "no")]
    pub hash: Option<String>,
    /// A reset link: whose password it sets.
    #[serde(default, skip_serializing_if = "no")]
    pub account_id: Option<AccountId>,
    /// An invitation: the person's name.
    #[serde(default, skip_serializing_if = "no")]
    pub name: Option<String>,
    /// An invitation: the role of the account it makes.
    #[serde(default, skip_serializing_if = "no")]
    pub role: Option<Role>,
    /// An invitation: the groups the account joins.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub groups: Vec<GroupId>,
    /// An invitation: the account's grants.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub grants: Vec<Grant>,
    /// An invitation: the person gets a library of their own.
    #[serde(default, skip_serializing_if = "not")]
    pub own_library: bool,
    /// An invitation: that library, once made.
    #[serde(default, skip_serializing_if = "no")]
    pub library_id: Option<LibraryId>,
    /// An invitation: how the person who joins is related to a member of the family.
    #[serde(default, skip_serializing_if = "no")]
    pub relation: Option<LinkRelation>,
    /// An invitation: when the account it makes ends.
    #[serde(default, skip_serializing_if = "no")]
    pub account_ends: Option<Timestamp>,
    /// A collect link: its album, kept as the journal keeps album ids. Written
    /// after the other known keys, where a build that does not know it keeps
    /// it among the unknown ones, so that the bytes are the same either way.
    #[serde(default, skip_serializing_if = "no")]
    pub album_id: Option<String>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
}

impl Link {
    /// A link of `kind` with nothing else set.
    pub fn new(link_id: LinkId, kind: &str, created: Timestamp) -> Self {
        Self {
            link_id,
            kind: kind.to_owned(),
            created,
            by: None,
            ends: None,
            used: None,
            withdrawn: None,
            token: None,
            hash: None,
            account_id: None,
            name: None,
            role: None,
            groups: Vec::new(),
            grants: Vec::new(),
            own_library: false,
            library_id: None,
            relation: None,
            account_ends: None,
            album_id: None,
            extra: BTreeMap::new(),
        }
    }
}

/// The person who joins is `kind` of the member `of` (`parent`: the person
/// joining is that member's parent). The kinds are those of `family.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkRelation {
    pub kind: String,
    pub of: MemberId,
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
}

/// Never shows the token or its hash: links end up in logs and panic messages.
impl fmt::Debug for Link {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let hidden = |v: &Option<String>| v.as_ref().map(|_| "<hidden>");
        f.debug_struct("Link")
            .field("link_id", &self.link_id)
            .field("kind", &self.kind)
            .field("created", &self.created)
            .field("by", &self.by)
            .field("ends", &self.ends)
            .field("used", &self.used)
            .field("withdrawn", &self.withdrawn)
            .field("token", &hidden(&self.token))
            .field("hash", &hidden(&self.hash))
            .field("account_id", &self.account_id)
            .field("name", &self.name)
            .field("role", &self.role)
            .field("groups", &self.groups)
            .field("grants", &self.grants)
            .field("own_library", &self.own_library)
            .field("library_id", &self.library_id)
            .field("relation", &self.relation)
            .field("account_ends", &self.account_ends)
            .field("album_id", &self.album_id)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LinksDoc {
    pub v: u32,
    pub links: Vec<Link>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
}

impl LinksDoc {
    /// What a data directory without the file has.
    pub fn empty() -> Self {
        Self {
            v: LINKS_VERSION,
            links: Vec::new(),
            extra: BTreeMap::new(),
        }
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = serde_json::to_vec_pretty(self).expect("document serialises");
        out.push(b'\n');
        out
    }

    /// Refuses a document written by a newer format, and one that does not
    /// parse: a damaged document is never taken as one without links.
    pub fn parse(bytes: &[u8]) -> Result<Self, FormatError> {
        let value: serde_json::Value = serde_json::from_slice(bytes)?;
        let found = value
            .get("v")
            .and_then(|v| v.as_u64())
            .ok_or_else(|| FormatError::Invalid("links.json has no version".into()))?;
        if found == 0 || found > LINKS_VERSION as u64 {
            return Err(FormatError::Version {
                what: "links.json",
                found,
                max: LINKS_VERSION,
            });
        }
        Ok(serde_json::from_value(value)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Level;

    const TOKEN: &str = "fi1_0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    const COLLECT_TOKEN: &str = "fc1_fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210";
    const HASH: &str = "blake3:af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262";

    fn at(s: i64) -> Timestamp {
        Timestamp::from_unix_seconds(s)
    }

    fn doc() -> LinksDoc {
        let mut live = Link::new(LinkId::from_u128(1), INVITATION, at(1_795_593_600));
        live.by = Some(AccountId::from_u128(1));
        live.ends = Some(at(1_796_198_400));
        live.token = Some(TOKEN.into());
        live.name = Some("Wei 伟".into());
        live.role = Some(Role::Member);
        live.groups = vec![GroupId::from_u128(41)];
        live.grants = vec![Grant {
            library_id: LibraryId::from_u128(7),
            level: Level::Reader,
            since: None,
            extra: BTreeMap::new(),
        }];
        live.own_library = true;
        live.library_id = Some(LibraryId::from_u128(8));
        live.account_ends = Some(at(1_800_000_000));

        let mut used = Link::new(LinkId::from_u128(2), INVITATION, at(1_795_593_600));
        used.ends = Some(at(1_796_198_400));
        used.used = Some(at(1_795_600_000));
        used.name = Some("Hua".into());
        used.role = Some(Role::Administrator);

        let mut reset = Link::new(LinkId::from_u128(3), RESET, at(1_795_593_600));
        reset.by = Some(AccountId::from_u128(1));
        reset.ends = Some(at(1_795_680_000));
        reset.hash = Some(HASH.into());
        reset.account_id = Some(AccountId::from_u128(2));

        let mut collect = Link::new(LinkId::from_u128(4), COLLECT, at(1_795_593_600));
        collect.token = Some(COLLECT_TOKEN.into());
        collect.album_id = Some("01JDXM00000000000000000ALB".into());

        LinksDoc {
            links: vec![live, used, reset, collect],
            ..LinksDoc::empty()
        }
    }

    /// The document exactly as it is on disk. Changing a byte of this means
    /// existing data directories no longer read back the same.
    const GOLDEN: &str = r#"{
  "v": 1,
  "links": [
    {
      "link_id": "00000000000000000000000001",
      "kind": "invitation",
      "created": "2026-11-25T08:00:00Z",
      "by": "00000000000000000000000001",
      "ends": "2026-12-02T08:00:00Z",
      "token": "fi1_0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
      "name": "Wei 伟",
      "role": "member",
      "groups": [
        "00000000000000000000000019"
      ],
      "grants": [
        {
          "library_id": "00000000000000000000000007",
          "level": "reader"
        }
      ],
      "own_library": true,
      "library_id": "00000000000000000000000008",
      "account_ends": "2027-01-15T08:00:00Z"
    },
    {
      "link_id": "00000000000000000000000002",
      "kind": "invitation",
      "created": "2026-11-25T08:00:00Z",
      "ends": "2026-12-02T08:00:00Z",
      "used": "2026-11-25T09:46:40Z",
      "name": "Hua",
      "role": "administrator"
    },
    {
      "link_id": "00000000000000000000000003",
      "kind": "reset",
      "created": "2026-11-25T08:00:00Z",
      "by": "00000000000000000000000001",
      "ends": "2026-11-26T08:00:00Z",
      "hash": "blake3:af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262",
      "account_id": "00000000000000000000000002"
    },
    {
      "link_id": "00000000000000000000000004",
      "kind": "collect",
      "created": "2026-11-25T08:00:00Z",
      "token": "fc1_fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210",
      "album_id": "01JDXM00000000000000000ALB"
    }
  ]
}
"#;

    #[test]
    fn the_document_is_written_byte_for_byte_as_pinned_and_reads_back() {
        assert_eq!(String::from_utf8(doc().to_bytes()).unwrap(), GOLDEN);
        assert_eq!(LinksDoc::parse(GOLDEN.as_bytes()).unwrap(), doc());
    }

    #[test]
    fn an_invitations_relation_is_written_after_its_library_and_left_out_while_absent() {
        let mut d = doc();
        d.links[0].relation = Some(LinkRelation {
            kind: "parent".into(),
            of: MemberId::from_u128(5),
            extra: BTreeMap::new(),
        });
        let with = GOLDEN.replace(
            "      \"library_id\": \"00000000000000000000000008\",\n",
            "      \"library_id\": \"00000000000000000000000008\",\n      \"relation\": {\n        \"kind\": \"parent\",\n        \"of\": \"00000000000000000000000005\"\n      },\n",
        );
        assert_ne!(with, GOLDEN);
        assert_eq!(String::from_utf8(d.to_bytes()).unwrap(), with);
        assert_eq!(LinksDoc::parse(with.as_bytes()).unwrap(), d);
    }

    #[test]
    fn an_empty_document_is_two_keys() {
        assert_eq!(
            String::from_utf8(LinksDoc::empty().to_bytes()).unwrap(),
            "{\n  \"v\": 1,\n  \"links\": []\n}\n"
        );
    }

    #[test]
    fn a_link_of_a_kind_this_build_does_not_know_is_kept() {
        let newer = GOLDEN.replace("\"kind\": \"collect\"", "\"kind\": \"show\"");
        let parsed = LinksDoc::parse(newer.as_bytes()).unwrap();
        assert_eq!(parsed.links[3].kind, "show");
        assert_eq!(String::from_utf8(parsed.to_bytes()).unwrap(), newer);
    }

    #[test]
    fn keys_this_build_does_not_know_are_kept_at_every_level_and_written_after_the_known_ones() {
        let newer = GOLDEN
            .replace("  \"v\": 1,", "  \"zeta\": [1],\n  \"v\": 1,")
            .replace(
                "      \"name\": \"Hua\",",
                "      \"avatar\": \"h.png\",\n      \"name\": \"Hua\",",
            )
            .replace(
                "          \"level\": \"reader\"",
                "          \"until\": \"2027-01-01\",\n          \"level\": \"reader\"",
            );
        let parsed = LinksDoc::parse(newer.as_bytes()).unwrap();
        assert_eq!(parsed.extra["zeta"], serde_json::json!([1]));
        assert_eq!(parsed.links[1].extra["avatar"], "h.png");
        assert_eq!(parsed.links[0].grants[0].extra["until"], "2027-01-01");
        let written = String::from_utf8(parsed.to_bytes()).unwrap();
        let after = |earlier: &str, later: &str| written.find(earlier).unwrap() < written.find(later).unwrap();
        assert!(after("\"links\": [", "\"zeta\""), "{written}");
        assert!(after("\"role\": \"administrator\"", "\"avatar\""), "{written}");
        assert!(after("\"level\": \"reader\"", "\"until\""), "{written}");
        assert_eq!(LinksDoc::parse(written.as_bytes()).unwrap().to_bytes(), written.as_bytes());
    }

    #[test]
    fn a_document_from_a_newer_version_is_refused_not_half_read() {
        for v in ["0", "2", "99"] {
            let other = GOLDEN.replace("\"v\": 1", &format!("\"v\": {v}"));
            assert!(
                matches!(LinksDoc::parse(other.as_bytes()), Err(FormatError::Version { .. })),
                "v {v}"
            );
        }
        assert!(LinksDoc::parse(GOLDEN.replace("  \"v\": 1,\n", "").as_bytes()).is_err());
    }

    #[test]
    fn a_cut_off_document_does_not_parse() {
        for cut in [0, 1, GOLDEN.len() / 2, GOLDEN.len() - 3] {
            assert!(LinksDoc::parse(&GOLDEN.as_bytes()[..cut]).is_err(), "cut at {cut}");
        }
    }

    #[test]
    fn printing_a_link_for_debugging_shows_neither_a_token_nor_a_hash() {
        let text = format!("{:?}", doc());
        for secret in [TOKEN, COLLECT_TOKEN, HASH, "0123456789abcdef", "af1349b9"] {
            assert!(!text.contains(secret), "{secret} in {text}");
        }
        assert!(text.contains("Wei") && text.contains("<hidden>"), "{text}");
    }
}

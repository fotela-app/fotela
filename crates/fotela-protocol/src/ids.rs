//! Identifiers (design doc §3). All frozen after P0.

use serde::{Deserialize, Serialize};
use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("invalid {kind}: {value:?}")]
pub struct IdError {
    pub kind: &'static str,
    pub value: String,
}

fn err(kind: &'static str, value: &str) -> IdError {
    IdError {
        kind,
        value: value.to_owned(),
    }
}

const CROCKFORD: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

/// True for the canonical text form of a ULID: 26 upper-case Crockford
/// base32 characters, first character at most `7` (128 bits).
pub fn is_ulid(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 26 && b[0] <= b'7' && b.iter().all(|c| CROCKFORD.contains(c))
}

/// Encode a 128-bit value as canonical ULID text.
pub fn ulid_string(value: u128) -> String {
    let mut out = [0u8; 26];
    let mut v = value;
    for slot in out.iter_mut().rev() {
        *slot = CROCKFORD[(v & 31) as usize];
        v >>= 5;
    }
    String::from_utf8(out.to_vec()).expect("ascii")
}

/// The 128-bit value of canonical ULID text; `None` for any other text.
pub fn ulid_value(s: &str) -> Option<u128> {
    is_ulid(s).then(|| {
        s.bytes().fold(0, |v, c| {
            let digit = CROCKFORD.iter().position(|d| *d == c).expect("is_ulid checked it");
            v << 5 | digit as u128
        })
    })
}

macro_rules! ulid_id {
    ($(#[$m:meta])* $name:ident, $kind:literal) => {
        $(#[$m])*
        #[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
        #[serde(try_from = "String", into = "String")]
        pub struct $name(String);

        impl $name {
            pub fn parse(s: &str) -> Result<Self, IdError> {
                if is_ulid(s) { Ok(Self(s.to_owned())) } else { Err(err($kind, s)) }
            }
            pub fn from_u128(v: u128) -> Self { Self(ulid_string(v)) }
            pub fn as_str(&self) -> &str { &self.0 }
        }
        impl TryFrom<String> for $name {
            type Error = IdError;
            fn try_from(s: String) -> Result<Self, IdError> { Self::parse(&s) }
        }
        impl From<$name> for String {
            fn from(v: $name) -> String { v.0 }
        }
        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { f.write_str(&self.0) }
        }
    };
}

ulid_id!(
    /// One data directory.
    InstanceId,
    "instance_id"
);
ulid_id!(
    /// One library.
    LibraryId,
    "library_id"
);
ulid_id!(
    /// One account: a person who may log in.
    AccountId,
    "account_id"
);
ulid_id!(
    /// One device logged in to an account.
    DeviceId,
    "device_id"
);
ulid_id!(
    /// One link: an invitation, a reset link or a collect link (`meta/system/links.json`).
    LinkId,
    "link_id"
);
ulid_id!(
    /// One group of accounts (`groups` in the account document).
    GroupId,
    "group_id"
);
ulid_id!(
    /// One member of the family (`meta/system/family.json`), with or without an account.
    MemberId,
    "member_id"
);
ulid_id!(
    /// One asset: what the user sees as "a photo". Generated at first import,
    /// stored in the sidecar, stable across index rebuilds.
    AssetId,
    "asset_id"
);

/// Directory name of a library: `[a-z0-9-]{1,32}`, immutable after creation.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Slug(String);

impl Slug {
    pub fn parse(s: &str) -> Result<Self, IdError> {
        let ok = (1..=32).contains(&s.len())
            && s.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
            && s != "system"
            && s != "audit";
        if ok { Ok(Self(s.to_owned())) } else { Err(err("slug", s)) }
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
}
impl TryFrom<String> for Slug {
    type Error = IdError;
    fn try_from(s: String) -> Result<Self, IdError> {
        Self::parse(&s)
    }
}
impl From<Slug> for String {
    fn from(v: Slug) -> String {
        v.0
    }
}
impl fmt::Display for Slug {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// BLAKE3-256 of a blob's plaintext, 64 lower-case hex characters.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct ContentHash(String);

impl ContentHash {
    pub fn parse(s: &str) -> Result<Self, IdError> {
        let ok = s.len() == 64 && s.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c));
        if ok {
            Ok(Self(s.to_owned()))
        } else {
            Err(err("content_hash", s))
        }
    }
    pub fn to_bytes(&self) -> [u8; 32] {
        let hex = self.0.as_bytes();
        let nibble = |c: u8| if c.is_ascii_digit() { c - b'0' } else { c - b'a' + 10 };
        std::array::from_fn(|i| nibble(hex[2 * i]) << 4 | nibble(hex[2 * i + 1]))
    }

    pub fn from_bytes(bytes: &[u8; 32]) -> Self {
        const HEX: &[u8; 16] = b"0123456789abcdef";
        let mut s = String::with_capacity(64);
        for b in bytes {
            s.push(HEX[(b >> 4) as usize] as char);
            s.push(HEX[(b & 15) as usize] as char);
        }
        Self(s)
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
    /// First `n` hex characters.
    pub fn prefix(&self, n: usize) -> &str {
        &self.0[..n.min(64)]
    }
}
impl TryFrom<String> for ContentHash {
    type Error = IdError;
    fn try_from(s: String) -> Result<Self, IdError> {
        Self::parse(&s)
    }
}
impl From<ContentHash> for String {
    fn from(v: ContentHash) -> String {
        v.0
    }
}
impl fmt::Display for ContentHash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

macro_rules! opaque {
    ($(#[$m:meta])* $name:ident) => {
        $(#[$m])*
        #[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
        #[serde(transparent)]
        pub struct $name(String);

        impl $name {
            /// Only the storage layer constructs these; everyone else passes
            /// them around unchanged.
            pub fn from_raw(s: impl Into<String>) -> Self { Self(s.into()) }
            pub fn as_str(&self) -> &str { &self.0 }
        }
        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { f.write_str(&self.0) }
        }
    };
}

opaque!(
    /// What the storage layer needs to find a blob again. Opaque above the
    /// storage layer: never parsed, never concatenated (design doc §4.2).
    Locator
);
opaque!(
    /// Where an asset's sidecar lives. Fixed when the asset is created and
    /// never changed afterwards (design doc §4.4).
    SidecarKey
);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ulid_roundtrip() {
        assert_eq!(ulid_string(0), "00000000000000000000000000");
        assert_eq!(ulid_string(u128::MAX), "7ZZZZZZZZZZZZZZZZZZZZZZZZZ");
        for v in [0, 1, 0x0193_7C1E_0123_4567_89AB_CDEF_0123_4567, u128::MAX] {
            assert_eq!(ulid_value(&ulid_string(v)), Some(v));
        }
        assert_eq!(ulid_value("not one"), None);
        assert!(is_ulid("01JDXK3M8Q4T7W2N5R9B6C0FHZ"));
        assert!(!is_ulid("01JDXK3M8Q4T7W2N5R9B6C0FH"));
        assert!(!is_ulid("81JDXK3M8Q4T7W2N5R9B6C0FHZ"));
        assert!(!is_ulid("01jdxk3m8q4t7w2n5r9b6c0fhz"));
        assert!(AssetId::parse("01JDXK3M8Q4T7W2N5R9B6C0FHU").is_err(), "U is not Crockford");
    }

    #[test]
    fn slug_rules() {
        assert!(Slug::parse("family-2019").is_ok());
        for bad in ["", "Family", "a b", "a/b", "..", "system", "audit", &"x".repeat(33)] {
            assert!(Slug::parse(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn content_hash_rules() {
        let h = ContentHash::from_bytes(&[0xab; 32]);
        assert_eq!(h.prefix(8), "abababab");
        assert!(ContentHash::parse(h.as_str()).is_ok());
        assert!(ContentHash::parse(&"AB".repeat(32)).is_err());
        assert!(ContentHash::parse("abcd").is_err());
    }
}

//! `meta/system/accounts.json`: who may log in, and what each person may see
//! and change (design doc §27).
//!
//! The document is truth, not cache: it is rewritten whole on every change
//! and nothing else records an account. Byte rules, as for the sidecar:
//!
//! * UTF-8, two-space pretty printing, one trailing newline.
//! * Keys in the order of the struct fields below; keys this build does not
//!   know are kept and written after the known ones, sorted.
//! * A password is stored only as a PHC string of its Argon2id hash.
//! * A device token is stored only as its BLAKE3 hash. `devices` is not
//!   written while there is none, so a document without devices is byte for
//!   byte what it was before devices existed.

use crate::{AccountId, DeviceId, FormatError, LibraryId, Timestamp};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt;

pub const ACCOUNTS_VERSION: u32 = 1;

/// What an account may do to the server as a whole.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    /// Manages accounts and grants, and has every library.
    Administrator,
    /// Has the libraries granted to it.
    Member,
}

/// What an account may do in one library. Each level includes the ones
/// before it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    Reader,
    Writer,
    Owner,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Grant {
    /// The library by id, so that it survives whatever a slug may become.
    pub library_id: LibraryId,
    pub level: Level,
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Account {
    pub account_id: AccountId,
    /// What the person types to log in: lower case, unique.
    pub login: String,
    /// What is shown for the person.
    pub name: String,
    pub role: Role,
    /// A PHC string (`$argon2id$v=19$m=...,t=...,p=...$salt$hash`).
    pub password: String,
    /// A disabled account cannot log in. Accounts are never removed: journal
    /// records name them.
    pub disabled: bool,
    pub created: Timestamp,
    #[serde(default)]
    pub grants: Vec<Grant>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
}

/// Never shows the hash: accounts end up in logs and panic messages.
impl fmt::Debug for Account {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Account")
            .field("account_id", &self.account_id)
            .field("login", &self.login)
            .field("name", &self.name)
            .field("role", &self.role)
            .field("password", &"<hidden>")
            .field("disabled", &self.disabled)
            .field("created", &self.created)
            .field("grants", &self.grants)
            .finish_non_exhaustive()
    }
}

/// One device (a phone app, a program) logged in to an account. It proves
/// who it is with a token; the document holds only the token's hash.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Device {
    pub device_id: DeviceId,
    pub account_id: AccountId,
    /// What the person called it.
    pub name: String,
    /// `blake3:` and 64 lower-case hexadecimal characters: the hash of the
    /// token. Never the token.
    pub token: String,
    pub created: Timestamp,
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
}

/// Never shows the hash, as for an account.
impl fmt::Debug for Device {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Device")
            .field("device_id", &self.device_id)
            .field("account_id", &self.account_id)
            .field("name", &self.name)
            .field("token", &"<hidden>")
            .field("created", &self.created)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AccountsDoc {
    pub v: u32,
    pub accounts: Vec<Account>,
    /// Absent from the file while empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub devices: Vec<Device>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
}

impl AccountsDoc {
    /// What a data directory without the file has.
    pub fn empty() -> Self {
        Self {
            v: ACCOUNTS_VERSION,
            accounts: Vec::new(),
            devices: Vec::new(),
            extra: BTreeMap::new(),
        }
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = serde_json::to_vec_pretty(self).expect("document serialises");
        out.push(b'\n');
        out
    }

    /// Refuses a document written by a newer format: reading half of who may
    /// see what is worse than reading none of it.
    pub fn parse(bytes: &[u8]) -> Result<Self, FormatError> {
        let value: serde_json::Value = serde_json::from_slice(bytes)?;
        let found = value
            .get("v")
            .and_then(|v| v.as_u64())
            .ok_or_else(|| FormatError::Invalid("accounts.json has no version".into()))?;
        if found == 0 || found > ACCOUNTS_VERSION as u64 {
            return Err(FormatError::Version {
                what: "accounts.json",
                found,
                max: ACCOUNTS_VERSION,
            });
        }
        Ok(serde_json::from_value(value)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HASH: &str = "$argon2id$v=19$m=19456,t=2,p=1$c29tZXNhbHRzb21lc2FsdA$RdescudvJCsgt3ub+b+dWRWJTmaaJObG";

    fn account(n: u128, login: &str, name: &str, role: Role, grants: Vec<Grant>) -> Account {
        Account {
            account_id: AccountId::from_u128(n),
            login: login.into(),
            name: name.into(),
            role,
            password: HASH.into(),
            disabled: false,
            created: Timestamp::from_unix_seconds(0),
            grants,
            extra: BTreeMap::new(),
        }
    }

    fn grant(n: u128, level: Level) -> Grant {
        Grant {
            library_id: LibraryId::from_u128(n),
            level,
            extra: BTreeMap::new(),
        }
    }

    fn doc() -> AccountsDoc {
        let mut ben = account(
            2,
            "ben",
            "Ben 本",
            Role::Member,
            vec![grant(7, Level::Reader), grant(8, Level::Owner)],
        );
        ben.disabled = true;
        AccountsDoc {
            accounts: vec![account(1, "anna", "Anna", Role::Administrator, vec![]), ben],
            ..AccountsDoc::empty()
        }
    }

    /// The document exactly as it is on disk. Changing a byte of this means
    /// existing data directories no longer read back the same.
    const GOLDEN: &str = r#"{
  "v": 1,
  "accounts": [
    {
      "account_id": "00000000000000000000000001",
      "login": "anna",
      "name": "Anna",
      "role": "administrator",
      "password": "$argon2id$v=19$m=19456,t=2,p=1$c29tZXNhbHRzb21lc2FsdA$RdescudvJCsgt3ub+b+dWRWJTmaaJObG",
      "disabled": false,
      "created": "1970-01-01T00:00:00Z",
      "grants": []
    },
    {
      "account_id": "00000000000000000000000002",
      "login": "ben",
      "name": "Ben 本",
      "role": "member",
      "password": "$argon2id$v=19$m=19456,t=2,p=1$c29tZXNhbHRzb21lc2FsdA$RdescudvJCsgt3ub+b+dWRWJTmaaJObG",
      "disabled": true,
      "created": "1970-01-01T00:00:00Z",
      "grants": [
        {
          "library_id": "00000000000000000000000007",
          "level": "reader"
        },
        {
          "library_id": "00000000000000000000000008",
          "level": "owner"
        }
      ]
    }
  ]
}
"#;

    #[test]
    fn the_document_is_written_byte_for_byte_as_pinned_and_reads_back() {
        assert_eq!(String::from_utf8(doc().to_bytes()).unwrap(), GOLDEN);
        assert_eq!(AccountsDoc::parse(GOLDEN.as_bytes()).unwrap(), doc());
    }

    #[test]
    fn an_empty_document_is_two_keys() {
        assert_eq!(
            String::from_utf8(AccountsDoc::empty().to_bytes()).unwrap(),
            "{\n  \"v\": 1,\n  \"accounts\": []\n}\n"
        );
    }

    #[test]
    fn keys_this_build_does_not_know_are_kept_at_every_level_and_written_after_the_known_ones() {
        let newer = GOLDEN
            .replace("  \"v\": 1,", "  \"zeta\": [1],\n  \"v\": 1,")
            .replace(
                "      \"login\": \"anna\",",
                "      \"avatar\": \"a.png\",\n      \"login\": \"anna\",",
            )
            .replace(
                "          \"level\": \"reader\"",
                "          \"until\": \"2027-01-01\",\n          \"level\": \"reader\"",
            );
        let parsed = AccountsDoc::parse(newer.as_bytes()).unwrap();
        assert_eq!(parsed.extra["zeta"], serde_json::json!([1]));
        assert_eq!(parsed.accounts[0].extra["avatar"], "a.png");
        assert_eq!(parsed.accounts[1].grants[0].extra["until"], "2027-01-01");

        let written = String::from_utf8(parsed.to_bytes()).unwrap();
        let after = |text: &str, earlier: &str, later: &str| text.find(earlier).unwrap() < text.find(later).unwrap();
        assert!(after(&written, "\"accounts\": [", "\"zeta\""), "{written}");
        assert!(after(&written, "\"grants\": []", "\"avatar\""), "{written}");
        assert!(after(&written, "\"level\": \"reader\"", "\"until\""), "{written}");
        // And a second round trip changes nothing.
        assert_eq!(AccountsDoc::parse(written.as_bytes()).unwrap().to_bytes(), written.as_bytes());
    }

    #[test]
    fn a_document_from_a_newer_version_is_refused_not_half_read() {
        for v in ["0", "2", "99"] {
            let other = GOLDEN.replace("\"v\": 1", &format!("\"v\": {v}"));
            assert!(
                matches!(AccountsDoc::parse(other.as_bytes()), Err(FormatError::Version { .. })),
                "v {v}"
            );
        }
        let none = GOLDEN.replace("  \"v\": 1,\n", "");
        assert!(AccountsDoc::parse(none.as_bytes()).is_err());
    }

    #[test]
    fn a_cut_off_document_does_not_parse() {
        for cut in [0, 1, GOLDEN.len() / 2, GOLDEN.len() - 3] {
            assert!(AccountsDoc::parse(&GOLDEN.as_bytes()[..cut]).is_err(), "cut at {cut}");
        }
    }

    #[test]
    fn a_role_or_level_this_build_does_not_know_is_refused() {
        for (from, to) in [("\"member\"", "\"guest\""), ("\"owner\"", "\"god\"")] {
            assert!(AccountsDoc::parse(GOLDEN.replace(from, to).as_bytes()).is_err(), "{to}");
        }
    }

    #[test]
    fn each_level_includes_the_ones_before_it() {
        assert!(Level::Reader < Level::Writer && Level::Writer < Level::Owner);
    }

    const TOKEN_HASH: &str = "blake3:af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262";

    fn device(n: u128, account: u128, name: &str) -> Device {
        Device {
            device_id: DeviceId::from_u128(n),
            account_id: AccountId::from_u128(account),
            name: name.into(),
            token: TOKEN_HASH.into(),
            created: Timestamp::from_unix_seconds(86_400),
            extra: BTreeMap::new(),
        }
    }

    fn doc_with_devices() -> AccountsDoc {
        AccountsDoc {
            devices: vec![device(21, 1, "Anna's iPhone"), device(22, 2, "本的手机")],
            ..doc()
        }
    }

    /// What two devices add to the document: after `accounts`, before any
    /// unknown key. Changing a byte of this means existing data directories
    /// no longer read back the same.
    const GOLDEN_DEVICES: &str = r#"  ],
  "devices": [
    {
      "device_id": "0000000000000000000000000N",
      "account_id": "00000000000000000000000001",
      "name": "Anna's iPhone",
      "token": "blake3:af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262",
      "created": "1970-01-02T00:00:00Z"
    },
    {
      "device_id": "0000000000000000000000000P",
      "account_id": "00000000000000000000000002",
      "name": "本的手机",
      "token": "blake3:af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262",
      "created": "1970-01-02T00:00:00Z"
    }
  ]
}
"#;

    fn golden_with_devices() -> String {
        let accounts = GOLDEN
            .strip_suffix("  ]\n}\n")
            .expect("the golden document ends its accounts");
        format!("{accounts}{GOLDEN_DEVICES}")
    }

    #[test]
    fn a_document_with_devices_is_written_byte_for_byte_as_pinned_and_reads_back() {
        let golden = golden_with_devices();
        assert_eq!(String::from_utf8(doc_with_devices().to_bytes()).unwrap(), golden);
        assert_eq!(AccountsDoc::parse(golden.as_bytes()).unwrap(), doc_with_devices());
    }

    #[test]
    fn a_document_without_devices_is_written_exactly_as_before_devices_existed() {
        let parsed = AccountsDoc::parse(GOLDEN.as_bytes()).unwrap();
        assert!(parsed.devices.is_empty());
        let written = String::from_utf8(parsed.to_bytes()).unwrap();
        assert_eq!(written, GOLDEN);
        assert!(!written.contains("devices"));
        // The last device going away takes the key with it.
        let mut emptied = doc_with_devices();
        emptied.devices.clear();
        assert_eq!(String::from_utf8(emptied.to_bytes()).unwrap(), GOLDEN);
    }

    #[test]
    fn a_device_keeps_the_keys_this_build_does_not_know() {
        let newer = golden_with_devices().replace(
            "      \"name\": \"Anna's iPhone\",",
            "      \"platform\": \"ios\",\n      \"name\": \"Anna's iPhone\",",
        );
        let parsed = AccountsDoc::parse(newer.as_bytes()).unwrap();
        assert_eq!(parsed.devices[0].extra["platform"], "ios");
        let written = String::from_utf8(parsed.to_bytes()).unwrap();
        assert!(
            written.find("\"created\": \"1970-01-02T00:00:00Z\"").unwrap() < written.find("\"platform\"").unwrap(),
            "{written}"
        );
        assert_eq!(AccountsDoc::parse(written.as_bytes()).unwrap().to_bytes(), written.as_bytes());
    }

    #[test]
    fn printing_a_device_for_debugging_does_not_show_its_hash() {
        let text = format!("{:?}", doc_with_devices());
        assert!(!text.contains("blake3") && !text.contains("af1349b9"), "{text}");
        assert!(text.contains("Anna's iPhone"), "{text}");
    }

    #[test]
    fn printing_an_account_for_debugging_does_not_show_its_hash() {
        let text = format!("{:?}", doc());
        assert!(!text.contains("argon2") && text.contains("<hidden>"), "{text}");
    }
}

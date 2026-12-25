//! `meta/system/accounts.json`: who may log in, and what each person may see
//! and change (design doc §27).
//!
//! The document is truth, not cache: it is rewritten whole on every change
//! and nothing else records an account. Byte rules, as for the sidecar:
//!
//! * UTF-8, two-space pretty printing, one trailing newline.
//! * Keys in the order of the struct fields below; keys this build does not
//!   know are kept and written after the known ones, sorted.
//! * A password is stored only as a PHC string of its Argon2id hash. In its
//!   place an account that never had one has the word `unset`, and a removed
//!   one `removed`: neither is a hash, so no build lets anybody in with it.
//! * A device token is stored only as its BLAKE3 hash. `devices` is not
//!   written while there is none, so a document without devices is byte for
//!   byte what it was before devices existed.
//! * A device's `by`, after `created`, says it was added without the password
//!   and is left out otherwise, so a document whose devices all logged in with
//!   the password is byte for byte what it was before `by` existed.
//! * The keys added by `family-and-friends` (an account's `ends`,
//!   `invitation`, `left`, `removed`, `seen_shared`; the top-level `groups`)
//!   are left out while empty, and an account's come after `grants` in
//!   alphabetical order: a build that does not know them keeps them as
//!   unknown keys, written sorted after the known ones, so it writes such a
//!   document back unchanged.

use crate::{AccountId, DeviceId, FormatError, GroupId, LibraryId, LinkId, Timestamp};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt;

pub const ACCOUNTS_VERSION: u32 = 1;

/// [`Device::by`] of a device that logged in with a one-time code.
pub const DEVICE_BY_CODE: &str = "code";

/// What stands in `password` until the account's first password is set. Setting one replaces it for
/// good, whatever build does it, so it says that the account never had a password.
pub const PASSWORD_UNSET: &str = "unset";

/// What stands in `password` while the account is tied to an id at a sign-in service (`outside_id`):
/// no hash, so nobody logs in with a password, and not [`PASSWORD_UNSET`], so that a build that does
/// not know the key takes it for an account that has or had a password, and makes no first link.
pub const PASSWORD_OUTSIDE: &str = "outside";

/// How the person behind an account proves who they are: `password` and `outside_id` read together,
/// here and nowhere else.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Proof<'a> {
    /// With a password; the PHC string of its hash.
    Password(&'a str),
    /// Not yet: the account never had a password.
    Unset,
    /// With the answer of the sign-in service about this id.
    Outside(&'a str),
    /// Not at all: a removed account, or a word this build does not know.
    Nothing,
}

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
    /// When the grant was first given (family-and-friends): what is shared with a person is
    /// marked new from it. Left out while absent; grants from before have none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since: Option<Timestamp>,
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
    /// A PHC string (`$argon2id$v=19$m=...,t=...,p=...$salt$hash`), or a word that is none:
    /// [`PASSWORD_UNSET`], [`PASSWORD_OUTSIDE`], or `removed`. Read it through [`Account::proof`].
    pub password: String,
    /// A disabled account cannot log in. Accounts are never deleted: journal
    /// records name them. A removed one (`removed`) is disabled too.
    pub disabled: bool,
    pub created: Timestamp,
    #[serde(default)]
    pub grants: Vec<Grant>,
    /// From this time on the account behaves as a disabled one. Absent: no end.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ends: Option<Timestamp>,
    /// The invitation the account was made with: it counts as used whatever
    /// `links.json` says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub invitation: Option<LinkId>,
    /// Libraries the account left while a group still grants them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub left: Vec<LibraryId>,
    /// Who the person is at the sign-in service, as the service names them. It counts only beside
    /// [`PASSWORD_OUTSIDE`]: a build that does not know the key keeps it when it sets a password, and
    /// then the password is what holds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outside_id: Option<String>,
    /// Removed: only `account_id`, `name` and `created` still mean anything.
    /// Always together with `disabled: true`, so that a build that does not
    /// know the key sees a disabled account.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub removed: bool,
    /// When the account last said it had looked at what is shared with it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seen_shared: Option<Timestamp>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
}

impl Account {
    pub fn proof(&self) -> Proof<'_> {
        match (self.password.as_str(), &self.outside_id) {
            (hash, _) if hash.starts_with('$') => Proof::Password(hash),
            (PASSWORD_UNSET, _) => Proof::Unset,
            (PASSWORD_OUTSIDE, Some(id)) if !self.removed => Proof::Outside(id),
            _ => Proof::Nothing,
        }
    }

    /// Whether the account is tied to an id at the sign-in service.
    pub fn is_outside(&self) -> bool {
        matches!(self.proof(), Proof::Outside(_))
    }
}

/// Never shows the hash, nor the id at a sign-in service: accounts end up in logs and panic messages.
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
            .field("ends", &self.ends)
            .field("invitation", &self.invitation)
            .field("left", &self.left)
            .field("outside_id", &self.outside_id.as_ref().map(|_| "<hidden>"))
            .field("removed", &self.removed)
            .field("seen_shared", &self.seen_shared)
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
    /// How the device was added when not with the password; this build writes only
    /// [`DEVICE_BY_CODE`]. With any value here, one this build does not know included, the
    /// device needs the account's current password to set a new one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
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
            .field("by", &self.by)
            .finish_non_exhaustive()
    }
}

/// A named set of accounts. What it is granted is its own, apart from every
/// account's grants: a build that does not read `groups` gives nothing
/// through a group.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Group {
    /// Never used again for another group.
    pub group_id: GroupId,
    pub name: String,
    #[serde(default)]
    pub members: Vec<AccountId>,
    #[serde(default)]
    pub grants: Vec<Grant>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AccountsDoc {
    pub v: u32,
    pub accounts: Vec<Account>,
    /// Absent from the file while empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub devices: Vec<Device>,
    /// Absent from the file while empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub groups: Vec<Group>,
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
            groups: Vec::new(),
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
            ends: None,
            invitation: None,
            left: Vec::new(),
            outside_id: None,
            removed: false,
            seen_shared: None,
            extra: BTreeMap::new(),
        }
    }

    fn grant(n: u128, level: Level) -> Grant {
        Grant {
            library_id: LibraryId::from_u128(n),
            level,
            since: None,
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
            by: None,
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

    /// What a device added by a code looks like, after one that logged in with the password.
    /// Changing a byte of this means existing data directories no longer read back the same.
    const GOLDEN_DEVICE_BY_CODE: &str = r#"  ],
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
      "created": "1970-01-02T00:00:00Z",
      "by": "code"
    }
  ]
}
"#;

    fn golden_with_a_device_by_code() -> String {
        let accounts = GOLDEN
            .strip_suffix("  ]\n}\n")
            .expect("the golden document ends its accounts");
        format!("{accounts}{GOLDEN_DEVICE_BY_CODE}")
    }

    #[test]
    fn a_device_added_by_a_code_is_written_byte_for_byte_as_pinned_and_reads_back() {
        let mut doc = doc_with_devices();
        doc.devices[1].by = Some(DEVICE_BY_CODE.into());
        let golden = golden_with_a_device_by_code();
        assert_eq!(String::from_utf8(doc.to_bytes()).unwrap(), golden);
        assert_eq!(AccountsDoc::parse(golden.as_bytes()).unwrap(), doc);
    }

    #[test]
    fn a_way_of_adding_a_device_this_build_does_not_know_survives_a_rewrite() {
        let newer = golden_with_a_device_by_code().replace("\"by\": \"code\"", "\"by\": \"passkey\"");
        let parsed = AccountsDoc::parse(newer.as_bytes()).unwrap();
        assert_eq!(parsed.devices[1].by.as_deref(), Some("passkey"));
        assert_eq!(String::from_utf8(parsed.to_bytes()).unwrap(), newer);
    }

    #[test]
    fn printing_a_device_for_debugging_does_not_show_its_hash() {
        let text = format!("{:?}", doc_with_devices());
        assert!(!text.contains("blake3") && !text.contains("af1349b9"), "{text}");
        assert!(text.contains("Anna's iPhone"), "{text}");
    }

    /// An account without a password yet, as `account create --no-password` writes it.
    const GOLDEN_UNSET: &str = r#"{
  "v": 1,
  "accounts": [
    {
      "account_id": "00000000000000000000000001",
      "login": "anna",
      "name": "Anna",
      "role": "administrator",
      "password": "unset",
      "disabled": false,
      "created": "1970-01-01T00:00:00Z",
      "grants": []
    }
  ]
}
"#;

    #[test]
    fn an_account_without_a_password_yet_is_written_byte_for_byte_as_pinned_and_reads_back() {
        let mut doc = AccountsDoc::empty();
        let mut anna = account(1, "anna", "Anna", Role::Administrator, vec![]);
        anna.password = PASSWORD_UNSET.into();
        doc.accounts.push(anna);
        assert_eq!(String::from_utf8(doc.to_bytes()).unwrap(), GOLDEN_UNSET);
        assert!(AccountsDoc::parse(GOLDEN_UNSET.as_bytes()).unwrap() == doc);
    }

    /// An account tied to an id at a sign-in service: the word, and the key between `left` and
    /// `removed`. Changing a byte of this means existing data directories no longer read back the same.
    const GOLDEN_OUTSIDE: &str = r#"{
  "v": 1,
  "accounts": [
    {
      "account_id": "00000000000000000000000001",
      "login": "anna",
      "name": "Anna",
      "role": "administrator",
      "password": "outside",
      "disabled": false,
      "created": "1970-01-01T00:00:00Z",
      "grants": [],
      "left": [
        "00000000000000000000000009"
      ],
      "outside_id": "user-0001",
      "seen_shared": "2026-09-21T14:13:20Z"
    }
  ]
}
"#;

    fn tied() -> Account {
        let mut anna = account(1, "anna", "Anna", Role::Administrator, vec![]);
        anna.password = PASSWORD_OUTSIDE.into();
        anna.outside_id = Some("user-0001".into());
        anna
    }

    #[test]
    fn an_account_tied_to_an_outside_id_is_written_byte_for_byte_as_pinned_and_reads_back() {
        let mut doc = AccountsDoc::empty();
        let mut anna = tied();
        anna.left = vec![LibraryId::from_u128(9)];
        anna.seen_shared = Some(Timestamp::from_unix_seconds(1_790_000_000));
        doc.accounts.push(anna);
        assert_eq!(String::from_utf8(doc.to_bytes()).unwrap(), GOLDEN_OUTSIDE);
        assert!(AccountsDoc::parse(GOLDEN_OUTSIDE.as_bytes()).unwrap() == doc);
    }

    #[test]
    fn an_outside_id_counts_only_beside_its_own_word() {
        let mut anna = tied();
        assert!(anna.proof() == Proof::Outside("user-0001"));
        // What a build that does not know the key leaves behind once it has set a password.
        anna.password = "$argon2id$v=19$m=64,t=1,p=1$b3RoZXI$b3RoZXJoYXNo".into();
        assert!(anna.proof() == Proof::Password("$argon2id$v=19$m=64,t=1,p=1$b3RoZXI$b3RoZXJoYXNo"));
        for (word, proof) in [
            (PASSWORD_UNSET, Proof::Unset),
            ("removed", Proof::Nothing),
            ("a word of later", Proof::Nothing),
            ("", Proof::Nothing),
        ] {
            anna.password = word.into();
            assert!(anna.proof() == proof, "{word}");
        }
        let mut anna = tied();
        anna.removed = true;
        assert!(anna.proof() == Proof::Nothing);
        let mut anna = tied();
        anna.outside_id = None;
        assert!(anna.proof() == Proof::Nothing);
    }

    #[test]
    fn the_debug_text_of_an_account_has_no_outside_id() {
        let shown = format!("{:?}", tied());
        assert!(!shown.contains("user-0001"), "{shown}");
        assert!(shown.contains("outside_id: Some(\"<hidden>\")"), "{shown}");
    }

    fn doc_with_family() -> AccountsDoc {
        let mut d = doc_with_devices();
        let ben = &mut d.accounts[1];
        ben.ends = Some(Timestamp::from_unix_seconds(1_800_000_000));
        ben.invitation = Some(LinkId::from_u128(31));
        ben.left = vec![LibraryId::from_u128(9)];
        ben.seen_shared = Some(Timestamp::from_unix_seconds(1_790_000_000));
        let mut gone = account(3, "gone-00000000000000000000000003", "Cleo", Role::Member, vec![]);
        gone.password = "removed".into();
        gone.disabled = true;
        gone.removed = true;
        d.accounts.push(gone);
        d.groups = vec![Group {
            group_id: GroupId::from_u128(41),
            name: "Family".into(),
            members: vec![AccountId::from_u128(1), AccountId::from_u128(2)],
            grants: vec![grant(9, Level::Reader)],
            extra: BTreeMap::new(),
        }];
        d
    }

    /// Every key `family-and-friends` added, in the order pinned here: an
    /// account's after `grants`, alphabetical; `groups` after `devices`.
    /// Changing a byte of this means existing data directories no longer read
    /// back the same.
    const GOLDEN_FAMILY: &str = r#"{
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
      ],
      "ends": "2027-01-15T08:00:00Z",
      "invitation": "0000000000000000000000000Z",
      "left": [
        "00000000000000000000000009"
      ],
      "seen_shared": "2026-09-21T14:13:20Z"
    },
    {
      "account_id": "00000000000000000000000003",
      "login": "gone-00000000000000000000000003",
      "name": "Cleo",
      "role": "member",
      "password": "removed",
      "disabled": true,
      "created": "1970-01-01T00:00:00Z",
      "grants": [],
      "removed": true
    }
  ],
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
  ],
  "groups": [
    {
      "group_id": "00000000000000000000000019",
      "name": "Family",
      "members": [
        "00000000000000000000000001",
        "00000000000000000000000002"
      ],
      "grants": [
        {
          "library_id": "00000000000000000000000009",
          "level": "reader"
        }
      ]
    }
  ]
}
"#;

    #[test]
    fn a_document_with_every_family_key_is_written_byte_for_byte_as_pinned_and_reads_back() {
        assert_eq!(String::from_utf8(doc_with_family().to_bytes()).unwrap(), GOLDEN_FAMILY);
        assert_eq!(AccountsDoc::parse(GOLDEN_FAMILY.as_bytes()).unwrap(), doc_with_family());
    }

    /// The account document's structs as they were before `family-and-friends`,
    /// copied: what an older build reads with.
    mod before {
        use super::super::{Device, Grant, Role};
        use crate::{AccountId, Timestamp};
        use serde::{Deserialize, Serialize};
        use std::collections::BTreeMap;

        #[derive(Serialize, Deserialize)]
        pub struct Account {
            pub account_id: AccountId,
            pub login: String,
            pub name: String,
            pub role: Role,
            pub password: String,
            pub disabled: bool,
            pub created: Timestamp,
            #[serde(default)]
            pub grants: Vec<Grant>,
            #[serde(flatten)]
            pub extra: BTreeMap<String, serde_json::Value>,
        }

        #[derive(Serialize, Deserialize)]
        pub struct AccountsDoc {
            pub v: u32,
            pub accounts: Vec<Account>,
            #[serde(default, skip_serializing_if = "Vec::is_empty")]
            pub devices: Vec<Device>,
            #[serde(flatten)]
            pub extra: BTreeMap<String, serde_json::Value>,
        }
    }

    /// An older build keeps every new key. The accounts come back byte for
    /// byte; `groups`, an unknown object to it, comes back with each object's
    /// keys sorted (its JSON maps keep no order), which reads as the same
    /// document, and this build writes it back in its own order.
    #[test]
    fn a_build_from_before_the_family_keys_keeps_them_and_their_meaning() {
        let old: before::AccountsDoc = serde_json::from_str(GOLDEN_FAMILY).unwrap();
        let mut written = serde_json::to_vec_pretty(&old).unwrap();
        written.push(b'\n');
        let written = String::from_utf8(written).unwrap();
        let accounts_part = |text: &str| text[..text.find("  \"groups\"").unwrap()].to_owned();
        assert_eq!(accounts_part(&written), accounts_part(GOLDEN_FAMILY));
        let read_back = AccountsDoc::parse(written.as_bytes()).unwrap();
        assert_eq!(read_back, doc_with_family());
        assert_eq!(String::from_utf8(read_back.to_bytes()).unwrap(), GOLDEN_FAMILY);
    }

    #[test]
    fn a_build_from_before_removal_reads_a_removed_account_as_a_disabled_one_whose_password_is_no_hash() {
        let old: before::AccountsDoc = serde_json::from_str(GOLDEN_FAMILY).unwrap();
        let cleo = &old.accounts[2];
        assert!(cleo.disabled, "an older build lets no one log in to it");
        assert!(cleo.grants.is_empty());
        assert!(!cleo.password.starts_with("$argon2id$"), "never verifies as a password");
        assert_eq!(cleo.extra["removed"], true);
        // No group key gives anything to an older build: it is an unknown top-level key.
        assert!(old.extra.contains_key("groups"));
    }

    #[test]
    fn a_document_without_the_family_keys_is_written_exactly_as_before() {
        for golden in [GOLDEN.to_owned(), golden_with_devices()] {
            let parsed = AccountsDoc::parse(golden.as_bytes()).unwrap();
            assert!(parsed.groups.is_empty());
            assert_eq!(String::from_utf8(parsed.to_bytes()).unwrap(), golden);
        }
    }

    /// A grant's `since` comes after its level and is left out while absent.
    #[test]
    fn a_grants_since_is_written_after_its_level_as_pinned_and_left_out_while_absent() {
        let mut given = grant(1, Level::Reader);
        let without = serde_json::to_string(&given).unwrap();
        assert_eq!(without, r#"{"library_id":"00000000000000000000000001","level":"reader"}"#);
        given.since = Some(Timestamp::parse("2026-12-14T10:00:00Z").unwrap());
        let with = serde_json::to_string(&given).unwrap();
        assert_eq!(
            with,
            r#"{"library_id":"00000000000000000000000001","level":"reader","since":"2026-12-14T10:00:00Z"}"#
        );
        assert_eq!(serde_json::from_str::<Grant>(&with).unwrap(), given);
        assert_eq!(serde_json::from_str::<Grant>(&without).unwrap().since, None);
    }

    #[test]
    fn a_group_keeps_the_keys_this_build_does_not_know() {
        let newer = GOLDEN_FAMILY.replace(
            "      \"name\": \"Family\",",
            "      \"colour\": \"green\",\n      \"name\": \"Family\",",
        );
        let parsed = AccountsDoc::parse(newer.as_bytes()).unwrap();
        assert_eq!(parsed.groups[0].extra["colour"], "green");
        let written = parsed.to_bytes();
        assert_eq!(AccountsDoc::parse(&written).unwrap().to_bytes(), written);
    }

    #[test]
    fn printing_an_account_for_debugging_does_not_show_its_hash() {
        let text = format!("{:?}", doc());
        assert!(!text.contains("argon2") && text.contains("<hidden>"), "{text}");
    }
}

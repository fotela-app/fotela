//! Who may use this data directory: the account document under `meta/system/`,
//! the rules for changing it, and password hashing (design doc §27).
//!
//! Every reader and writer of the document goes through this module. A rule
//! a change breaks is a [`Refusal`] inside `Ok`, never an `Err`: an `Err` from
//! a closure given to `Writer::run` stops the server's writer for good.
//!
//! A device is how a phone app stays logged in: the document keeps the hash of
//! a token the app holds, and drops an account's devices when its password is
//! set or it is disabled.
//!
//! An account tied to an id at a sign-in service has no password, and only the
//! command line ties it or gives it one ([`Refusal::Outside`]).

use crate::{Error, Instance, Result, Tuning};
use argon2::{Algorithm, Argon2, Params, PasswordHasher, PasswordVerifier, Version};
use fotela_protocol::accounts::{PASSWORD_OUTSIDE, PASSWORD_UNSET, Proof};
use fotela_protocol::{
    Account, AccountId, AccountsDoc, Device, DeviceId, Grant, GroupId, Level, LibraryDoc, LibraryId, LinkId, Role, Timestamp,
};
use fotela_store::DocScope;
use std::collections::BTreeMap;

/// What an invitation gives the account it makes: grants, groups, end, and the invitation.
type Invited = (Vec<Grant>, Vec<GroupId>, Option<Timestamp>, LinkId);

/// The document's name, given to `put_doc` / `get_doc` with `DocScope::System`.
pub const ACCOUNTS_DOC: &str = "accounts.json";
/// How messages and `verify` name it for a person. Never used to open anything.
pub const ACCOUNTS_SHOWN: &str = "meta/system/accounts.json";

/// What every stored password hash starts with.
const ARGON2ID_PREFIX: &str = "$argon2id$";

/// Why a change was not made. Never an `Err`: an `Err` from a closure given to `Writer::run` stops the server's writer for good.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    BadLogin,
    BadName,
    BadPassword,
    LoginTaken,
    NoSuchAccount,
    NoSuchLibrary(String),
    LastAdministrator,
    FirstMustBeAdministrator,
    AccountsExist,
    BadDeviceName,
    TooManyDevices,
    NoSuchDevice,
    /// The password a device was added with is no longer the account's, or
    /// the account is gone or disabled: said as a wrong password is.
    NotVerified,
    /// A removed account cannot be changed.
    Removed,
    /// An administrator asked to remove their own account.
    RemoveSelf,
    /// The account is the only owner of this library (slug) and no new owner was named.
    NeedsNewOwner(String),
    /// A named new owner is the removed account itself, does not exist, or cannot be used now.
    BadNewOwner,
    /// The account signs in with the service it is tied to; nothing but the command line gives it a password.
    Outside,
    /// Said without the id, which goes into no message.
    BadOutsideId,
    OutsideIdTaken,
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Refusal::BadLogin => f.write_str("a login name is 1 to 32 of a-z 0-9 . _ -"),
            Refusal::BadName => {
                f.write_str("a name is 1 to 64 characters, none of them a control character, and not only spaces")
            }
            Refusal::BadPassword => f.write_str("a password is 8 to 256 bytes"),
            Refusal::LoginTaken => f.write_str("that login name is taken"),
            Refusal::NoSuchAccount => f.write_str("there is no such account"),
            Refusal::NoSuchLibrary(slug) => write!(f, "no library \"{slug}\""),
            Refusal::LastAdministrator => {
                f.write_str("the last administrator cannot be disabled, made a member, given an end or removed")
            }
            Refusal::FirstMustBeAdministrator => f.write_str("the first account must be an administrator"),
            Refusal::AccountsExist => f.write_str("an account already exists"),
            Refusal::BadDeviceName => {
                f.write_str("a device name is 1 to 64 characters, none of them a control character, and not only spaces")
            }
            Refusal::TooManyDevices => f.write_str("this account already has 50 devices; revoke one first"),
            Refusal::NoSuchDevice => f.write_str("there is no such device"),
            Refusal::NotVerified => f.write_str("wrong login name or password"),
            Refusal::Removed => f.write_str("a removed account cannot be changed"),
            Refusal::RemoveSelf => f.write_str("an administrator cannot remove their own account"),
            Refusal::NeedsNewOwner(slug) => {
                write!(f, "name a new owner for library \"{slug}\": this account is its only owner")
            }
            Refusal::BadNewOwner => f.write_str("the new owner must be another account that is enabled"),
            Refusal::Outside => f.write_str(
                "this account signs in with the sign-in service it is tied to: it has no password, and is given none here",
            ),
            Refusal::BadOutsideId => f.write_str("an outside id is 1 to 255 visible ASCII characters, without spaces"),
            Refusal::OutsideIdTaken => f.write_str("another account is tied to that outside id"),
        }
    }
}

/// What one password hash costs.
#[derive(Debug, Clone, Copy)]
pub struct PasswordCost {
    pub memory_kib: u32,
    pub passes: u32,
}

impl From<&Tuning> for PasswordCost {
    fn from(tuning: &Tuning) -> Self {
        Self {
            memory_kib: tuning.password_memory_kib,
            passes: tuning.password_passes,
        }
    }
}

/// Returns the ASCII-lower-cased login: 1 to 32 characters of a-z 0-9 . _ -
/// after lower-casing.
pub fn check_login(login: &str) -> std::result::Result<String, Refusal> {
    let lower = login.to_ascii_lowercase();
    let allowed = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '_' | '-');
    if (1..=32).contains(&lower.chars().count()) && lower.chars().all(allowed) {
        Ok(lower)
    } else {
        Err(Refusal::BadLogin)
    }
}

/// 1 to 64 characters, none of them a control character, not only whitespace.
pub fn check_name(name: &str) -> std::result::Result<(), Refusal> {
    let fine =
        (1..=64).contains(&name.chars().count()) && !name.chars().any(char::is_control) && !name.chars().all(char::is_whitespace);
    if fine { Ok(()) } else { Err(Refusal::BadName) }
}

/// 8 to 256 bytes.
pub fn check_password(password: &str) -> std::result::Result<(), Refusal> {
    if (8..=256).contains(&password.len()) {
        Ok(())
    } else {
        Err(Refusal::BadPassword)
    }
}

/// 1 to 255 visible ASCII characters: what OpenID Connect lets a service name a person with, less the
/// space, which nobody sees at an end.
pub fn check_outside_id(id: &str) -> std::result::Result<(), Refusal> {
    if (1..=255).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_graphic()) {
        Ok(())
    } else {
        Err(Refusal::BadOutsideId)
    }
}

/// What a session, an approval or a new device remembers of how its account proved itself, so that
/// it ends when that changes: another password, another outside id, tying and untying. For a
/// password it is the hash of the stored one, as sessions kept by older builds have it.
pub fn proof_key(account: &Account) -> [u8; 32] {
    match account.proof() {
        Proof::Outside(id) => blake3::derive_key("fotela accounts outside_id v1", id.as_bytes()),
        Proof::Password(_) | Proof::Unset | Proof::Nothing => *blake3::hash(account.password.as_bytes()).as_bytes(),
    }
}

/// The most memory a hash may ask for, in KiB (256 MiB; the default is 19 MiB).
/// The costs of a stored hash come from the document, which a person can edit:
/// above these a hash is refused rather than computed.
const MAX_MEMORY_KIB: u32 = 262_144;
/// The most passes a hash may ask for (the default is 2).
const MAX_PASSES: u32 = 8;
/// The most lanes a hash may ask for (fotela makes 1).
const MAX_LANES: u32 = 8;

fn within_ceiling(memory_kib: u32, passes: u32, lanes: u32) -> bool {
    memory_kib <= MAX_MEMORY_KIB && passes <= MAX_PASSES && lanes <= MAX_LANES
}

/// A PHC string of the Argon2id hash of `password`, with a fresh 16-byte salt.
/// Costs above what [`verify_password`] accepts are an error, so that no hash
/// is made that could never verify.
pub fn hash_password(password: &str, cost: PasswordCost) -> Result<String> {
    if !within_ceiling(cost.memory_kib, cost.passes, 1) {
        return Err(Error::Environment(format!(
            "the password hash costs are too high: at most {MAX_MEMORY_KIB} KiB and {MAX_PASSES} passes"
        )));
    }
    let params = Params::new(cost.memory_kib, cost.passes, 1, Some(32))
        .map_err(|e| Error::Environment(format!("the password hash costs are not usable: {e}")))?;
    let mut salt = [0u8; 16];
    getrandom::fill(&mut salt).map_err(|e| Error::Environment(format!("no random salt for a password hash: {e}")))?;
    let hash = Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
        .hash_password_with_salt(password.as_bytes(), &salt)
        .map_err(|e| Error::Environment(format!("a password could not be hashed: {e}")))?;
    Ok(hash.to_string())
}

/// Whether `password` is the one `phc` was made from. False as well for a
/// string that is not a usable Argon2id hash. The costs are read from `phc`;
/// the comparison is the crate's own, in constant time. Costs above the
/// ceiling are refused without hashing.
pub fn verify_password(password: &str, phc: &str) -> bool {
    let Some(hash) = usable_hash(phc) else {
        return false;
    };
    Argon2::default().verify_password(password.as_bytes(), &hash).is_ok()
}

/// `phc` parsed, when it is an Argon2id hash whose costs are within the
/// ceiling. Allocates nothing for the hash itself.
fn usable_hash(phc: &str) -> Option<argon2::PasswordHash> {
    if !phc.starts_with(ARGON2ID_PREFIX) {
        return None;
    }
    let hash = argon2::PasswordHash::new(phc).ok()?;
    let params = Params::try_from(&hash).ok()?;
    within_ceiling(params.m_cost(), params.t_cost(), params.p_cost()).then_some(hash)
}

/// An account to add. The password is already hashed: hashing takes tens of
/// milliseconds and must not run on the server's writer thread.
pub struct NewAccount {
    pub login: String,
    pub name: String,
    pub role: Role,
    pub password_hash: String,
}

/// What to change in one account; `None` leaves a field as it is.
#[derive(Default)]
pub struct AccountChange {
    pub name: Option<String>,
    pub role: Option<Role>,
    pub disabled: Option<bool>,
    pub password_hash: Option<String>,
    /// Library slug and level; replaces the whole list.
    pub grants: Option<Vec<(String, Level)>>,
    /// `Some(None)` takes the end away.
    pub ends: Option<Option<Timestamp>>,
    /// When the change drops the account's devices, the one device that stays: the one asking.
    pub keep_device: Option<fotela_protocol::DeviceId>,
    /// Let `password_hash` untie the account from its outside id; without it such an account takes
    /// no password. The command line alone sets it.
    pub untie: bool,
}

/// Never shows the hash, only whether there is one.
impl std::fmt::Debug for AccountChange {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AccountChange")
            .field("name", &self.name)
            .field("role", &self.role)
            .field("disabled", &self.disabled)
            .field("password_hash", &self.password_hash.as_ref().map(|_| "<hidden>"))
            .field("grants", &self.grants)
            .field("ends", &self.ends)
            .field("keep_device", &self.keep_device)
            .field("untie", &self.untie)
            .finish()
    }
}

/// What is shown of an account: never the hash.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct AccountView {
    pub account_id: String,
    pub login: String,
    pub name: String,
    pub role: Role,
    pub disabled: bool,
    pub removed: bool,
    /// Nobody can log in to it until a first password is set.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub no_password: bool,
    /// Tied to an id at the sign-in service, which is never shown.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub outside: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ends: Option<Timestamp>,
    pub created: Timestamp,
    pub grants: Vec<GrantView>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct GrantView {
    /// The library's slug.
    pub library: String,
    pub level: Level,
}

/// The accounts as shown, in document order. A grant on a library id no
/// library has is left out.
pub fn views(doc: &AccountsDoc, libraries: &[LibraryDoc]) -> Vec<AccountView> {
    doc.accounts
        .iter()
        .map(|account| AccountView {
            account_id: account.account_id.to_string(),
            login: account.login.clone(),
            name: account.name.clone(),
            role: account.role,
            disabled: account.disabled,
            removed: account.removed,
            no_password: account.proof() == Proof::Unset,
            outside: account.is_outside(),
            ends: account.ends,
            created: account.created,
            grants: account
                .grants
                .iter()
                .filter_map(|grant| {
                    let lib = libraries.iter().find(|l| l.library_id == grant.library_id)?;
                    Some(GrantView {
                        library: lib.slug.to_string(),
                        level: grant.level,
                    })
                })
                .collect(),
        })
        .collect()
}

/// Devices one account may have.
pub const MAX_DEVICES: usize = 50;

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    bytes.iter().fold(String::with_capacity(bytes.len() * 2), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    })
}

/// A new device token: `fd1_` followed by 64 lower-case hexadecimal characters (32 bytes from `getrandom::fill`).
pub fn new_device_token() -> Result<String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|e| Error::Environment(format!("no random bytes for a device token: {e}")))?;
    Ok(format!("fd1_{}", hex(&bytes)))
}

/// What the document stores for `token`: `blake3:` followed by the 64 lower-case hexadecimal
/// characters of the BLAKE3 hash of the token's bytes.
pub fn device_token_hash(token: &str) -> String {
    format!("blake3:{}", hex(blake3::hash(token.as_bytes()).as_bytes()))
}

/// The name with surrounding whitespace trimmed, when what is left passes `check_name`'s rule;
/// otherwise `Refusal::BadDeviceName`.
pub fn check_device_name(name: &str) -> std::result::Result<String, Refusal> {
    let trimmed = name.trim();
    check_name(trimmed).map_err(|_| Refusal::BadDeviceName)?;
    Ok(trimmed.to_owned())
}

/// A device to add.
pub struct NewDevice {
    pub account_id: AccountId,
    pub name: String,
    /// From `device_token_hash`.
    pub token_hash: String,
    /// The [`proof_key`] the account had when the person proved who they are: when the password was
    /// checked, or when the code was made.
    pub verified: [u8; 32],
    /// How the device is added when not with the password (`Device::by`).
    pub by: Option<String>,
}

/// Never shows either hash.
impl std::fmt::Debug for NewDevice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NewDevice")
            .field("account_id", &self.account_id)
            .field("name", &self.name)
            .field("token_hash", &"<hidden>")
            .field("verified", &"<hidden>")
            .field("by", &self.by)
            .finish()
    }
}

/// What is shown of a device: never the hash.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct DeviceView {
    pub device_id: String,
    pub account_id: String,
    /// The login name of its account; empty when the document has no such account.
    pub login: String,
    pub name: String,
    pub created: Timestamp,
}

/// The devices as shown, in document order.
pub fn device_views(doc: &AccountsDoc) -> Vec<DeviceView> {
    doc.devices
        .iter()
        .map(|device| DeviceView {
            device_id: device.device_id.to_string(),
            account_id: device.account_id.to_string(),
            login: doc
                .accounts
                .iter()
                .find(|a| a.account_id == device.account_id)
                .map(|a| a.login.clone())
                .unwrap_or_default(),
            name: device.name.clone(),
            created: device.created,
        })
        .collect()
}

fn check_hash(hash: &str) -> std::result::Result<(), Refusal> {
    if hash.starts_with(ARGON2ID_PREFIX) {
        Ok(())
    } else {
        Err(Refusal::BadPassword)
    }
}

/// Whether the account may log in and be used at `now`: every place that asks whether an account is enabled asks this.
pub fn usable(account: &Account, now: Timestamp) -> bool {
    !account.disabled && !account.removed && account.ends.is_none_or(|end| end > now)
}

/// Whether an account is tied to this id: a disabled one too, for it may be enabled again.
fn outside_id_taken(doc: &AccountsDoc, id: &str) -> bool {
    doc.accounts.iter().any(|a| a.proof() == Proof::Outside(id))
}

/// The one account an outside id signs in to; none when no account is tied to it, and none when a
/// document edited by hand ties two.
pub fn by_outside_id<'a>(doc: &'a AccountsDoc, id: &str) -> Option<&'a Account> {
    let mut found = doc.accounts.iter().filter(|a| a.proof() == Proof::Outside(id));
    match (found.next(), found.next()) {
        (Some(account), None) => Some(account),
        _ => None,
    }
}

/// Whether at least one account can still administer, when there are accounts. Only an
/// administrator that is usable and has no end counts, so that time alone never leaves
/// the server without one.
fn has_enabled_administrator(doc: &AccountsDoc, now: Timestamp) -> bool {
    doc.accounts.is_empty()
        || doc
            .accounts
            .iter()
            .any(|a| a.role == Role::Administrator && usable(a, now) && a.ends.is_none())
}

impl Instance {
    /// The document; `AccountsDoc::empty()` when the file does not exist. Works on a read-only instance.
    /// `Err(Error::Damaged("meta/system/accounts.json cannot be read: <why>"))` when it exists and does not parse.
    pub fn accounts(&self) -> Result<AccountsDoc> {
        let Some(bytes) = self.meta().get_doc(&DocScope::System, ACCOUNTS_DOC)? else {
            return Ok(AccountsDoc::empty());
        };
        AccountsDoc::parse(&bytes).map_err(|e| Error::Damaged(format!("{ACCOUNTS_SHOWN} cannot be read: {e}")))
    }

    /// Add an account. Refused: Bad*, LoginTaken, FirstMustBeAdministrator (no account exists and `new.role` is Member).
    pub fn account_create(&self, new: NewAccount) -> Result<std::result::Result<(AccountsDoc, AccountId), Refusal>> {
        self.add_account(new, false)
    }

    /// Add the first administrator (the role in `new` is ignored). Refused: Bad*, AccountsExist.
    pub fn account_setup(&self, new: NewAccount) -> Result<std::result::Result<(AccountsDoc, AccountId), Refusal>> {
        self.add_account(
            NewAccount {
                role: Role::Administrator,
                ..new
            },
            true,
        )
    }

    /// Add the first administrator without a password: nobody can log in to it until one is set, with
    /// [`Instance::first_link`] or on the command line. Refused: BadLogin, BadName, AccountsExist.
    pub fn account_without_password(
        &self,
        login: String,
        name: String,
    ) -> Result<std::result::Result<(AccountsDoc, AccountId), Refusal>> {
        self.account_setup(NewAccount {
            login,
            name,
            role: Role::Administrator,
            password_hash: PASSWORD_UNSET.to_owned(),
        })
    }

    /// Add an account tied to an id at the sign-in service. Refused: BadOutsideId, OutsideIdTaken, and as
    /// `account_create` is.
    pub fn account_outside(
        &self,
        login: String,
        name: String,
        role: Role,
        outside_id: &str,
    ) -> Result<std::result::Result<(AccountsDoc, AccountId), Refusal>> {
        let new = NewAccount {
            login,
            name,
            role,
            password_hash: PASSWORD_OUTSIDE.to_owned(),
        };
        self.insert_account(new, false, None, Some(outside_id))
    }

    /// Tie an account to an id at the sign-in service: its password is gone, and its devices with it,
    /// as when a password is set. The id it already has changes nothing. Refused: BadOutsideId,
    /// NoSuchAccount, Removed, OutsideIdTaken.
    pub fn account_tie(&self, id: &AccountId, outside_id: &str) -> Result<std::result::Result<AccountsDoc, Refusal>> {
        self.writable()?;
        if let Err(refusal) = check_outside_id(outside_id) {
            return Ok(Err(refusal));
        }
        let mut doc = self.accounts()?;
        let Some(at) = doc.accounts.iter().position(|a| &a.account_id == id) else {
            return Ok(Err(Refusal::NoSuchAccount));
        };
        if doc.accounts[at].removed {
            return Ok(Err(Refusal::Removed));
        }
        if doc.accounts[at].proof() == Proof::Outside(outside_id) {
            return Ok(Ok(doc));
        }
        if outside_id_taken(&doc, outside_id) {
            return Ok(Err(Refusal::OutsideIdTaken));
        }
        doc.accounts[at].password = PASSWORD_OUTSIDE.to_owned();
        doc.accounts[at].outside_id = Some(outside_id.to_owned());
        doc.devices.retain(|d| &d.account_id != id);
        self.write_accounts(&doc)?;
        Ok(Ok(doc))
    }

    /// Change one account. Refused: NoSuchAccount, Removed, BadName, Outside (a password for an account
    /// tied to an outside id, without `untie`), NoSuchLibrary(slug), LastAdministrator.
    pub fn account_change(&self, id: &AccountId, change: AccountChange) -> Result<std::result::Result<AccountsDoc, Refusal>> {
        self.writable()?;
        let mut doc = self.accounts()?;
        let Some(account) = doc.accounts.iter_mut().find(|a| &a.account_id == id) else {
            return Ok(Err(Refusal::NoSuchAccount));
        };
        if account.removed {
            return Ok(Err(Refusal::Removed));
        }
        let keep_device = change.keep_device;
        if keep_device
            .as_ref()
            .is_some_and(|keep| !doc.devices.iter().any(|d| &d.device_id == keep && &d.account_id == id))
        {
            return Ok(Err(Refusal::NoSuchDevice));
        }
        let now = self.env.clock.now();
        // An account whose end has passed keeps nothing from before it: a new end (or none)
        // lets it log in again, not its old devices.
        let ended = account.ends.is_some_and(|end| end <= now);
        let drops_devices = change.password_hash.is_some()
            || change.disabled == Some(true)
            || matches!(change.ends, Some(Some(end)) if end <= now)
            || (ended && change.ends.is_some());
        if let Some(name) = change.name {
            if let Err(refusal) = check_name(&name) {
                return Ok(Err(refusal));
            }
            account.name = name;
        }
        if let Some(hash) = change.password_hash {
            if let Err(refusal) = check_hash(&hash) {
                return Ok(Err(refusal));
            }
            if account.is_outside() && !change.untie {
                return Ok(Err(Refusal::Outside));
            }
            account.password = hash;
            // With a password it means nothing, whether this unties the account or an older build did.
            account.outside_id = None;
        }
        if let Some(role) = change.role {
            account.role = role;
        }
        if let Some(disabled) = change.disabled {
            account.disabled = disabled;
        }
        if let Some(ends) = change.ends {
            account.ends = ends;
        }
        if let Some(wanted) = change.grants {
            // By id, so that the list comes out sorted and the last naming of a
            // library wins. A library granted before keeps its unknown keys.
            let mut grants: BTreeMap<LibraryId, Grant> = BTreeMap::new();
            for (slug, level) in wanted {
                let Some(lib) = self.libraries().iter().find(|l| l.slug.as_str() == slug) else {
                    return Ok(Err(Refusal::NoSuchLibrary(slug)));
                };
                let grant = account
                    .grants
                    .iter()
                    .find(|g| g.library_id == lib.library_id)
                    .cloned()
                    .unwrap_or_else(|| Grant {
                        library_id: lib.library_id.clone(),
                        level,
                        since: Some(now),
                        extra: BTreeMap::new(),
                    });
                account.left.retain(|l| l != &lib.library_id);
                grants.insert(lib.library_id.clone(), Grant { level, ..grant });
            }
            account.grants = grants.into_values().collect();
        }
        if drops_devices {
            doc.devices
                .retain(|d| &d.account_id != id || Some(&d.device_id) == keep_device.as_ref());
        }
        if !has_enabled_administrator(&doc, now) {
            return Ok(Err(Refusal::LastAdministrator));
        }
        self.write_accounts(&doc)?;
        Ok(Ok(doc))
    }

    /// Remove an account: it stays in the list with its id, name and creation time only.
    /// `by` is the administrator asking (`None` from the command line or a server without accounts);
    /// `new_owners` are library slugs and the account that becomes each one's owner.
    /// Refused, in this order, writing nothing: NoSuchAccount, Removed, RemoveSelf,
    /// NeedsNewOwner(slug), NoSuchLibrary(slug), BadNewOwner, LastAdministrator.
    pub fn account_remove(
        &self,
        id: &AccountId,
        by: Option<&AccountId>,
        new_owners: Vec<(String, AccountId)>,
    ) -> Result<std::result::Result<AccountsDoc, Refusal>> {
        self.changeable()?;
        let mut doc = self.accounts()?;
        let now = self.env.clock.now();
        let Some(account) = doc.accounts.iter().find(|a| &a.account_id == id) else {
            return Ok(Err(Refusal::NoSuchAccount));
        };
        if account.removed {
            return Ok(Err(Refusal::Removed));
        }
        if by == Some(id) {
            return Ok(Err(Refusal::RemoveSelf));
        }
        let mut libraries: Vec<&LibraryDoc> = self.libraries().iter().collect();
        libraries.sort_by(|a, b| a.slug.as_str().cmp(b.slug.as_str()));
        let owns = |a: &Account, lib: &LibraryDoc| {
            a.grants
                .iter()
                .any(|g| g.library_id == lib.library_id && g.level == Level::Owner)
        };
        for lib in &libraries {
            let named = new_owners.iter().any(|(slug, _)| slug == lib.slug.as_str());
            if owns(account, lib) && !named && !doc.accounts.iter().any(|a| &a.account_id != id && !a.removed && owns(a, lib)) {
                return Ok(Err(Refusal::NeedsNewOwner(lib.slug.to_string())));
            }
        }
        let mut owners: Vec<(LibraryId, AccountId)> = Vec::new();
        for (slug, owner) in &new_owners {
            let Some(lib) = libraries.iter().find(|l| l.slug.as_str() == slug) else {
                return Ok(Err(Refusal::NoSuchLibrary(slug.clone())));
            };
            owners.push((lib.library_id.clone(), owner.clone()));
        }
        for (_, owner) in &owners {
            let fine = owner != id && doc.accounts.iter().any(|a| &a.account_id == owner && usable(a, now));
            if !fine {
                return Ok(Err(Refusal::BadNewOwner));
            }
        }
        if let Some(account) = doc.accounts.iter_mut().find(|a| &a.account_id == id) {
            account.removed = true;
            account.disabled = true;
            account.password = "removed".to_owned();
            account.login = format!("gone-{}", id.as_str().to_ascii_lowercase());
            account.grants = Vec::new();
            account.left = Vec::new();
            account.outside_id = None;
            account.ends = None;
            account.seen_shared = None;
        }
        doc.devices.retain(|d| &d.account_id != id);
        for group in &mut doc.groups {
            group.members.retain(|m| m != id);
        }
        for (library_id, owner) in owners {
            let Some(account) = doc.accounts.iter_mut().find(|a| a.account_id == owner) else {
                continue;
            };
            let extra = account
                .grants
                .iter()
                .find(|g| g.library_id == library_id)
                .map(|g| g.extra.clone())
                .unwrap_or_default();
            account.grants.retain(|g| g.library_id != library_id);
            account.grants.push(Grant {
                library_id,
                level: Level::Owner,
                since: None,
                extra,
            });
            account.grants.sort_by(|a, b| a.library_id.cmp(&b.library_id));
        }
        if !has_enabled_administrator(&doc, now) {
            return Ok(Err(Refusal::LastAdministrator));
        }
        self.write_accounts(&doc)?;
        Ok(Ok(doc))
    }

    /// Add a device. Refused, in this order:
    /// NotVerified (no account with that id, or it is disabled, or its proof is no longer `new.verified`),
    /// BadDeviceName, TooManyDevices (the account already has MAX_DEVICES).
    pub fn device_add(&self, new: NewDevice) -> Result<std::result::Result<(AccountsDoc, DeviceId), Refusal>> {
        self.writable()?;
        let mut doc = self.accounts()?;
        let now = self.env.clock.now();
        let verified = doc
            .accounts
            .iter()
            .any(|a| a.account_id == new.account_id && usable(a, now) && proof_key(a) == new.verified);
        if !verified {
            return Ok(Err(Refusal::NotVerified));
        }
        let name = match check_device_name(&new.name) {
            Ok(name) => name,
            Err(refusal) => return Ok(Err(refusal)),
        };
        if doc.devices.iter().filter(|d| d.account_id == new.account_id).count() >= MAX_DEVICES {
            return Ok(Err(Refusal::TooManyDevices));
        }
        let device_id = DeviceId::from_u128(self.env.new_id());
        doc.devices.push(Device {
            device_id: device_id.clone(),
            account_id: new.account_id,
            name,
            token: new.token_hash,
            created: self.env.clock.now(),
            by: new.by,
            extra: BTreeMap::new(),
        });
        self.write_accounts(&doc)?;
        Ok(Ok((doc, device_id)))
    }

    /// Remove a device. `owner`: when given, the device must belong to that account.
    /// Refused: NoSuchDevice (no device with that id, or it belongs to another account than `owner`).
    pub fn device_remove(
        &self,
        device: &DeviceId,
        owner: Option<&AccountId>,
    ) -> Result<std::result::Result<AccountsDoc, Refusal>> {
        self.writable()?;
        let mut doc = self.accounts()?;
        let Some(at) = doc
            .devices
            .iter()
            .position(|d| &d.device_id == device && owner.is_none_or(|o| &d.account_id == o))
        else {
            return Ok(Err(Refusal::NoSuchDevice));
        };
        doc.devices.remove(at);
        self.write_accounts(&doc)?;
        Ok(Ok(doc))
    }

    /// Remove the account's devices made no later than `until`, for a sign-in service's message
    /// that ends the person's sessions. `Ok(None)`: it has no such device, and nothing is written,
    /// so a message that comes twice takes nothing away and a server that cannot be written still
    /// answers it. A device added after `until` stays: the person added it with a code of their own
    /// after the event.
    pub fn devices_until(&self, account: &AccountId, until: Timestamp) -> Result<Option<AccountsDoc>> {
        let mut doc = self.accounts()?;
        let goes = |device: &Device| &device.account_id == account && device.created <= until;
        if !doc.devices.iter().any(goes) {
            return Ok(None);
        }
        self.writable()?;
        doc.devices.retain(|device| !goes(device));
        self.write_accounts(&doc)?;
        Ok(Some(doc))
    }

    /// Add the account an invitation makes: enabled, with these grants (by id), this end and the
    /// invitation's id, which is how a second try knows the invitation was used. It joins each of
    /// `groups` that exists (one removed since is skipped), in the same write. Refused as
    /// `account_create` is.
    pub(crate) fn account_invited(
        &self,
        new: NewAccount,
        grants: Vec<Grant>,
        groups: Vec<GroupId>,
        ends: Option<Timestamp>,
        invitation: LinkId,
    ) -> Result<std::result::Result<(AccountsDoc, AccountId), Refusal>> {
        self.insert_account(new, false, Some((grants, groups, ends, invitation)), None)
    }

    fn add_account(&self, new: NewAccount, setup: bool) -> Result<std::result::Result<(AccountsDoc, AccountId), Refusal>> {
        self.insert_account(new, setup, None, None)
    }

    fn insert_account(
        &self,
        new: NewAccount,
        setup: bool,
        invited: Option<Invited>,
        outside_id: Option<&str>,
    ) -> Result<std::result::Result<(AccountsDoc, AccountId), Refusal>> {
        self.changeable()?;
        let mut doc = self.accounts()?;
        let login = match check_login(&new.login) {
            Ok(login) => login,
            Err(refusal) => return Ok(Err(refusal)),
        };
        if let Err(refusal) = check_name(&new.name) {
            return Ok(Err(refusal));
        }
        let password = match outside_id {
            Some(id) => check_outside_id(id),
            // Only the first account may be without one.
            None if setup && new.password_hash == PASSWORD_UNSET => Ok(()),
            None => check_hash(&new.password_hash),
        };
        if let Err(refusal) = password {
            return Ok(Err(refusal));
        }
        if setup && !doc.accounts.is_empty() {
            return Ok(Err(Refusal::AccountsExist));
        }
        if doc.accounts.iter().any(|a| a.login.to_ascii_lowercase() == login) {
            return Ok(Err(Refusal::LoginTaken));
        }
        if outside_id.is_some_and(|id| outside_id_taken(&doc, id)) {
            return Ok(Err(Refusal::OutsideIdTaken));
        }
        if doc.accounts.is_empty() && new.role == Role::Member {
            return Ok(Err(Refusal::FirstMustBeAdministrator));
        }
        let account_id = AccountId::from_u128(self.env.new_id());
        let (grants, groups, ends, invitation) = match invited {
            Some((mut grants, groups, ends, invitation)) => {
                let now = self.env.clock.now();
                for grant in &mut grants {
                    grant.since.get_or_insert(now);
                }
                (grants, groups, ends, Some(invitation))
            }
            None => (Vec::new(), Vec::new(), None, None),
        };
        doc.accounts.push(Account {
            account_id: account_id.clone(),
            login,
            name: new.name,
            role: new.role,
            password: new.password_hash,
            disabled: false,
            created: self.env.clock.now(),
            grants,
            ends,
            invitation,
            left: Vec::new(),
            outside_id: outside_id.map(str::to_owned),
            removed: false,
            seen_shared: None,
            extra: BTreeMap::new(),
        });
        for id in groups {
            if let Some(group) = doc.groups.iter_mut().find(|g| g.group_id == id)
                && !group.members.contains(&account_id)
            {
                group.members.push(account_id.clone());
            }
        }
        self.write_accounts(&doc)?;
        Ok(Ok((doc, account_id)))
    }

    pub(crate) fn write_accounts(&self, doc: &AccountsDoc) -> Result<()> {
        self.meta().put_doc(&DocScope::System, ACCOUNTS_DOC, &doc.to_bytes())?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CHEAP: PasswordCost = PasswordCost {
        memory_kib: 64,
        passes: 1,
    };

    #[test]
    fn a_hash_verifies_its_password_and_no_other() {
        let hash = hash_password("correct horse", CHEAP).unwrap();
        assert!(hash.starts_with("$argon2id$v=19$m=64,t=1,p=1$"), "{hash}");
        assert!(verify_password("correct horse", &hash));
        assert!(!verify_password("correct horsf", &hash));
        assert!(!verify_password("", &hash));
    }

    #[test]
    fn two_hashes_of_one_password_differ() {
        let a = hash_password("correct horse", CHEAP).unwrap();
        let b = hash_password("correct horse", CHEAP).unwrap();
        assert_ne!(a, b);
        assert!(verify_password("correct horse", &a) && verify_password("correct horse", &b));
    }

    #[test]
    fn a_hash_made_with_other_costs_still_verifies() {
        let other = PasswordCost {
            memory_kib: 128,
            passes: 2,
        };
        let hash = hash_password("correct horse", other).unwrap();
        assert!(hash.contains("m=128,t=2,p=1"), "{hash}");
        assert!(verify_password("correct horse", &hash));
        assert!(!verify_password("correct horsf", &hash));
    }

    #[test]
    fn what_is_not_an_argon2id_hash_never_verifies() {
        let hash = hash_password("password", CHEAP).unwrap();
        let truncated = &hash[..hash.len() - 10];
        let argon2i = hash.replacen("$argon2id$", "$argon2i$", 1);
        for phc in [
            "",
            "password",
            truncated,
            &argon2i,
            "$argon2id$",
            "$argon2id$v=19$m=64,t=1,p=1$",
        ] {
            assert!(!verify_password("password", phc), "{phc:?}");
        }
    }

    #[test]
    fn a_hash_is_argon2id_v19_with_a_16_byte_salt_and_a_32_byte_output() {
        let hash = hash_password("correct horse", CHEAP).unwrap();
        let parts: Vec<&str> = hash.split('$').collect();
        assert_eq!(parts[..4], ["", "argon2id", "v=19", "m=64,t=1,p=1"], "{hash}");
        // Unpadded base64: 16 bytes are 22 characters, 32 bytes 43.
        assert_eq!((parts[4].len(), parts[5].len(), parts.len()), (22, 43, 6), "{hash}");
    }

    /// A real hash with these costs, made directly with the crate.
    fn crate_hash(password: &str, memory_kib: u32, passes: u32, lanes: u32) -> String {
        let params = Params::new(memory_kib, passes, lanes, Some(32)).unwrap();
        Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
            .hash_password_with_salt(password.as_bytes(), &[7u8; 16])
            .unwrap()
            .to_string()
    }

    #[test]
    fn a_hash_asking_for_costs_above_the_ceiling_is_refused_without_hashing() {
        // Gigabytes of memory: refused by parsing alone, nothing is allocated.
        let hostile = "$argon2id$v=19$m=4194304,t=1,p=1$BwcHBwcHBwcHBwcHBwcHBw$AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
        assert!(argon2::PasswordHash::new(hostile).is_ok());
        assert!(usable_hash(hostile).is_none());
        assert!(!verify_password("password", hostile));
        // Real hashes just over the ceiling in passes or lanes are refused
        // although the password is right; at the ceiling they verify.
        assert!(!verify_password("password", &crate_hash("password", 64, MAX_PASSES + 1, 1)));
        assert!(!verify_password(
            "password",
            &crate_hash("password", 8 * (MAX_LANES + 1), 1, MAX_LANES + 1)
        ));
        assert!(verify_password("password", &crate_hash("password", 64, MAX_PASSES, 1)));
        assert!(verify_password(
            "password",
            &crate_hash("password", 8 * MAX_LANES, 1, MAX_LANES)
        ));
        assert!(
            usable_hash(&format!(
                "$argon2id$v=19$m={MAX_MEMORY_KIB},t=1,p=1$BwcHBwcHBwcHBwcHBwcHBw$AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"
            ))
            .is_some()
        );
        // And no hash is made that could never verify.
        let too_much = PasswordCost {
            memory_kib: MAX_MEMORY_KIB + 1,
            passes: 1,
        };
        assert!(hash_password("password", too_much).is_err());
        let too_long = PasswordCost {
            memory_kib: 64,
            passes: MAX_PASSES + 1,
        };
        assert!(hash_password("password", too_long).is_err());
    }

    #[test]
    fn a_change_shown_for_debugging_carries_no_hash() {
        let hash = hash_password("correct horse", CHEAP).unwrap();
        let change = AccountChange {
            password_hash: Some(hash),
            ..Default::default()
        };
        let shown = format!("{change:?}");
        assert!(!shown.contains("$argon2id$") && shown.contains("<hidden>"), "{shown}");
    }

    #[test]
    fn login_names_are_lower_cased_and_checked() {
        let good = [
            ("anna", "anna"),
            ("Anna", "anna"),
            ("ANNA.B_c-9", "anna.b_c-9"),
            ("a", "a"),
            ("0", "0"),
            ("abcdefghijklmnopqrstuvwxyz012345", "abcdefghijklmnopqrstuvwxyz012345"),
        ];
        for (login, stored) in good {
            assert_eq!(check_login(login), Ok(stored.to_owned()), "{login:?}");
        }
        let bad = [
            "",
            "abcdefghijklmnopqrstuvwxyz0123456",
            "anna b",
            " anna",
            "anna@home",
            "ánna",
            "Ä",
            "an/na",
            "anna\n",
        ];
        for login in bad {
            assert_eq!(check_login(login), Err(Refusal::BadLogin), "{login:?}");
        }
    }

    #[test]
    fn names_and_passwords_are_checked() {
        assert_eq!(check_name("Anna 本"), Ok(()));
        assert_eq!(check_name(&"本".repeat(64)), Ok(()));
        for name in ["", "   ", "\t", "An\nna", "a\u{7}", &"a".repeat(65)] {
            assert_eq!(check_name(name), Err(Refusal::BadName), "{name:?}");
        }
        assert_eq!(check_password("12345678"), Ok(()));
        assert_eq!(check_password(&"a".repeat(256)), Ok(()));
        assert_eq!(check_password("1234567"), Err(Refusal::BadPassword));
        assert_eq!(check_password(&"a".repeat(257)), Err(Refusal::BadPassword));
    }

    #[test]
    fn a_refusal_reads_as_one_plain_sentence() {
        assert_eq!(Refusal::LoginTaken.to_string(), "that login name is taken");
        assert_eq!(Refusal::NoSuchLibrary("trips".into()).to_string(), "no library \"trips\"");
    }
}

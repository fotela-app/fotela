//! Groups of accounts, an owner sharing a library, leaving what was shared, and what is new to
//! a person (OpenSpec change `family-and-friends`), kept in the account document.
//!
//! A refusal is a [`ShareRefusal`] inside `Ok`, never an `Err`: an `Err` from a closure given to
//! `Writer::run` stops the server's writer for good. Who may call is the server's business.
//! No view carries a login or a password.

use crate::accounts::{check_name, usable};
use crate::{Instance, Result};
use fotela_protocol::{Account, AccountId, AccountsDoc, Grant, Group, GroupId, Level, LibraryDoc, LibraryId, Role, Timestamp};
use std::collections::BTreeMap;

/// What an account may do on each library: its own grants, plus its groups' grants on libraries it
/// has not left; one grant per library, the highest level, sorted by library id. The `since` is
/// the earliest among the grants that give that level. An administrator gets its own grants only;
/// a removed account gets nothing.
pub fn effective_grants(doc: &AccountsDoc, account: &Account) -> Vec<Grant> {
    if account.removed {
        return Vec::new();
    }
    let mut given: Vec<&Grant> = account.grants.iter().collect();
    if account.role != Role::Administrator {
        for group in doc.groups.iter().filter(|g| g.members.contains(&account.account_id)) {
            given.extend(group.grants.iter().filter(|g| !account.left.contains(&g.library_id)));
        }
    }
    let mut best: BTreeMap<LibraryId, Grant> = BTreeMap::new();
    for grant in given {
        match best.get_mut(&grant.library_id) {
            None => {
                best.insert(grant.library_id.clone(), grant.clone());
            }
            Some(held) if grant.level > held.level => *held = grant.clone(),
            Some(held) if grant.level == held.level => {
                held.since = match (held.since, grant.since) {
                    (Some(a), Some(b)) => Some(a.min(b)),
                    (a, b) => a.or(b),
                };
            }
            Some(_) => {}
        }
    }
    best.into_values().collect()
}

/// The groups whose members hold the account, in document order.
pub fn groups_of(doc: &AccountsDoc, account: &AccountId) -> Vec<GroupId> {
    doc.groups
        .iter()
        .filter(|g| g.members.contains(account))
        .map(|g| g.group_id.clone())
        .collect()
}

/// A group as shown: never a login.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct GroupView {
    pub group_id: String,
    pub name: String,
    pub members: Vec<MemberView>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct MemberView {
    pub account_id: String,
    pub name: String,
}

fn key(name: &str, id: &str) -> (String, String) {
    (name.to_lowercase(), id.to_owned())
}

/// The groups as shown, by name case-folded, then id. Members that are removed are left out.
pub fn group_views(doc: &AccountsDoc) -> Vec<GroupView> {
    let mut shown: Vec<GroupView> = doc
        .groups
        .iter()
        .map(|g| GroupView {
            group_id: g.group_id.to_string(),
            name: g.name.clone(),
            members: g
                .members
                .iter()
                .filter_map(|m| doc.accounts.iter().find(|a| &a.account_id == m && !a.removed))
                .map(|a| MemberView {
                    account_id: a.account_id.to_string(),
                    name: a.name.clone(),
                })
                .collect(),
        })
        .collect();
    shown.sort_by_key(|g| key(&g.name, &g.group_id));
    shown
}

/// Who has access to one library by a grant of its own.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct AccessView {
    pub accounts: Vec<AccessAccount>,
    pub groups: Vec<AccessGroup>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct AccessAccount {
    pub account_id: String,
    pub name: String,
    pub level: Level,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct AccessGroup {
    pub group_id: String,
    pub name: String,
    pub level: Level,
}

/// Every account that is not removed with its own grant on the library (owners included) and every
/// group with a grant on it, each list by name case-folded, then id.
pub fn access_view(doc: &AccountsDoc, library: &LibraryId) -> AccessView {
    let mut accounts: Vec<AccessAccount> = doc
        .accounts
        .iter()
        .filter(|a| !a.removed)
        .filter_map(|a| {
            let grant = a.grants.iter().find(|g| &g.library_id == library)?;
            Some(AccessAccount {
                account_id: a.account_id.to_string(),
                name: a.name.clone(),
                level: grant.level,
            })
        })
        .collect();
    accounts.sort_by_key(|a| key(&a.name, &a.account_id));
    let mut groups: Vec<AccessGroup> = doc
        .groups
        .iter()
        .filter_map(|g| {
            let grant = g.grants.iter().find(|g| &g.library_id == library)?;
            Some(AccessGroup {
                group_id: g.group_id.to_string(),
                name: g.name.clone(),
                level: grant.level,
            })
        })
        .collect();
    groups.sort_by_key(|g| key(&g.name, &g.group_id));
    AccessView { accounts, groups }
}

/// A library shared with a member, as shown to them.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct SharedLibrary {
    pub slug: String,
    pub name: String,
    pub level: Level,
    pub new: bool,
}

/// For a member, every library of `effective_grants` that exists, by slug. `new` when the grant's
/// `since` is after `seen_shared` (with `seen_shared` absent: whenever `since` is present). Empty
/// for an administrator.
pub fn shared_libraries(doc: &AccountsDoc, account: &Account, libraries: &[LibraryDoc]) -> Vec<SharedLibrary> {
    if account.role == Role::Administrator {
        return Vec::new();
    }
    let mut shown: Vec<SharedLibrary> = effective_grants(doc, account)
        .iter()
        .filter_map(|g| {
            let lib = libraries.iter().find(|l| l.library_id == g.library_id)?;
            let new = match (g.since, account.seen_shared) {
                (Some(since), Some(seen)) => since > seen,
                (Some(_), None) => true,
                (None, _) => false,
            };
            Some(SharedLibrary {
                slug: lib.slug.to_string(),
                name: lib.name.clone(),
                level: g.level,
                new,
            })
        })
        .collect();
    shown.sort_by(|a, b| a.slug.cmp(&b.slug));
    shown
}

/// Why a change was not made. Never an `Err`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShareRefusal {
    BadName,
    GroupNameTaken,
    NoSuchGroup,
    NoSuchAccount,
    NoSuchLibrary(String),
    AccountNotUsable,
    OwnerLevel,
    IsOwner,
    NotShared,
    OwnerCannotLeave,
}

impl std::fmt::Display for ShareRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ShareRefusal::BadName => {
                f.write_str("a name is 1 to 64 characters, none of them a control character, and not only spaces")
            }
            ShareRefusal::GroupNameTaken => f.write_str("a group with that name exists"),
            ShareRefusal::NoSuchGroup => f.write_str("there is no such group"),
            ShareRefusal::NoSuchAccount => f.write_str("there is no such account"),
            ShareRefusal::NoSuchLibrary(slug) => write!(f, "no library \"{slug}\""),
            ShareRefusal::AccountNotUsable => f.write_str("that account is disabled, ended or removed"),
            ShareRefusal::OwnerLevel => f.write_str("only an administrator gives or takes owner"),
            ShareRefusal::IsOwner => f.write_str("an owner's access is changed only by an administrator"),
            ShareRefusal::NotShared => f.write_str("this library is not shared with this account"),
            ShareRefusal::OwnerCannotLeave => f.write_str("an owner cannot leave their own library"),
        }
    }
}

/// Who a library is given to or taken from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Grantee {
    Account(AccountId),
    Group(GroupId),
}

type Refused<T> = std::result::Result<T, ShareRefusal>;

fn name_taken(doc: &AccountsDoc, name: &str, except: Option<&GroupId>) -> bool {
    let wanted = name.trim().to_lowercase();
    doc.groups
        .iter()
        .any(|g| Some(&g.group_id) != except && g.name.trim().to_lowercase() == wanted)
}

/// The members, each an account that is not removed, deduplicated in the order given.
fn check_members(doc: &AccountsDoc, members: Vec<AccountId>) -> Refused<Vec<AccountId>> {
    let mut kept: Vec<AccountId> = Vec::new();
    for member in members {
        if !doc.accounts.iter().any(|a| a.account_id == member && !a.removed) {
            return Err(ShareRefusal::NoSuchAccount);
        }
        if !kept.contains(&member) {
            kept.push(member);
        }
    }
    Ok(kept)
}

/// The grant at `level` for `library`: kept with its `since` and `extra` when `grants` has one,
/// new with `since = now` otherwise. `None` takes it away. Answers whether anything changed.
fn set_grant(grants: &mut Vec<Grant>, library: &LibraryId, level: Option<Level>, now: Timestamp) -> bool {
    let before = grants.clone();
    match level {
        None => grants.retain(|g| &g.library_id != library),
        Some(level) => match grants.iter_mut().find(|g| &g.library_id == library) {
            Some(grant) => grant.level = level,
            None => {
                grants.push(Grant {
                    library_id: library.clone(),
                    level,
                    since: Some(now),
                    extra: BTreeMap::new(),
                });
                grants.sort_by(|a, b| a.library_id.cmp(&b.library_id));
            }
        },
    }
    *grants != before
}

impl Instance {
    /// Make a group. Refused, writing nothing: BadName, GroupNameTaken, NoSuchAccount.
    pub fn group_create(
        &self,
        name: String,
        members: Vec<AccountId>,
    ) -> Result<std::result::Result<(AccountsDoc, GroupId), ShareRefusal>> {
        self.changeable()?;
        let mut doc = self.accounts()?;
        if check_name(&name).is_err() {
            return Ok(Err(ShareRefusal::BadName));
        }
        if name_taken(&doc, &name, None) {
            return Ok(Err(ShareRefusal::GroupNameTaken));
        }
        let members = match check_members(&doc, members) {
            Ok(members) => members,
            Err(refusal) => return Ok(Err(refusal)),
        };
        let group_id = GroupId::from_u128(self.env.new_id());
        doc.groups.push(Group {
            group_id: group_id.clone(),
            name,
            members,
            grants: Vec::new(),
            extra: BTreeMap::new(),
        });
        self.write_accounts(&doc)?;
        Ok(Ok((doc, group_id)))
    }

    /// Rename a group or replace its members. Refused, writing nothing: NoSuchGroup, BadName,
    /// GroupNameTaken, NoSuchAccount.
    pub fn group_change(
        &self,
        id: &GroupId,
        name: Option<String>,
        members: Option<Vec<AccountId>>,
    ) -> Result<std::result::Result<AccountsDoc, ShareRefusal>> {
        self.changeable()?;
        let mut doc = self.accounts()?;
        if !doc.groups.iter().any(|g| &g.group_id == id) {
            return Ok(Err(ShareRefusal::NoSuchGroup));
        }
        if let Some(name) = &name {
            if check_name(name).is_err() {
                return Ok(Err(ShareRefusal::BadName));
            }
            if name_taken(&doc, name, Some(id)) {
                return Ok(Err(ShareRefusal::GroupNameTaken));
            }
        }
        let members = match members.map(|m| check_members(&doc, m)).transpose() {
            Ok(members) => members,
            Err(refusal) => return Ok(Err(refusal)),
        };
        if let Some(group) = doc.groups.iter_mut().find(|g| &g.group_id == id) {
            if let Some(name) = name {
                group.name = name;
            }
            if let Some(members) = members {
                group.members = members;
            }
        }
        self.write_accounts(&doc)?;
        Ok(Ok(doc))
    }

    /// Take a group out of the document, with its grants. Refused: NoSuchGroup.
    pub fn group_remove(&self, id: &GroupId) -> Result<std::result::Result<AccountsDoc, ShareRefusal>> {
        self.changeable()?;
        let mut doc = self.accounts()?;
        let Some(at) = doc.groups.iter().position(|g| &g.group_id == id) else {
            return Ok(Err(ShareRefusal::NoSuchGroup));
        };
        doc.groups.remove(at);
        self.write_accounts(&doc)?;
        Ok(Ok(doc))
    }

    fn library_by_slug(&self, slug: &str) -> Option<LibraryId> {
        self.libraries()
            .iter()
            .find(|l| l.slug.as_str() == slug)
            .map(|l| l.library_id.clone())
    }

    /// Give `reader` or `writer` on a library to an account or a group, or with `None` take the
    /// grant away. Refused, in this order, writing nothing: NoSuchLibrary, OwnerLevel, then for an
    /// account NoSuchAccount, AccountNotUsable (when giving), IsOwner; for a group NoSuchGroup. Taking a grant
    /// that does not exist changes and writes nothing.
    pub fn library_share(
        &self,
        slug: &str,
        grantee: Grantee,
        level: Option<Level>,
    ) -> Result<std::result::Result<AccountsDoc, ShareRefusal>> {
        self.changeable()?;
        let mut doc = self.accounts()?;
        let now = self.env.clock.now();
        let Some(library) = self.library_by_slug(slug) else {
            return Ok(Err(ShareRefusal::NoSuchLibrary(slug.to_owned())));
        };
        if level == Some(Level::Owner) {
            return Ok(Err(ShareRefusal::OwnerLevel));
        }
        let changed = match grantee {
            Grantee::Account(id) => {
                let Some(account) = doc.accounts.iter_mut().find(|a| a.account_id == id && !a.removed) else {
                    return Ok(Err(ShareRefusal::NoSuchAccount));
                };
                // Giving needs an account that can be used; taking away does not.
                if level.is_some() && !usable(account, now) {
                    return Ok(Err(ShareRefusal::AccountNotUsable));
                }
                if account
                    .grants
                    .iter()
                    .any(|g| g.library_id == library && g.level == Level::Owner)
                {
                    return Ok(Err(ShareRefusal::IsOwner));
                }
                let mut changed = set_grant(&mut account.grants, &library, level, now);
                if level.is_some() && account.left.contains(&library) {
                    account.left.retain(|l| l != &library);
                    changed = true;
                }
                changed
            }
            Grantee::Group(id) => {
                let Some(group) = doc.groups.iter_mut().find(|g| g.group_id == id) else {
                    return Ok(Err(ShareRefusal::NoSuchGroup));
                };
                set_grant(&mut group.grants, &library, level, now)
            }
        };
        if changed {
            self.write_accounts(&doc)?;
        }
        Ok(Ok(doc))
    }

    /// A person leaves a library given to them. Their own grant is removed; when a group of theirs
    /// still grants it, the library is marked left. Refused, writing nothing: NoSuchLibrary,
    /// NoSuchAccount, OwnerCannotLeave, NotShared.
    pub fn library_leave(&self, slug: &str, account: &AccountId) -> Result<std::result::Result<AccountsDoc, ShareRefusal>> {
        self.changeable()?;
        let mut doc = self.accounts()?;
        let Some(library) = self.library_by_slug(slug) else {
            return Ok(Err(ShareRefusal::NoSuchLibrary(slug.to_owned())));
        };
        let Some(at) = doc.accounts.iter().position(|a| &a.account_id == account && !a.removed) else {
            return Ok(Err(ShareRefusal::NoSuchAccount));
        };
        let groups_grant = doc
            .groups
            .iter()
            .any(|g| g.members.contains(account) && g.grants.iter().any(|g| g.library_id == library));
        let held = &doc.accounts[at];
        let own = held.grants.iter().find(|g| g.library_id == library);
        if own.is_some_and(|g| g.level == Level::Owner) {
            return Ok(Err(ShareRefusal::OwnerCannotLeave));
        }
        if own.is_none() && (!groups_grant || held.left.contains(&library)) {
            return Ok(Err(ShareRefusal::NotShared));
        }
        let held = &mut doc.accounts[at];
        held.grants.retain(|g| g.library_id != library);
        if groups_grant && !held.left.contains(&library) {
            held.left.push(library);
            held.left.sort();
        }
        self.write_accounts(&doc)?;
        Ok(Ok(doc))
    }

    /// The account says it has looked at what is shared with it. Refused: NoSuchAccount.
    pub fn shared_seen(&self, account: &AccountId) -> Result<std::result::Result<AccountsDoc, ShareRefusal>> {
        self.writable()?;
        let mut doc = self.accounts()?;
        let now = self.env.clock.now();
        let Some(held) = doc.accounts.iter_mut().find(|a| &a.account_id == account && !a.removed) else {
            return Ok(Err(ShareRefusal::NoSuchAccount));
        };
        held.seen_shared = Some(now);
        self.write_accounts(&doc)?;
        Ok(Ok(doc))
    }
}

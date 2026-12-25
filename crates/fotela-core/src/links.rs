//! One-time links: the invitations an administrator makes and the reset links that set a password
//! once, kept in `meta/system/links.json` (OpenSpec change `family-and-friends`).
//!
//! A refusal is a [`LinkRefusal`] inside `Ok`, never an `Err`: an `Err` from a closure given to
//! `Writer::run` stops the server's writer for good. A link's token never enters a log, a `Debug`
//! print, an error message or the journal; an invitation's is stored so that it can be shown
//! again while the link is live, a reset link's only as a hash.

use crate::accounts::{self, AccountChange, NewAccount, Refusal, check_login, check_name, device_token_hash, usable};
use crate::{Error, Instance, Result, failpoint};
use fotela_protocol::accounts::Proof;
use fotela_protocol::family::KINDS;
use fotela_protocol::links::{COLLECT, INVITATION, Link, LinkRelation, LinksDoc, RESET};
use fotela_protocol::{
    AccountId, AccountsDoc, FamilyDoc, Grant, GroupId, Level, LibraryDoc, LibraryId, LinkId, MemberId, Role, Slug, Timestamp,
};
use fotela_store::DocScope;
use std::collections::BTreeMap;

pub use crate::accounts::GrantView;

/// The document's name, given to `put_doc` / `get_doc` with `DocScope::System`.
pub const LINKS_DOC: &str = "links.json";
/// How messages and `verify` name it for a person. Never used to open anything.
pub const LINKS_SHOWN: &str = "meta/system/links.json";

/// How long an invitation works when its maker names no end: seven days.
pub const INVITATION_LIFE_S: i64 = 7 * 86_400;
/// How long a reset link works: one day.
pub const RESET_LIFE_S: i64 = 86_400;
/// How long a link that is used, taken back or ended stays in the document: thirty days.
pub const KEEP_S: i64 = 30 * 86_400;

/// A collect link's token whose link the journal does not have this long after it was made is
/// left from a crash: the link was never made.
const ORPHAN_S: i64 = 86_400;

/// A new link token: `prefix` (`fi1_` for an invitation, `fr1_` for a reset link) followed by 64
/// lower-case hexadecimal characters (32 bytes from `getrandom::fill`).
pub fn new_link_token(prefix: &str) -> Result<String> {
    use std::fmt::Write;
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|e| Error::Environment(format!("no random bytes for a link token: {e}")))?;
    let mut out = String::with_capacity(prefix.len() + 64);
    out.push_str(prefix);
    for b in bytes {
        let _ = write!(out, "{b:02x}");
    }
    Ok(out)
}

/// What a reset link stores for `token`: the same as a device token's hash.
pub fn link_token_hash(token: &str) -> String {
    device_token_hash(token)
}

/// Compares hashes, so that the time taken does not depend on how much of a stored token matches.
fn same_token(a: &str, b: &str) -> bool {
    link_token_hash(a) == link_token_hash(b)
}

fn invitation_taken(accounts: &AccountsDoc, id: &LinkId) -> bool {
    accounts.accounts.iter().any(|a| a.invitation.as_ref() == Some(id))
}

/// The invitation with this token that can still be used at `now`: not used, not taken back, not
/// ended, and no account carries its id (such an invitation counts as used whatever the document
/// says: a crash between writing the account and marking the link).
pub fn live_invitation<'a>(links: &'a LinksDoc, accounts: &AccountsDoc, token: &str, now: Timestamp) -> Option<&'a Link> {
    links.links.iter().find(|l| {
        l.kind == INVITATION
            && l.token.as_deref().is_some_and(|t| same_token(t, token))
            && l.used.is_none()
            && l.withdrawn.is_none()
            && l.ends.is_some_and(|end| end > now)
            && !invitation_taken(accounts, &l.link_id)
    })
}

/// The reset link with this token that can still be used at `now`.
pub fn live_reset<'a>(links: &'a LinksDoc, token: &str, now: Timestamp) -> Option<&'a Link> {
    let hash = link_token_hash(token);
    links.links.iter().find(|l| {
        l.kind == RESET && l.hash.as_deref() == Some(hash.as_str()) && l.used.is_none() && l.ends.is_some_and(|end| end > now)
    })
}

/// Why [`Instance::first_link`] made no link.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoFirstLink {
    /// There is no administrator to make it for.
    NoAccount,
    /// An account has, or had, a password, or there is more than one account.
    InUse,
    /// The one account is tied to an outside id, and signs in with that.
    Outside,
}

/// What is shown of an invitation: never the token.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct InvitationView {
    pub link_id: String,
    pub name: String,
    pub role: Role,
    pub created: Timestamp,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ends: Option<Timestamp>,
    /// `"live"`, `"used"`, `"ended"` or `"withdrawn"`.
    pub state: &'static str,
    pub grants: Vec<GrantView>,
    /// The groups the account joins; one that no longer exists is left out.
    pub groups: Vec<GroupRef>,
    pub own_library: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub account_ends: Option<Timestamp>,
    /// What the person joining is to a member, when the invitation says.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub relation: Option<RelationView>,
}

/// The relation an invitation carries: the person joining is `kind` of the member `of`.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct RelationView {
    pub kind: String,
    pub of: String,
}

/// A group as an invitation names it.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct GroupRef {
    pub group_id: String,
    pub name: String,
}

/// The invitations as shown, newest first. A grant on a library id no library has is left out.
pub fn invitation_views(
    links: &LinksDoc,
    accounts: &AccountsDoc,
    libraries: &[LibraryDoc],
    now: Timestamp,
) -> Vec<InvitationView> {
    let mut shown: Vec<InvitationView> = links
        .links
        .iter()
        .filter(|l| l.kind == INVITATION)
        .map(|l| {
            let state = if l.used.is_some() || invitation_taken(accounts, &l.link_id) {
                "used"
            } else if l.withdrawn.is_some() {
                "withdrawn"
            } else if l.ends.is_some_and(|end| end <= now) {
                "ended"
            } else {
                "live"
            };
            InvitationView {
                link_id: l.link_id.to_string(),
                name: l.name.clone().unwrap_or_default(),
                role: l.role.unwrap_or(Role::Member),
                created: l.created,
                ends: l.ends,
                state,
                grants: l
                    .grants
                    .iter()
                    .filter_map(|g| {
                        let lib = libraries.iter().find(|lib| lib.library_id == g.library_id)?;
                        Some(GrantView {
                            library: lib.slug.to_string(),
                            level: g.level,
                        })
                    })
                    .collect(),
                groups: l
                    .groups
                    .iter()
                    .filter_map(|id| {
                        let group = accounts.groups.iter().find(|g| &g.group_id == id)?;
                        Some(GroupRef {
                            group_id: group.group_id.to_string(),
                            name: group.name.clone(),
                        })
                    })
                    .collect(),
                own_library: l.own_library,
                account_ends: l.account_ends,
                relation: l.relation.as_ref().map(|r| RelationView {
                    kind: r.kind.clone(),
                    of: r.of.to_string(),
                }),
            }
        })
        .collect();
    // Stable, so that links made in the same second keep the later one first.
    shown.reverse();
    shown.sort_by_key(|a| std::cmp::Reverse(a.created));
    shown
}

/// The invitation's token, only while it is live.
pub fn invitation_token(links: &LinksDoc, accounts: &AccountsDoc, link_id: &LinkId, now: Timestamp) -> Option<String> {
    let link = links.links.iter().find(|l| &l.link_id == link_id && l.kind == INVITATION)?;
    let token = link.token.as_deref()?;
    live_invitation(links, accounts, token, now).map(|l| l.token.clone().unwrap_or_default())
}

/// Why a change was not made. Never an `Err`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkRefusal {
    BadName,
    NoSuchLibrary(String),
    NoSuchGroup,
    /// The member an invitation's relation names does not exist.
    NoSuchMember,
    /// An invitation's relation is not one of the five kinds.
    BadKind,
    BadEnd,
    NoSuchLink,
    NoSuchAccount,
    AccountNotUsable,
    DeadLink,
    /// No `-2` … `-99` is free for a library of one's own.
    NoSlug,
    Account(accounts::Refusal),
}

impl std::fmt::Display for LinkRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LinkRefusal::BadName => {
                f.write_str("a name is 1 to 64 characters, none of them a control character, and not only spaces")
            }
            LinkRefusal::NoSuchLibrary(slug) => write!(f, "no library \"{slug}\""),
            LinkRefusal::NoSuchGroup => f.write_str("there is no such group"),
            LinkRefusal::NoSuchMember => f.write_str("there is no such member"),
            LinkRefusal::BadKind => f.write_str("a relation is parent, partner, sibling, friend or relative"),
            LinkRefusal::BadEnd => f.write_str("an end must be in the future"),
            LinkRefusal::NoSuchLink => f.write_str("there is no such invitation"),
            LinkRefusal::NoSuchAccount => f.write_str("there is no such account"),
            LinkRefusal::AccountNotUsable => f.write_str("that account is disabled, ended or removed"),
            LinkRefusal::DeadLink => {
                f.write_str("this link does not work: it was used, has ended, was taken back or never existed")
            }
            LinkRefusal::NoSlug => f.write_str("no address is free for a library of this name"),
            LinkRefusal::Account(refusal) => refusal.fmt(f),
        }
    }
}

/// An invitation to make. The token is already made, so that the caller can show it.
pub struct NewInvitation {
    pub by: Option<AccountId>,
    pub token: String,
    pub name: String,
    pub role: Role,
    /// Library slug and level.
    pub grants: Vec<(String, Level)>,
    /// The groups the account joins; repeated ids count once.
    pub groups: Vec<GroupId>,
    pub own_library: bool,
    /// Absent: seven days from now.
    pub ends: Option<Timestamp>,
    /// When the account it makes ends.
    pub account_ends: Option<Timestamp>,
    /// What the person joining is to a member: `(kind, of)`; the member must exist.
    pub relation: Option<(String, MemberId)>,
}

/// Never shows the token.
impl std::fmt::Debug for NewInvitation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NewInvitation")
            .field("by", &self.by)
            .field("token", &"<hidden>")
            .field("name", &self.name)
            .field("role", &self.role)
            .field("grants", &self.grants)
            .field("groups", &self.groups)
            .field("own_library", &self.own_library)
            .field("ends", &self.ends)
            .field("account_ends", &self.account_ends)
            .field("relation", &self.relation)
            .finish()
    }
}

/// Joining with an invitation. The password is already hashed, off the writer thread.
pub struct Join {
    pub token: String,
    pub login: String,
    pub name: String,
    pub password_hash: String,
}

/// Never shows the token or the hash.
impl std::fmt::Debug for Join {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Join")
            .field("token", &"<hidden>")
            .field("login", &self.login)
            .field("name", &self.name)
            .field("password_hash", &"<hidden>")
            .finish()
    }
}

/// What joining made.
#[derive(Debug, PartialEq)]
pub struct Joined {
    pub accounts: AccountsDoc,
    pub links: LinksDoc,
    pub account_id: AccountId,
    /// The library of one's own, when this call made it (not when a second try reused it).
    pub library: Option<LibraryDoc>,
    /// The family as written, when the invitation carried a relation.
    pub family: Option<FamilyDoc>,
}

/// The address of a library of one's own, from the login: `.` and `_` become `-`, cut to 29
/// characters, then `-2` … `-99` while that is not a library address or a library has it.
/// `None` when none of those is free.
pub fn library_slug_for(login: &str, taken: &[&str]) -> Option<String> {
    let base: String = login
        .to_ascii_lowercase()
        .chars()
        .map(|c| if c == '.' || c == '_' { '-' } else { c })
        .take(29)
        .collect();
    let free = |s: &str| Slug::parse(s).is_ok() && !taken.contains(&s);
    if free(&base) {
        return Some(base);
    }
    (2..=99).map(|n| format!("{base}-{n}")).find(|s| free(s))
}

fn after(now: Timestamp, secs: i64) -> Timestamp {
    Timestamp::from_unix_seconds(now.unix_seconds() + secs)
}

impl Instance {
    /// The document; `LinksDoc::empty()` when the file does not exist. Works on a read-only instance.
    /// `Err(Error::Damaged("meta/system/links.json cannot be read: <why>"))` when it exists and does not parse.
    pub fn links(&self) -> Result<LinksDoc> {
        let Some(bytes) = self.meta().get_doc(&DocScope::System, LINKS_DOC)? else {
            return Ok(LinksDoc::empty());
        };
        LinksDoc::parse(&bytes).map_err(|e| Error::Damaged(format!("{LINKS_SHOWN} cannot be read: {e}")))
    }

    /// Make an invitation. Refused, in this order: BadName, NoSuchLibrary(slug), NoSuchGroup, BadKind, NoSuchMember, BadEnd.
    pub fn invitation_create(&self, new: NewInvitation) -> Result<std::result::Result<(LinksDoc, LinkId), LinkRefusal>> {
        self.changeable()?;
        let mut doc = self.links()?;
        let now = self.env.clock.now();
        if check_name(&new.name).is_err() {
            return Ok(Err(LinkRefusal::BadName));
        }
        let mut grants: BTreeMap<LibraryId, Grant> = BTreeMap::new();
        for (slug, level) in new.grants {
            let Some(lib) = self.libraries().iter().find(|l| l.slug.as_str() == slug) else {
                return Ok(Err(LinkRefusal::NoSuchLibrary(slug)));
            };
            grants.insert(
                lib.library_id.clone(),
                Grant {
                    library_id: lib.library_id.clone(),
                    level,
                    since: None,
                    extra: BTreeMap::new(),
                },
            );
        }
        let accounts = self.accounts()?;
        let mut groups: Vec<GroupId> = Vec::new();
        for id in new.groups {
            if !accounts.groups.iter().any(|g| g.group_id == id) {
                return Ok(Err(LinkRefusal::NoSuchGroup));
            }
            if !groups.contains(&id) {
                groups.push(id);
            }
        }
        let relation = match new.relation {
            None => None,
            Some((kind, of)) => {
                if !KINDS.contains(&kind.as_str()) {
                    return Ok(Err(LinkRefusal::BadKind));
                }
                if self.family()?.member(&of).is_none() {
                    return Ok(Err(LinkRefusal::NoSuchMember));
                }
                Some(LinkRelation {
                    kind,
                    of,
                    extra: BTreeMap::new(),
                })
            }
        };
        let ends = new.ends.unwrap_or_else(|| after(now, INVITATION_LIFE_S));
        if ends <= now || new.account_ends.is_some_and(|end| end <= now) {
            return Ok(Err(LinkRefusal::BadEnd));
        }
        let link_id = LinkId::from_u128(self.env.new_id());
        let mut link = Link::new(link_id.clone(), INVITATION, now);
        link.by = new.by;
        link.ends = Some(ends);
        link.token = Some(new.token);
        link.name = Some(new.name);
        link.role = Some(new.role);
        link.grants = grants.into_values().collect();
        link.groups = groups;
        link.own_library = new.own_library;
        link.account_ends = new.account_ends;
        link.relation = relation;
        doc.links.push(link);
        self.write_links(&doc)?;
        Ok(Ok((doc, link_id)))
    }

    /// Take an invitation back: its token is erased. Refused: NoSuchLink (no such invitation, or it
    /// was used or taken back already).
    pub fn invitation_withdraw(&self, id: &LinkId) -> Result<std::result::Result<LinksDoc, LinkRefusal>> {
        self.changeable()?;
        let mut doc = self.links()?;
        let now = self.env.clock.now();
        let Some(link) = doc
            .links
            .iter_mut()
            .find(|l| &l.link_id == id && l.kind == INVITATION && l.used.is_none() && l.withdrawn.is_none())
        else {
            return Ok(Err(LinkRefusal::NoSuchLink));
        };
        link.withdrawn = Some(now);
        link.token = None;
        self.write_links(&doc)?;
        Ok(Ok(doc))
    }

    /// A new id for a collect link, from the instance's id source.
    pub fn new_link_id(&self) -> LinkId {
        LinkId::from_u128(self.env.new_id())
    }

    /// Keep the token of a collect link on `album_id` while the link is live, so that a writer can
    /// read it again. The journal's record of the link never holds it. Written before the record
    /// `album.collect`, so that a link the journal knows always has its token.
    pub fn collect_token_put(&self, link_id: &LinkId, album_id: &str, token: String) -> Result<LinksDoc> {
        self.changeable()?;
        let mut doc = self.links()?;
        let now = self.env.clock.now();
        doc.links.retain(|l| &l.link_id != link_id);
        let mut link = Link::new(link_id.clone(), COLLECT, now);
        link.token = Some(token);
        link.album_id = Some(album_id.to_owned());
        doc.links.push(link);
        self.write_links(&doc)?;
        Ok(doc)
    }

    /// Forget the token of a collect link that was removed (or never became one). Writes nothing
    /// when the document holds no token for it.
    pub fn collect_token_erase(&self, link_id: &LinkId) -> Result<LinksDoc> {
        self.changeable()?;
        let mut doc = self.links()?;
        let now = self.env.clock.now();
        let Some(link) = doc
            .links
            .iter_mut()
            .find(|l| &l.link_id == link_id && l.kind == COLLECT && l.token.is_some())
        else {
            return Ok(doc);
        };
        link.token = None;
        link.withdrawn = Some(now);
        self.write_links(&doc)?;
        Ok(doc)
    }

    /// Make a reset link for an account; only the hash of its token is stored.
    /// Refused: NoSuchAccount, AccountNotUsable, Account(Outside).
    pub fn reset_create(
        &self,
        account: &AccountId,
        by: Option<AccountId>,
        token_hash: String,
    ) -> Result<std::result::Result<(LinksDoc, LinkId), LinkRefusal>> {
        self.writable()?;
        let mut doc = self.links()?;
        let accounts = self.accounts()?;
        let now = self.env.clock.now();
        let Some(found) = accounts.accounts.iter().find(|a| &a.account_id == account) else {
            return Ok(Err(LinkRefusal::NoSuchAccount));
        };
        if !usable(found, now) {
            return Ok(Err(LinkRefusal::AccountNotUsable));
        }
        if found.is_outside() {
            return Ok(Err(LinkRefusal::Account(Refusal::Outside)));
        }
        let link = self.reset_link(account, by, token_hash, now);
        let link_id = link.link_id.clone();
        doc.links.push(link);
        self.write_links(&doc)?;
        Ok(Ok((doc, link_id)))
    }

    /// Make the reset link with which the first administrator sets their first password. It is for a
    /// server that nobody has ever logged in to, which the account document says: its one account has
    /// never had a password. (Sessions are a cache, and say nothing once they are lost.) A link made
    /// before this one stops working, so that one that was sent twice cannot set the password again.
    /// Answers when the link ends too.
    pub fn first_link(&self, token_hash: String) -> Result<std::result::Result<(LinksDoc, Timestamp), NoFirstLink>> {
        self.writable()?;
        let accounts = self.accounts()?.accounts;
        let account = match accounts.as_slice() {
            [] => return Ok(Err(NoFirstLink::NoAccount)),
            [only] if only.proof() == Proof::Unset => only,
            [only] if only.is_outside() => return Ok(Err(NoFirstLink::Outside)),
            _ => return Ok(Err(NoFirstLink::InUse)),
        };
        let now = self.env.clock.now();
        if account.role != Role::Administrator || !usable(account, now) {
            return Ok(Err(NoFirstLink::NoAccount));
        }
        let mut doc = self.links()?;
        doc.links
            .retain(|l| l.kind != RESET || l.account_id.as_ref() != Some(&account.account_id));
        doc.links.push(self.reset_link(&account.account_id, None, token_hash, now));
        self.write_links(&doc)?;
        Ok(Ok((doc, after(now, RESET_LIFE_S))))
    }

    fn reset_link(&self, account: &AccountId, by: Option<AccountId>, token_hash: String, now: Timestamp) -> Link {
        let mut link = Link::new(LinkId::from_u128(self.env.new_id()), RESET, now);
        link.by = by;
        link.ends = Some(after(now, RESET_LIFE_S));
        link.hash = Some(token_hash);
        link.account_id = Some(account.clone());
        link
    }

    /// Set the password of the account a reset link is for, once. Refused: DeadLink, Account(why).
    ///
    /// The link is marked used first and the password set second: a crash between the two leaves
    /// the password as it was, and the person asks for another link. A link never works twice.
    pub fn reset_use(
        &self,
        token: &str,
        password_hash: String,
    ) -> Result<std::result::Result<(AccountsDoc, LinksDoc, AccountId), LinkRefusal>> {
        self.writable()?;
        let mut links = self.links()?;
        let accounts = self.accounts()?;
        let now = self.env.clock.now();
        let Some(link) = live_reset(&links, token, now) else {
            return Ok(Err(LinkRefusal::DeadLink));
        };
        let link_id = link.link_id.clone();
        let Some(account_id) = link.account_id.clone() else {
            return Ok(Err(LinkRefusal::DeadLink));
        };
        let Some(account) = accounts
            .accounts
            .iter()
            .find(|a| a.account_id == account_id && usable(a, now))
        else {
            return Ok(Err(LinkRefusal::DeadLink));
        };
        // Tied since the link was made. Asked before the link is marked used, so that it is refused each time.
        if account.is_outside() {
            return Ok(Err(LinkRefusal::Account(Refusal::Outside)));
        }
        if let Some(link) = links.links.iter_mut().find(|l| l.link_id == link_id) {
            link.used = Some(now);
        }
        self.write_links(&links)?;
        let change = AccountChange {
            password_hash: Some(password_hash),
            ..Default::default()
        };
        match self.account_change(&account_id, change)? {
            Ok(accounts) => Ok(Ok((accounts, links, account_id))),
            Err(refusal) => Ok(Err(LinkRefusal::Account(refusal))),
        }
    }

    /// Erase the token of every invitation that has ended and drop every link that was used, taken
    /// back or ended more than `KEEP_S` ago. Writes only when something changed.
    pub fn links_tidy(&self) -> Result<Option<LinksDoc>> {
        self.writable()?;
        let mut doc = self.links()?;
        let now = self.env.clock.now();
        let before = doc.clone();
        for link in &mut doc.links {
            if link.kind == INVITATION && link.token.is_some() && link.ends.is_some_and(|end| end <= now) {
                link.token = None;
            }
            // A collect link's token goes with the link: once the index has it removed (its album
            // deleted, say), or when the journal never got it a day after it was made (a crash
            // between keeping the token and recording `album.collect`).
            if link.kind == COLLECT && link.token.is_some() {
                let gone = match fotela_index::collect_link(self.index().conn(), link.link_id.as_str())? {
                    Some(row) => row.removed,
                    None => link.created.unix_seconds() + ORPHAN_S <= now.unix_seconds(),
                };
                if gone {
                    link.token = None;
                    link.withdrawn.get_or_insert(now);
                }
            }
        }
        doc.links.retain(|l| {
            let over = [l.used, l.withdrawn, l.ends.filter(|end| *end <= now)]
                .into_iter()
                .flatten()
                .min();
            !over.is_some_and(|t| t.unix_seconds() + KEEP_S <= now.unix_seconds())
        });
        if doc == before {
            return Ok(None);
        }
        self.write_links(&doc)?;
        Ok(Some(doc))
    }

    /// Make the account a live invitation is for, and the library of its own when the invitation
    /// says so. Refused, writing nothing: DeadLink, Account(BadLogin | BadName | BadPassword |
    /// LoginTaken | FirstMustBeAdministrator), NoSlug.
    ///
    /// Written in this order: the library, its id on the invitation, the account (carrying the
    /// invitation's id), the family member and fact, the invitation used. A crash after the second leaves a library the
    /// next try reuses; after the third, an account whose invitation `live_invitation` no longer
    /// answers, so the invitation counts as used. A crash between making the library and
    /// recording it leaves an empty library, which only administrators see. A crash after the
    /// account and before the fact leaves an account without its relation: the invitation counts as
    /// used, and the administrator adds the fact by hand. A fact the checks refuse (the member it
    /// names is gone) is skipped and the join goes on.
    pub fn join(&mut self, join: Join) -> Result<std::result::Result<Joined, LinkRefusal>> {
        self.changeable()?;
        let mut links = self.links()?;
        let accounts = self.accounts()?;
        let now = self.env.clock.now();
        let Some(link) = live_invitation(&links, &accounts, &join.token, now) else {
            return Ok(Err(LinkRefusal::DeadLink));
        };
        let link = link.clone();
        let login = match check_login(&join.login) {
            Ok(login) => login,
            Err(refusal) => return Ok(Err(LinkRefusal::Account(refusal))),
        };
        if let Err(refusal) = check_name(&join.name) {
            return Ok(Err(LinkRefusal::Account(refusal)));
        }
        let join_name = join.name.clone();
        if !join.password_hash.starts_with("$argon2id$") {
            return Ok(Err(LinkRefusal::Account(accounts::Refusal::BadPassword)));
        }
        if accounts.accounts.iter().any(|a| a.login.to_ascii_lowercase() == login) {
            return Ok(Err(LinkRefusal::Account(accounts::Refusal::LoginTaken)));
        }
        let role = link.role.unwrap_or(Role::Member);
        if accounts.accounts.is_empty() && role == Role::Member {
            return Ok(Err(LinkRefusal::Account(accounts::Refusal::FirstMustBeAdministrator)));
        }

        let mut own: Option<LibraryId> = None;
        let mut made: Option<LibraryDoc> = None;
        if link.own_library {
            let recorded = link
                .library_id
                .as_ref()
                .filter(|id| self.libraries().iter().any(|l| &l.library_id == *id));
            if let Some(id) = recorded {
                own = Some(id.clone());
            } else {
                let taken: Vec<&str> = self.libraries().iter().map(|l| l.slug.as_str()).collect();
                let Some(slug) = library_slug_for(&login, &taken) else {
                    return Ok(Err(LinkRefusal::NoSlug));
                };
                let library = self.create_library(&slug, Some(&join.name))?;
                failpoint::hit("join.library_made");
                if let Some(l) = links.links.iter_mut().find(|l| l.link_id == link.link_id) {
                    l.library_id = Some(library.library_id.clone());
                }
                self.write_links(&links)?;
                failpoint::hit("join.library_recorded");
                own = Some(library.library_id.clone());
                made = Some(library);
            }
        }

        let mut grants: BTreeMap<LibraryId, Grant> = link.grants.iter().map(|g| (g.library_id.clone(), g.clone())).collect();
        if let Some(id) = &own {
            let extra = grants.remove(id).map(|g| g.extra).unwrap_or_default();
            grants.insert(
                id.clone(),
                Grant {
                    library_id: id.clone(),
                    level: Level::Owner,
                    since: None,
                    extra,
                },
            );
        }
        let new = NewAccount {
            login,
            name: join.name,
            role,
            password_hash: join.password_hash,
        };
        let (accounts, account_id) = match self.account_invited(
            new,
            grants.into_values().collect(),
            link.groups.clone(),
            link.account_ends,
            link.link_id.clone(),
        )? {
            Ok(done) => done,
            Err(refusal) => return Ok(Err(LinkRefusal::Account(refusal))),
        };
        failpoint::hit("join.account_written");

        let mut family = None;
        if let Some(relation) = &link.relation {
            let (mut doc, member) = self.family_own_member(&account_id, &join_name)?;
            // The new member is `kind` of the one named: "Wei is `of`'s parent".
            if let Ok(with_fact) = self.family_fact_add(&relation.kind, &member, &relation.of)? {
                doc = with_fact;
            }
            family = Some(doc);
            failpoint::hit("join.family_written");
        }

        if let Some(l) = links.links.iter_mut().find(|l| l.link_id == link.link_id) {
            l.used = Some(now);
            l.token = None;
        }
        self.write_links(&links)?;
        Ok(Ok(Joined {
            accounts,
            links,
            account_id,
            library: made,
            family,
        }))
    }

    fn write_links(&self, doc: &LinksDoc) -> Result<()> {
        self.meta().put_doc(&DocScope::System, LINKS_DOC, &doc.to_bytes())?;
        Ok(())
    }
}

//! One-time links: the invitations an administrator makes and the reset links that set a password
//! once, kept in `meta/system/links.json` (OpenSpec change `family-and-friends`).
//!
//! A refusal is a [`LinkRefusal`] inside `Ok`, never an `Err`: an `Err` from a closure given to
//! `Writer::run` stops the server's writer for good. A link's token never enters a log, a `Debug`
//! print, an error message or the journal; an invitation's is stored so that it can be shown
//! again while the link is live, a reset link's only as a hash.

use crate::accounts::{self, AccountChange, check_name, device_token_hash, usable};
use crate::{Error, Instance, Result};
use fotela_protocol::links::{INVITATION, Link, LinksDoc, RESET};
use fotela_protocol::{AccountId, AccountsDoc, Grant, Level, LibraryDoc, LibraryId, LinkId, Role, Timestamp};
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
    pub own_library: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub account_ends: Option<Timestamp>,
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
                own_library: l.own_library,
                account_ends: l.account_ends,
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
    BadEnd,
    NoSuchLink,
    NoSuchAccount,
    AccountNotUsable,
    DeadLink,
    Account(accounts::Refusal),
}

impl std::fmt::Display for LinkRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LinkRefusal::BadName => {
                f.write_str("a name is 1 to 64 characters, none of them a control character, and not only spaces")
            }
            LinkRefusal::NoSuchLibrary(slug) => write!(f, "no library \"{slug}\""),
            LinkRefusal::BadEnd => f.write_str("an end must be in the future"),
            LinkRefusal::NoSuchLink => f.write_str("there is no such invitation"),
            LinkRefusal::NoSuchAccount => f.write_str("there is no such account"),
            LinkRefusal::AccountNotUsable => f.write_str("that account is disabled, ended or removed"),
            LinkRefusal::DeadLink => {
                f.write_str("this link does not work: it was used, has ended, was taken back or never existed")
            }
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
    pub own_library: bool,
    /// Absent: seven days from now.
    pub ends: Option<Timestamp>,
    /// When the account it makes ends.
    pub account_ends: Option<Timestamp>,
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
            .field("own_library", &self.own_library)
            .field("ends", &self.ends)
            .field("account_ends", &self.account_ends)
            .finish()
    }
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

    /// Make an invitation. Refused, in this order: BadName, NoSuchLibrary(slug), BadEnd.
    pub fn invitation_create(&self, new: NewInvitation) -> Result<std::result::Result<(LinksDoc, LinkId), LinkRefusal>> {
        self.writable()?;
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
                    extra: BTreeMap::new(),
                },
            );
        }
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
        link.own_library = new.own_library;
        link.account_ends = new.account_ends;
        doc.links.push(link);
        self.write_links(&doc)?;
        Ok(Ok((doc, link_id)))
    }

    /// Take an invitation back: its token is erased. Refused: NoSuchLink (no such invitation, or it
    /// was used or taken back already).
    pub fn invitation_withdraw(&self, id: &LinkId) -> Result<std::result::Result<LinksDoc, LinkRefusal>> {
        self.writable()?;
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

    /// Make a reset link for an account; only the hash of its token is stored.
    /// Refused: NoSuchAccount, AccountNotUsable.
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
        let link_id = LinkId::from_u128(self.env.new_id());
        let mut link = Link::new(link_id.clone(), RESET, now);
        link.by = by;
        link.ends = Some(after(now, RESET_LIFE_S));
        link.hash = Some(token_hash);
        link.account_id = Some(account.clone());
        doc.links.push(link);
        self.write_links(&doc)?;
        Ok(Ok((doc, link_id)))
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
        if !accounts.accounts.iter().any(|a| a.account_id == account_id && usable(a, now)) {
            return Ok(Err(LinkRefusal::DeadLink));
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

    fn write_links(&self, doc: &LinksDoc) -> Result<()> {
        self.meta().put_doc(&DocScope::System, LINKS_DOC, &doc.to_bytes())?;
        Ok(())
    }
}

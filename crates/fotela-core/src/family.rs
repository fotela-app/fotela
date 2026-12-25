//! The family: members and the facts that relate them, kept in `meta/system/family.json`
//! (OpenSpec change `family-and-friends`, design decision 6).
//!
//! A refusal is a [`FamilyRefusal`] inside `Ok`, never an `Err`: an `Err` from a closure given to
//! `Writer::run` stops the server's writer for good. Who may make a change is the caller's to
//! decide, with [`may_change_fact`], [`may_change_member`] and [`readable`]; the changes here take
//! what the server decided. What one member is to another is worked out by [`relation_to`] from the
//! facts and never stored.

use crate::accounts::check_name;
use crate::{Error, Instance, Result};
use fotela_protocol::family::{
    FRIEND, FamilyDoc, KINDS, Member, PARENT, PARTNER, Picture, RELATIVE, RENAME_SELF, Relation, SIBLING,
};
use fotela_protocol::{AccountId, AccountsDoc, MemberId};
use fotela_store::DocScope;
use std::collections::BTreeSet;

/// The document's name, given to `put_doc` / `get_doc` with `DocScope::System`.
pub const FAMILY_DOC: &str = "family.json";
/// How messages and `verify` name it for a person. Never used to open anything.
pub const FAMILY_SHOWN: &str = "meta/system/family.json";

/// Why a change was not made. Never an `Err`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FamilyRefusal {
    BadName,
    NoSuchMember,
    SelfRelation,
    OwnAncestor,
    BadKind,
    BadGender,
    NotYours,
    HasAccount,
    BadPicture,
}

impl std::fmt::Display for FamilyRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            FamilyRefusal::BadName => "a name is 1 to 64 characters, none of them a control character, and not only spaces",
            FamilyRefusal::NoSuchMember => "there is no such member",
            FamilyRefusal::SelfRelation => "a member cannot be related to themselves",
            FamilyRefusal::OwnAncestor => "this would make a member their own ancestor",
            FamilyRefusal::BadKind => "this is not a kind of relation",
            FamilyRefusal::BadGender => "gender is female, male or left out",
            FamilyRefusal::NotYours => "this concerns other people",
            FamilyRefusal::HasAccount => "a member with an account is not removed",
            FamilyRefusal::BadPicture => "the picture is not a face of a library here",
        })
    }
}

/// Who asks: an administrator, or a member's account with the member it has (if any yet).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Actor {
    Administrator,
    Member(Option<MemberId>),
}

// ---- what the facts say ----------------------------------------------------------------------

fn parents_of(doc: &FamilyDoc, x: &MemberId) -> BTreeSet<MemberId> {
    doc.relations
        .iter()
        .filter(|r| r.kind == PARENT && &r.b == x)
        .map(|r| r.a.clone())
        .collect()
}

fn children_of(doc: &FamilyDoc, x: &MemberId) -> BTreeSet<MemberId> {
    doc.relations
        .iter()
        .filter(|r| r.kind == PARENT && &r.a == x)
        .map(|r| r.b.clone())
        .collect()
}

/// The other end of every symmetric fact of `kind` that has `x` at one end.
fn joined_by(doc: &FamilyDoc, kind: &str, x: &MemberId) -> BTreeSet<MemberId> {
    doc.relations
        .iter()
        .filter(|r| r.kind == kind)
        .filter_map(|r| {
            if &r.a == x {
                Some(r.b.clone())
            } else if &r.b == x {
                Some(r.a.clone())
            } else {
                None
            }
        })
        .collect()
}

fn partners_of(doc: &FamilyDoc, x: &MemberId) -> BTreeSet<MemberId> {
    joined_by(doc, PARTNER, x)
}

/// Siblings by a fact, and members that share a parent with `x`.
fn siblings_of(doc: &FamilyDoc, x: &MemberId) -> BTreeSet<MemberId> {
    let mut out = joined_by(doc, SIBLING, x);
    for parent in parents_of(doc, x) {
        out.extend(children_of(doc, &parent));
    }
    out.remove(x);
    out
}

fn all<F: Fn(&MemberId) -> BTreeSet<MemberId>>(of: &BTreeSet<MemberId>, f: F) -> BTreeSet<MemberId> {
    of.iter().flat_map(&f).collect()
}

fn one(x: &MemberId) -> BTreeSet<MemberId> {
    BTreeSet::from([x.clone()])
}

/// `x` and everyone joined to it through `parent`, `partner`, `sibling` and `relative` facts, at any distance.
fn family_component(doc: &FamilyDoc, x: &MemberId) -> BTreeSet<MemberId> {
    let mut seen = one(x);
    let mut todo = vec![x.clone()];
    while let Some(at) = todo.pop() {
        for r in &doc.relations {
            if !matches!(r.kind.as_str(), PARENT | PARTNER | SIBLING | RELATIVE) {
                continue;
            }
            let next = if r.a == at {
                &r.b
            } else if r.b == at {
                &r.a
            } else {
                continue;
            };
            if seen.insert(next.clone()) {
                todo.push(next.clone());
            }
        }
    }
    seen
}

/// Every ancestor of `x` (parents, their parents …).
fn ancestors_of(doc: &FamilyDoc, x: &MemberId) -> BTreeSet<MemberId> {
    let mut seen = BTreeSet::new();
    let mut todo = vec![x.clone()];
    while let Some(at) = todo.pop() {
        for p in parents_of(doc, &at) {
            if seen.insert(p.clone()) {
                todo.push(p);
            }
        }
    }
    seen
}

/// The key of what `other` is to `viewer`: `parent`, `child`, `partner`, `sibling`, `grandparent`,
/// `grandchild`, `parent_in_law`, `child_in_law`, `sibling_in_law`, `aunt_uncle`, `niece_nephew`,
/// `cousin`, `relative` or `friend`; `None` when the facts join them in none of these ways. The
/// first that holds, in that order, wins. The words are the client's, chosen with `other`'s gender.
pub fn relation_to(doc: &FamilyDoc, viewer: &MemberId, other: &MemberId) -> Option<&'static str> {
    if viewer == other {
        return None;
    }
    let parents = parents_of(doc, viewer);
    let children = children_of(doc, viewer);
    let partners = partners_of(doc, viewer);
    let siblings = siblings_of(doc, viewer);
    let tests: [(&'static str, BTreeSet<MemberId>); 12] = [
        ("parent", parents.clone()),
        ("child", children.clone()),
        ("partner", partners.clone()),
        ("sibling", siblings.clone()),
        ("grandparent", all(&parents, |p| parents_of(doc, p))),
        ("grandchild", all(&children, |c| children_of(doc, c))),
        ("parent_in_law", all(&partners, |p| parents_of(doc, p))),
        ("child_in_law", all(&children, |c| partners_of(doc, c))),
        (
            "sibling_in_law",
            all(&partners, |p| siblings_of(doc, p))
                .union(&all(&siblings, |s| partners_of(doc, s)))
                .cloned()
                .collect(),
        ),
        ("aunt_uncle", all(&parents, |p| siblings_of(doc, p))),
        ("niece_nephew", all(&siblings, |s| children_of(doc, s))),
        (
            "cousin",
            all(&all(&parents, |p| siblings_of(doc, p)), |u| children_of(doc, u)),
        ),
    ];
    for (key, set) in tests {
        if set.contains(other) {
            return Some(key);
        }
    }
    if joined_by(doc, RELATIVE, viewer).contains(other) || family_component(doc, viewer).contains(other) {
        return Some("relative");
    }
    if joined_by(doc, FRIEND, viewer).contains(other) {
        return Some("friend");
    }
    None
}

// ---- who may ---------------------------------------------------------------------------------

fn connected(doc: &FamilyDoc, me: &MemberId, other: &MemberId) -> bool {
    family_component(doc, me).contains(other) || joined_by(doc, FRIEND, me).contains(other)
}

fn has_account(doc: &FamilyDoc, id: &MemberId) -> bool {
    doc.member(id).is_some_and(|m| m.account_id.is_some())
}

/// Whether the actor may add or remove the fact between `a` and `b`: an administrator; the actor's
/// own member at one end; or, when every other end has no account, each is joined to the actor's
/// member by a family path or a friend fact.
pub fn may_change_fact(doc: &FamilyDoc, actor: &Actor, a: &MemberId, b: &MemberId) -> bool {
    let me = match actor {
        Actor::Administrator => return true,
        Actor::Member(Some(me)) => me,
        Actor::Member(None) => return false,
    };
    if me == a || me == b {
        return true;
    }
    [a, b]
        .into_iter()
        .all(|end| doc.member(end).is_some() && !has_account(doc, end) && connected(doc, me, end))
}

/// Whether the actor may change `member`: an administrator; the actor's own member (its gender,
/// `rename` and picture only: the name of a member with an account is the account's); or a member
/// without an account that has a fact with the actor's member.
pub fn may_change_member(doc: &FamilyDoc, actor: &Actor, member: &MemberId) -> bool {
    let me = match actor {
        Actor::Administrator => return true,
        Actor::Member(Some(me)) => me,
        Actor::Member(None) => return false,
    };
    if me == member {
        return true;
    }
    doc.member(member).is_some()
        && !has_account(doc, member)
        && doc
            .relations
            .iter()
            .any(|r| (&r.a == me && &r.b == member) || (&r.b == me && &r.a == member))
}

/// The members the actor may see: all for an administrator; otherwise its own member, everyone
/// joined to it through family facts at any distance, its direct friends (not followed further)
/// and `also` (the members linked to persons of libraries the account can read).
pub fn readable(doc: &FamilyDoc, actor: &Actor, also: &[MemberId]) -> BTreeSet<MemberId> {
    let me = match actor {
        Actor::Administrator => return doc.members.iter().map(|m| m.member_id.clone()).collect(),
        Actor::Member(me) => me,
    };
    let mut out: BTreeSet<MemberId> = also.iter().cloned().collect();
    if let Some(me) = me {
        out.extend(family_component(doc, me));
        out.extend(joined_by(doc, FRIEND, me));
    }
    out
}

// ---- what is shown ---------------------------------------------------------------------------

/// A member as shown. Never a login.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct MemberView {
    pub member_id: MemberId,
    pub name: String,
    pub has_account: bool,
    /// The account the member is, while that account exists and is not removed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub account_id: Option<AccountId>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gender: Option<String>,
    pub memorial: bool,
    /// Only the member's own account may rename the persons linked to it.
    pub rename_self: bool,
    /// A face is chosen as its picture.
    pub has_picture: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub relation: Option<&'static str>,
}

/// The members in `shown`, in the document's order. A member with an account has the account's name
/// (a removed account keeps its name, and then `has_account` is false). `relation` is what the
/// member is to `viewer`.
pub fn member_views(
    doc: &FamilyDoc,
    accounts: &AccountsDoc,
    viewer: Option<&MemberId>,
    shown: &BTreeSet<MemberId>,
) -> Vec<MemberView> {
    doc.members
        .iter()
        .filter(|m| shown.contains(&m.member_id))
        .map(|m| {
            let account = m
                .account_id
                .as_ref()
                .and_then(|id| accounts.accounts.iter().find(|a| &a.account_id == id));
            MemberView {
                member_id: m.member_id.clone(),
                name: account.map_or_else(|| m.name.clone(), |a| a.name.clone()),
                has_account: account.is_some_and(|a| !a.removed),
                account_id: account.filter(|a| !a.removed).map(|a| a.account_id.clone()),
                gender: m.gender.clone(),
                memorial: m.memorial,
                rename_self: m.rename.as_deref() == Some(RENAME_SELF),
                has_picture: m.picture.is_some(),
                relation: viewer.and_then(|v| relation_to(doc, v, &m.member_id)),
            }
        })
        .collect()
}

// ---- changes ---------------------------------------------------------------------------------

/// What to change in one member; `None` leaves a field as it is.
#[derive(Debug, Clone, Default)]
pub struct MemberChange {
    pub name: Option<String>,
    /// `Some(None)` takes the gender away.
    pub gender: Option<Option<String>>,
    pub memorial: Option<bool>,
    /// `Some(true)` sets `rename` to `self`, `Some(false)` takes it away.
    pub rename_self: Option<bool>,
    /// `Some(None)` takes the picture away.
    pub picture: Option<Option<Picture>>,
}

fn check_gender(gender: &Option<String>) -> std::result::Result<(), FamilyRefusal> {
    match gender.as_deref() {
        None | Some("female") | Some("male") => Ok(()),
        Some(_) => Err(FamilyRefusal::BadGender),
    }
}

fn check_fact(doc: &FamilyDoc, kind: &str, a: &MemberId, b: &MemberId) -> std::result::Result<(), FamilyRefusal> {
    if !KINDS.contains(&kind) {
        return Err(FamilyRefusal::BadKind);
    }
    if doc.member(a).is_none() || doc.member(b).is_none() {
        return Err(FamilyRefusal::NoSuchMember);
    }
    if a == b {
        return Err(FamilyRefusal::SelfRelation);
    }
    // `a` is to be `b`'s parent: refused when `b` is already `a`'s ancestor.
    if kind == PARENT && ancestors_of(doc, a).contains(b) {
        return Err(FamilyRefusal::OwnAncestor);
    }
    Ok(())
}

impl Instance {
    /// The document; `FamilyDoc::empty()` when the file does not exist. Works on a read-only instance.
    /// `Err(Error::Damaged("meta/system/family.json cannot be read: <why>"))` when it exists and does not parse.
    pub fn family(&self) -> Result<FamilyDoc> {
        let Some(bytes) = self.meta().get_doc(&DocScope::System, FAMILY_DOC)? else {
            return Ok(FamilyDoc::empty());
        };
        FamilyDoc::parse(&bytes).map_err(|e| Error::Damaged(format!("{FAMILY_SHOWN} cannot be read: {e}")))
    }

    /// The member whose `account_id` is `account`, made with `name` when there is none yet.
    pub fn family_own_member(&self, account: &AccountId, name: &str) -> Result<(FamilyDoc, MemberId)> {
        self.changeable()?;
        let mut doc = self.family()?;
        if let Some(found) = doc.member_of(account) {
            let id = found.member_id.clone();
            return Ok((doc, id));
        }
        let id = MemberId::from_u128(self.env.new_id());
        let mut member = Member::new(id.clone(), name);
        member.account_id = Some(account.clone());
        doc.members.push(member);
        self.write_family(&doc)?;
        Ok((doc, id))
    }

    /// Add a member without an account. Refused, in this order: BadName, BadGender.
    pub fn family_member_create(
        &self,
        name: String,
        gender: Option<String>,
    ) -> Result<std::result::Result<(FamilyDoc, MemberId), FamilyRefusal>> {
        self.changeable()?;
        let mut doc = self.family()?;
        if check_name(&name).is_err() {
            return Ok(Err(FamilyRefusal::BadName));
        }
        if let Err(refusal) = check_gender(&gender) {
            return Ok(Err(refusal));
        }
        let id = MemberId::from_u128(self.env.new_id());
        let mut member = Member::new(id.clone(), &name);
        member.gender = gender;
        doc.members.push(member);
        self.write_family(&doc)?;
        Ok(Ok((doc, id)))
    }

    /// Change one member. Refused, in this order, writing nothing: NoSuchMember, HasAccount (a
    /// name for a member with an account), BadName, BadGender, BadPicture (a library this
    /// instance does not have).
    pub fn family_member_change(
        &self,
        id: &MemberId,
        change: MemberChange,
    ) -> Result<std::result::Result<FamilyDoc, FamilyRefusal>> {
        self.changeable()?;
        let mut doc = self.family()?;
        let Some(member) = doc.members.iter_mut().find(|m| &m.member_id == id) else {
            return Ok(Err(FamilyRefusal::NoSuchMember));
        };
        if let Some(name) = change.name {
            if member.account_id.is_some() {
                return Ok(Err(FamilyRefusal::HasAccount));
            }
            if check_name(&name).is_err() {
                return Ok(Err(FamilyRefusal::BadName));
            }
            member.name = name;
        }
        if let Some(gender) = change.gender {
            if let Err(refusal) = check_gender(&gender) {
                return Ok(Err(refusal));
            }
            member.gender = gender;
        }
        if let Some(picture) = change.picture {
            if let Some(p) = &picture
                && !self.libraries().iter().any(|l| l.library_id == p.library_id)
            {
                return Ok(Err(FamilyRefusal::BadPicture));
            }
            member.picture = picture;
        }
        if let Some(memorial) = change.memorial {
            member.memorial = memorial;
        }
        if let Some(own) = change.rename_self {
            member.rename = own.then(|| RENAME_SELF.to_owned());
        }
        self.write_family(&doc)?;
        Ok(Ok(doc))
    }

    /// Remove a member and the facts that name it. Refused: NoSuchMember, HasAccount.
    pub fn family_member_remove(&self, id: &MemberId) -> Result<std::result::Result<FamilyDoc, FamilyRefusal>> {
        self.changeable()?;
        let mut doc = self.family()?;
        let Some(member) = doc.member(id) else {
            return Ok(Err(FamilyRefusal::NoSuchMember));
        };
        if member.account_id.is_some() {
            return Ok(Err(FamilyRefusal::HasAccount));
        }
        doc.members.retain(|m| &m.member_id != id);
        doc.relations.retain(|r| &r.a != id && &r.b != id);
        self.write_family(&doc)?;
        Ok(Ok(doc))
    }

    /// State a fact. Refused, in this order: BadKind, NoSuchMember, SelfRelation, OwnAncestor. A
    /// fact already there is answered `Ok` and nothing is written.
    pub fn family_fact_add(
        &self,
        kind: &str,
        a: &MemberId,
        b: &MemberId,
    ) -> Result<std::result::Result<FamilyDoc, FamilyRefusal>> {
        self.changeable()?;
        let mut doc = self.family()?;
        if let Err(refusal) = check_fact(&doc, kind, a, b) {
            return Ok(Err(refusal));
        }
        let fact = Relation::new(kind, a.clone(), b.clone());
        if doc.relations.iter().any(|r| r.same_fact(&fact)) {
            return Ok(Ok(doc));
        }
        doc.relations.push(fact);
        self.write_family(&doc)?;
        Ok(Ok(doc))
    }

    /// Take a fact back. Refused: BadKind, NoSuchMember. A fact that is not there is answered `Ok`
    /// and nothing is written.
    pub fn family_fact_remove(
        &self,
        kind: &str,
        a: &MemberId,
        b: &MemberId,
    ) -> Result<std::result::Result<FamilyDoc, FamilyRefusal>> {
        self.changeable()?;
        let mut doc = self.family()?;
        if !KINDS.contains(&kind) {
            return Ok(Err(FamilyRefusal::BadKind));
        }
        if doc.member(a).is_none() || doc.member(b).is_none() {
            return Ok(Err(FamilyRefusal::NoSuchMember));
        }
        let fact = Relation::new(kind, a.clone(), b.clone());
        let before = doc.relations.len();
        doc.relations.retain(|r| !r.same_fact(&fact));
        if doc.relations.len() != before {
            self.write_family(&doc)?;
        }
        Ok(Ok(doc))
    }

    fn write_family(&self, doc: &FamilyDoc) -> Result<()> {
        self.meta().put_doc(&DocScope::System, FAMILY_DOC, &doc.to_bytes())?;
        Ok(())
    }
}

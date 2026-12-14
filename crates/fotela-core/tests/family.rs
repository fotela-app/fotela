//! The family document: what one member is to another, the checks on a fact, who may change and
//! read, and that only a document that can be read counts as one.

use crate::common;
use common::*;
use fotela_core::accounts::{NewAccount, PasswordCost, hash_password};
use fotela_core::family::{
    Actor, FamilyRefusal, MemberChange, may_change_fact, may_change_member, member_views, readable, relation_to,
};
use fotela_core::{Error, Instance};
use fotela_protocol::family::{FRIEND, FamilyDoc, Member, PARENT, PARTNER, RELATIVE, SIBLING};
use fotela_protocol::{AccountId, MemberId, Role};
use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;

const CHEAP: PasswordCost = PasswordCost {
    memory_kib: 64,
    passes: 1,
};

fn m(n: u128) -> MemberId {
    MemberId::from_u128(n)
}

fn doc_path(sb: &Sandbox) -> PathBuf {
    sb.data().join("meta/system/family.json")
}

fn on_disk(sb: &Sandbox) -> Option<Vec<u8>> {
    fs::read(doc_path(sb)).ok()
}

/// A document of members 1 to 6 and the given facts, with or without genders.
fn doc(facts: &[(&str, u128, u128)], genders: bool) -> FamilyDoc {
    let mut out = FamilyDoc::empty();
    for n in 1..=6u128 {
        let mut member = Member::new(m(n), &format!("Member {n}"));
        if genders {
            member.gender = Some(if n % 2 == 0 { "female" } else { "male" }.into());
        }
        out.members.push(member);
    }
    for (kind, a, b) in facts {
        out.relations.push(fotela_protocol::family::Relation::new(kind, m(*a), m(*b)));
    }
    out
}

fn account(inst: &Instance, login: &str, role: Role) -> AccountId {
    let new = NewAccount {
        login: login.into(),
        name: login.into(),
        role,
        password_hash: hash_password("a good password", CHEAP).unwrap(),
    };
    inst.account_create(new).unwrap().unwrap().1
}

fn person(inst: &Instance, name: &str) -> MemberId {
    inst.family_member_create(name.into(), None).unwrap().unwrap().1
}

#[test]
fn what_one_member_is_to_another_follows_from_the_facts_in_both_directions() {
    #[rustfmt::skip]
    type Case<'a> = (Vec<(&'a str, u128, u128)>, u128, u128, Option<&'a str>);
    let table: Vec<Case> = vec![
        (vec![(PARENT, 2, 1)], 1, 2, Some("parent")),
        (vec![(PARENT, 2, 1)], 2, 1, Some("child")),
        (vec![(PARTNER, 1, 2)], 1, 2, Some("partner")),
        (vec![(PARTNER, 1, 2)], 2, 1, Some("partner")),
        (vec![(SIBLING, 1, 2)], 1, 2, Some("sibling")),
        (vec![(SIBLING, 1, 2)], 2, 1, Some("sibling")),
        (vec![(PARENT, 3, 1), (PARENT, 3, 2)], 1, 2, Some("sibling")),
        (vec![(PARENT, 3, 1), (PARENT, 3, 2)], 2, 1, Some("sibling")),
        (vec![(PARENT, 3, 2), (PARENT, 2, 1)], 1, 3, Some("grandparent")),
        (vec![(PARENT, 3, 2), (PARENT, 2, 1)], 3, 1, Some("grandchild")),
        (vec![(PARTNER, 1, 2), (PARENT, 3, 2)], 1, 3, Some("parent_in_law")),
        (vec![(PARTNER, 1, 2), (PARENT, 3, 2)], 3, 1, Some("child_in_law")),
        (vec![(PARTNER, 1, 2), (SIBLING, 2, 3)], 1, 3, Some("sibling_in_law")),
        (vec![(PARTNER, 1, 2), (SIBLING, 2, 3)], 3, 1, Some("sibling_in_law")),
        (vec![(SIBLING, 1, 2), (PARTNER, 2, 3)], 1, 3, Some("sibling_in_law")),
        (vec![(SIBLING, 1, 2), (PARTNER, 2, 3)], 3, 1, Some("sibling_in_law")),
        (vec![(PARENT, 2, 1), (SIBLING, 2, 3)], 1, 3, Some("aunt_uncle")),
        (vec![(PARENT, 2, 1), (SIBLING, 2, 3)], 3, 1, Some("niece_nephew")),
        (vec![(PARENT, 2, 1), (PARENT, 3, 4), (SIBLING, 2, 3)], 1, 4, Some("cousin")),
        (vec![(PARENT, 2, 1), (PARENT, 3, 4), (SIBLING, 2, 3)], 4, 1, Some("cousin")),
        (vec![(RELATIVE, 1, 2)], 1, 2, Some("relative")),
        (vec![(RELATIVE, 1, 2)], 2, 1, Some("relative")),
        (vec![(PARTNER, 1, 2), (PARTNER, 2, 3)], 1, 3, Some("relative")),
        (vec![(PARENT, 2, 1), (PARENT, 3, 2), (PARENT, 4, 3)], 1, 4, Some("relative")),
        (vec![(FRIEND, 1, 2)], 1, 2, Some("friend")),
        (vec![(FRIEND, 1, 2)], 2, 1, Some("friend")),
        (vec![(FRIEND, 1, 2), (FRIEND, 2, 3)], 1, 3, None),
        (vec![(FRIEND, 1, 2), (PARENT, 3, 2)], 1, 3, None),
        (vec![(PARENT, 2, 1)], 1, 3, None),
        (vec![(PARENT, 2, 1)], 1, 1, None),
    ];
    for genders in [false, true] {
        for (facts, viewer, other, want) in &table {
            let d = doc(facts, genders);
            assert_eq!(
                relation_to(&d, &m(*viewer), &m(*other)),
                *want,
                "{facts:?}: what {other} is to {viewer} (genders {genders})"
            );
        }
    }
}

#[test]
fn a_fact_that_stands_beside_a_closer_one_gives_the_closer_key() {
    // A sibling who is also a relative by fact is a sibling; a partner who is a friend is a partner.
    let d = doc(&[(SIBLING, 1, 2), (RELATIVE, 1, 2), (PARTNER, 1, 3), (FRIEND, 1, 3)], false);
    assert_eq!(relation_to(&d, &m(1), &m(2)), Some("sibling"));
    assert_eq!(relation_to(&d, &m(1), &m(3)), Some("partner"));
}

#[test]
fn a_directory_without_the_document_has_an_empty_family() {
    let sb = Sandbox::new();
    assert_eq!(sb.open().family().unwrap(), FamilyDoc::empty());
    assert_eq!(sb.open_read_only().family().unwrap(), FamilyDoc::empty());
    assert!(on_disk(&sb).is_none());
}

#[test]
fn a_fact_relating_a_member_to_themselves_is_refused_and_nothing_is_written() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let a = person(&inst, "Ann");
    let before = on_disk(&sb);
    for kind in [PARENT, PARTNER, SIBLING, FRIEND, RELATIVE] {
        assert_eq!(inst.family_fact_add(kind, &a, &a).unwrap(), Err(FamilyRefusal::SelfRelation));
    }
    assert_eq!(on_disk(&sb), before);
}

#[test]
fn a_fact_that_makes_a_member_their_own_ancestor_is_refused_and_nothing_is_written() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let (a, b, c) = (person(&inst, "Ann"), person(&inst, "Bo"), person(&inst, "Cy"));
    inst.family_fact_add(PARENT, &a, &b).unwrap().unwrap();
    inst.family_fact_add(PARENT, &b, &c).unwrap().unwrap();
    let before = on_disk(&sb);
    assert_eq!(inst.family_fact_add(PARENT, &c, &a).unwrap(), Err(FamilyRefusal::OwnAncestor));
    assert_eq!(inst.family_fact_add(PARENT, &b, &a).unwrap(), Err(FamilyRefusal::OwnAncestor));
    assert_eq!(on_disk(&sb), before);
    // The same two members may be partners, or the other way round be related in a line that is fine.
    inst.family_fact_add(PARTNER, &c, &a).unwrap().unwrap();
}

#[test]
fn an_unknown_kind_and_an_unknown_member_are_refused() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let a = person(&inst, "Ann");
    let b = person(&inst, "Bo");
    assert_eq!(
        inst.family_fact_add("godparent", &a, &b).unwrap(),
        Err(FamilyRefusal::BadKind)
    );
    assert_eq!(
        inst.family_fact_add(FRIEND, &a, &m(99)).unwrap(),
        Err(FamilyRefusal::NoSuchMember)
    );
    assert_eq!(
        inst.family_member_create(" ".into(), None).unwrap(),
        Err(FamilyRefusal::BadName)
    );
    assert_eq!(
        inst.family_member_create("Di".into(), Some("other".into())).unwrap(),
        Err(FamilyRefusal::BadGender)
    );
}

#[test]
fn a_symmetric_fact_is_stored_once_with_the_smaller_id_first() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let (a, b) = (person(&inst, "Ann"), person(&inst, "Bo"));
    let (small, large) = if a < b {
        (a.clone(), b.clone())
    } else {
        (b.clone(), a.clone())
    };
    inst.family_fact_add(PARTNER, &large, &small).unwrap().unwrap();
    let written = on_disk(&sb);
    let doc = inst.family_fact_add(PARTNER, &small, &large).unwrap().unwrap();
    assert_eq!(doc.relations.len(), 1);
    assert_eq!(
        (doc.relations[0].a.clone(), doc.relations[0].b.clone()),
        (small.clone(), large.clone())
    );
    assert_eq!(on_disk(&sb), written, "a fact already there writes nothing");
    let doc = inst.family_fact_remove(PARTNER, &large, &small).unwrap().unwrap();
    assert!(doc.relations.is_empty());
}

#[test]
fn a_friends_relatives_are_not_readable_but_the_friend_is() {
    let d = doc(&[(FRIEND, 1, 2), (PARENT, 3, 2), (PARENT, 4, 1), (PARTNER, 4, 5)], false);
    let seen = readable(&d, &Actor::Member(Some(m(1))), &[]);
    assert_eq!(seen, BTreeSet::from([m(1), m(2), m(4), m(5)]));
    assert!(!seen.contains(&m(3)));
    let with_also = readable(&d, &Actor::Member(Some(m(1))), &[m(6)]);
    assert!(with_also.contains(&m(6)));
    assert_eq!(readable(&d, &Actor::Member(None), &[m(6)]), BTreeSet::from([m(6)]));
    assert_eq!(readable(&d, &Actor::Administrator, &[]).len(), 6);
}

#[test]
fn a_member_account_may_not_add_a_fact_between_two_other_members_with_accounts() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let ids: Vec<MemberId> = (1..=3u128)
        .map(|n| {
            inst.family_own_member(&AccountId::from_u128(n), &format!("Account {n}"))
                .unwrap()
                .1
        })
        .collect();
    inst.family_fact_add(FRIEND, &ids[0], &ids[1]).unwrap().unwrap();
    inst.family_fact_add(FRIEND, &ids[0], &ids[2]).unwrap().unwrap();
    let d = inst.family().unwrap();
    let me = Actor::Member(Some(ids[0].clone()));
    assert!(!may_change_fact(&d, &me, &ids[1], &ids[2]));
    assert!(may_change_fact(&d, &me, &ids[0], &ids[1]));
    assert!(may_change_fact(&d, &Actor::Administrator, &ids[1], &ids[2]));
    assert!(!may_change_fact(&d, &Actor::Member(None), &ids[1], &ids[2]));
}

#[test]
fn a_member_account_may_add_facts_for_a_child_without_an_account_and_whoever_is_connected_to_it() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let me_id = inst.family_own_member(&AccountId::from_u128(1), "Me").unwrap().1;
    let child = person(&inst, "Child");
    let cousin = person(&inst, "Cousin");
    let stranger = person(&inst, "Stranger");
    let other = person(&inst, "Other");
    let me = Actor::Member(Some(me_id.clone()));

    let d = inst.family().unwrap();
    assert!(may_change_fact(&d, &me, &me_id, &child), "its own member at one end");
    assert!(!may_change_fact(&d, &me, &child, &cousin), "not yet connected");
    inst.family_fact_add(PARENT, &me_id, &child).unwrap().unwrap();
    inst.family_fact_add(SIBLING, &child, &cousin).unwrap().unwrap();
    let d = inst.family().unwrap();
    assert!(may_change_fact(&d, &me, &child, &cousin));
    assert!(!may_change_fact(&d, &me, &child, &other), "other is connected to nobody");
    assert!(!may_change_fact(&d, &me, &child, &stranger));
    assert!(may_change_member(&d, &me, &child));
    assert!(may_change_member(&d, &me, &me_id));
    assert!(!may_change_member(&d, &me, &cousin), "no fact with its own member");
    assert!(!may_change_member(&d, &me, &stranger));
    assert!(may_change_member(&d, &Actor::Administrator, &stranger));
}

#[test]
fn a_member_with_an_account_cannot_be_removed_and_one_without_goes_with_its_facts() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let own = inst.family_own_member(&AccountId::from_u128(1), "Me").unwrap().1;
    let child = person(&inst, "Child");
    inst.family_fact_add(PARENT, &own, &child).unwrap().unwrap();
    let before = on_disk(&sb);
    assert_eq!(inst.family_member_remove(&own).unwrap(), Err(FamilyRefusal::HasAccount));
    assert_eq!(on_disk(&sb), before);
    let doc = inst.family_member_remove(&child).unwrap().unwrap();
    assert_eq!(doc.members.len(), 1);
    assert!(doc.relations.is_empty());
    assert_eq!(inst.family_member_remove(&child).unwrap(), Err(FamilyRefusal::NoSuchMember));
}

#[test]
fn the_name_of_a_member_with_an_account_is_refused_but_its_gender_and_rename_are_not() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let own = inst.family_own_member(&AccountId::from_u128(1), "Me").unwrap().1;
    let renamed = MemberChange {
        name: Some("Other".into()),
        ..Default::default()
    };
    assert_eq!(
        inst.family_member_change(&own, renamed).unwrap(),
        Err(FamilyRefusal::HasAccount)
    );
    let change = MemberChange {
        gender: Some(Some("female".into())),
        memorial: Some(true),
        rename_self: Some(true),
        ..Default::default()
    };
    let doc = inst.family_member_change(&own, change).unwrap().unwrap();
    let member = doc.member(&own).unwrap();
    assert_eq!(member.gender.as_deref(), Some("female"));
    assert!(member.memorial);
    assert_eq!(member.rename.as_deref(), Some("self"));
    let bad = MemberChange {
        gender: Some(Some("x".into())),
        ..Default::default()
    };
    assert_eq!(inst.family_member_change(&own, bad).unwrap(), Err(FamilyRefusal::BadGender));
    let take_away = MemberChange {
        gender: Some(None),
        rename_self: Some(false),
        ..Default::default()
    };
    let doc = inst.family_member_change(&own, take_away).unwrap().unwrap();
    assert_eq!(doc.member(&own).unwrap().gender, None);
    assert_eq!(doc.member(&own).unwrap().rename, None);
}

#[test]
fn a_members_own_member_is_made_once() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let id = AccountId::from_u128(5);
    let (_, first) = inst.family_own_member(&id, "Wei").unwrap();
    let (doc, second) = inst.family_own_member(&id, "Wei again").unwrap();
    assert_eq!(first, second);
    assert_eq!(doc.members.len(), 1);
    assert_eq!(doc.members[0].name, "Wei");
}

#[test]
fn a_removed_accounts_member_keeps_its_name_and_has_no_account() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let admin = account(&inst, "anna", Role::Administrator);
    let bob = account(&inst, "bob", Role::Member);
    let (_, bob_member) = inst.family_own_member(&bob, "Bob").unwrap();
    let child = person(&inst, "Child");
    let shown = BTreeSet::from([bob_member.clone(), child.clone()]);

    let doc = inst.family().unwrap();
    let views = member_views(&doc, &inst.accounts().unwrap(), Some(&child), &shown);
    let bob_view = views.iter().find(|v| v.member_id == bob_member).unwrap();
    assert_eq!(bob_view.name, "bob", "the account's name is the one shown");
    assert!(bob_view.has_account);
    assert!(views.iter().find(|v| v.member_id == child).unwrap().relation.is_none());

    inst.account_remove(&bob, Some(&admin), vec![]).unwrap().unwrap();
    let doc = inst.family().unwrap();
    let views = member_views(&doc, &inst.accounts().unwrap(), None, &shown);
    let bob_view = views.iter().find(|v| v.member_id == bob_member).unwrap();
    assert_eq!(bob_view.name, "bob");
    assert!(!bob_view.has_account);
    assert!(views.iter().all(|v| v.relation.is_none()));
    assert!(
        doc.member(&bob_member).unwrap().account_id.is_some(),
        "the member still names the account"
    );
}

#[test]
fn a_damaged_family_document_is_an_error_and_no_change_overwrites_it() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let a = person(&inst, "Ann");
    let b = person(&inst, "Bo");
    fs::write(doc_path(&sb), b"{ \"v\": 1, \"members\": [").unwrap();
    let damaged = on_disk(&sb);
    assert!(matches!(inst.family(), Err(Error::Damaged(why)) if why.contains("meta/system/family.json cannot be read")));
    assert!(matches!(inst.family_member_create("Cy".into(), None), Err(Error::Damaged(_))));
    assert!(matches!(
        inst.family_own_member(&AccountId::from_u128(1), "Me"),
        Err(Error::Damaged(_))
    ));
    assert!(matches!(inst.family_fact_add(FRIEND, &a, &b), Err(Error::Damaged(_))));
    assert!(matches!(inst.family_fact_remove(FRIEND, &a, &b), Err(Error::Damaged(_))));
    assert!(matches!(inst.family_member_remove(&a), Err(Error::Damaged(_))));
    assert!(matches!(
        inst.family_member_change(&a, MemberChange::default()),
        Err(Error::Damaged(_))
    ));
    assert_eq!(on_disk(&sb), damaged);
}

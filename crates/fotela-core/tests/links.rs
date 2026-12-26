//! The links document: invitations and reset links, their one-time rules, and that only a
//! document that can be read counts as one.

use crate::common;
use common::*;
use fotela_core::accounts::{NewAccount, PasswordCost, hash_password, verify_password};
use fotela_core::links::{
    INVITATION_LIFE_S, Join, KEEP_S, LinkRefusal, NewInvitation, NoFirstLink, RESET_LIFE_S, invitation_token, invitation_views,
    library_slug_for, link_token_hash, live_invitation, live_reset, new_link_token,
};
use fotela_core::{Error, Instance};
use fotela_protocol::links::{INVITATION, LinksDoc, RESET};
use fotela_protocol::{AccountId, GroupId, Level, LinkId, MemberId, Role, Timestamp};
use std::fs;
use std::path::PathBuf;

const CHEAP: PasswordCost = PasswordCost {
    memory_kib: 64,
    passes: 1,
};

/// The test clock's first reading.
const T0: i64 = 1_795_593_600;

fn at(s: i64) -> Timestamp {
    Timestamp::from_unix_seconds(s)
}

fn doc_path(sb: &Sandbox) -> PathBuf {
    sb.data().join("meta/system/links.json")
}

fn on_disk(sb: &Sandbox) -> Option<Vec<u8>> {
    fs::read(doc_path(sb)).ok()
}

/// Rewrite the document on disk, to put a time where the clock has not been.
fn edit(sb: &Sandbox, f: impl FnOnce(&mut LinksDoc)) {
    let mut doc = LinksDoc::parse(&on_disk(sb).unwrap()).unwrap();
    f(&mut doc);
    fs::write(doc_path(sb), doc.to_bytes()).unwrap();
}

fn invitation(token: &str) -> NewInvitation {
    NewInvitation {
        by: None,
        token: token.into(),
        name: "Grandma".into(),
        role: Role::Member,
        grants: vec![("family".into(), Level::Reader)],
        groups: Vec::new(),
        own_library: false,
        ends: None,
        account_ends: None,
        relation: None,
    }
}

fn invite(inst: &Instance, token: &str) -> LinkId {
    inst.invitation_create(invitation(token)).unwrap().unwrap().1
}

fn anna(inst: &Instance) -> AccountId {
    let new = NewAccount {
        login: "anna".into(),
        name: "Anna".into(),
        role: Role::Administrator,
        password_hash: hash_password("a good password", CHEAP).unwrap(),
    };
    inst.account_create(new).unwrap().unwrap().1
}

fn member(inst: &Instance, login: &str) -> AccountId {
    let new = NewAccount {
        login: login.into(),
        name: login.into(),
        role: Role::Member,
        password_hash: hash_password("a good password", CHEAP).unwrap(),
    };
    inst.account_create(new).unwrap().unwrap().1
}

#[test]
fn a_directory_without_the_document_has_no_links() {
    let sb = Sandbox::new();
    assert_eq!(sb.open().links().unwrap(), LinksDoc::empty());
    assert_eq!(sb.open_read_only().links().unwrap(), LinksDoc::empty());
    assert!(on_disk(&sb).is_none());
}

#[test]
fn tokens_have_their_prefix_and_sixty_four_hex_characters() {
    for prefix in ["fi1_", "fr1_"] {
        let token = new_link_token(prefix).unwrap();
        assert!(token.starts_with(prefix), "{token}");
        let hex = &token[prefix.len()..];
        assert_eq!(hex.len(), 64);
        assert!(hex.chars().all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c)));
        assert_ne!(token, new_link_token(prefix).unwrap());
    }
    let hash = link_token_hash("fi1_x");
    assert!(hash.starts_with("blake3:") && hash.len() == 7 + 64);
}

#[test]
fn an_invitation_is_live_with_its_token_until_it_ends_after_seven_days() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let (doc, id) = inst.invitation_create(invitation("fi1_aaa")).unwrap().unwrap();
    let link = &doc.links[0];
    assert_eq!(link.link_id, id);
    assert_eq!(link.kind, INVITATION);
    assert_eq!(link.token.as_deref(), Some("fi1_aaa"));
    assert_eq!(
        link.ends.unwrap().unix_seconds() - link.created.unix_seconds(),
        INVITATION_LIFE_S
    );
    assert_eq!(link.grants.len(), 1);
    let accounts = inst.accounts().unwrap();
    let created = link.created.unix_seconds();
    assert!(live_invitation(&doc, &accounts, "fi1_aaa", at(created + 10)).is_some());
    assert!(live_invitation(&doc, &accounts, "fi1_aab", at(created + 10)).is_none());
    assert!(live_invitation(&doc, &accounts, "fi1_aaa", at(created + INVITATION_LIFE_S - 1)).is_some());
    assert!(live_invitation(&doc, &accounts, "fi1_aaa", at(created + INVITATION_LIFE_S)).is_none());
    drop(inst);
    assert_eq!(sb.open().links().unwrap(), doc);
}

#[test]
fn a_made_invitations_token_is_answered_again_until_it_is_used() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let id = invite(&inst, "fi1_aaa");
    let (links, accounts) = (inst.links().unwrap(), inst.accounts().unwrap());
    assert_eq!(
        invitation_token(&links, &accounts, &id, at(T0 + 100)).as_deref(),
        Some("fi1_aaa")
    );
    assert_eq!(
        invitation_token(&links, &accounts, &id, at(T0 + 100)).as_deref(),
        Some("fi1_aaa")
    );
    assert_eq!(
        invitation_token(&links, &accounts, &LinkId::from_u128(77), at(T0 + 100)),
        None
    );
    // Ended: no token.
    assert_eq!(
        invitation_token(&links, &accounts, &id, at(T0 + INVITATION_LIFE_S + 100)),
        None
    );
    // Used: no token.
    edit(&sb, |d| d.links[0].used = Some(at(T0 + 50)));
    let links = inst.links().unwrap();
    assert_eq!(invitation_token(&links, &accounts, &id, at(T0 + 100)), None);
}

#[test]
fn listing_shows_no_token() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let id = invite(&inst, "fi1_secret");
    let (links, accounts) = (inst.links().unwrap(), inst.accounts().unwrap());
    let shown = invitation_views(&links, &accounts, inst.libraries(), at(T0 + 100));
    assert_eq!(shown.len(), 1);
    assert_eq!(shown[0].link_id, id.to_string());
    assert_eq!(shown[0].name, "Grandma");
    assert_eq!(shown[0].state, "live");
    assert_eq!(shown[0].grants.len(), 1);
    assert_eq!(shown[0].grants[0].library, "family");
    let json = serde_json::to_string(&shown).unwrap();
    assert!(!json.contains("fi1_secret") && !json.contains("token"), "{json}");
    assert!(!format!("{shown:?}").contains("fi1_secret"));
}

#[test]
fn listing_is_newest_first_and_names_each_state() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let live = invite(&inst, "fi1_a");
    let used = invite(&inst, "fi1_b");
    let ended = invite(&inst, "fi1_c");
    let taken = invite(&inst, "fi1_d");
    inst.invitation_withdraw(&taken).unwrap().unwrap();
    edit(&sb, |d| {
        d.links[1].used = Some(at(T0 + 40));
        d.links[2].ends = Some(at(T0 + 5));
    });
    let (links, accounts) = (inst.links().unwrap(), inst.accounts().unwrap());
    let shown = invitation_views(&links, &accounts, inst.libraries(), at(T0 + 1000));
    let order: Vec<(&str, &str)> = shown.iter().map(|v| (v.link_id.as_str(), v.state)).collect();
    assert_eq!(
        order,
        vec![
            (taken.as_str(), "withdrawn"),
            (ended.as_str(), "ended"),
            (used.as_str(), "used"),
            (live.as_str(), "live")
        ]
    );
}

#[test]
fn taking_back_erases_the_token_and_the_link_is_dead() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let id = invite(&inst, "fi1_aaa");
    let doc = inst.invitation_withdraw(&id).unwrap().unwrap();
    assert!(doc.links[0].withdrawn.is_some());
    assert_eq!(doc.links[0].token, None);
    assert!(!String::from_utf8(on_disk(&sb).unwrap()).unwrap().contains("fi1_aaa"));
    let accounts = inst.accounts().unwrap();
    assert!(live_invitation(&doc, &accounts, "fi1_aaa", at(T0 + 100)).is_none());
    assert_eq!(invitation_token(&doc, &accounts, &id, at(T0 + 100)), None);
    let shown = invitation_views(&doc, &accounts, inst.libraries(), at(T0 + 100));
    assert_eq!(shown[0].state, "withdrawn");
}

#[test]
fn an_ended_invitation_can_be_taken_back() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let id = invite(&inst, "fi1_aaa");
    edit(&sb, |d| d.links[0].ends = Some(at(T0 + 1)));
    let doc = inst.invitation_withdraw(&id).unwrap().unwrap();
    assert!(doc.links[0].withdrawn.is_some() && doc.links[0].token.is_none());
}

#[test]
fn a_taken_back_or_used_invitation_cannot_be_taken_back_again() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let taken = invite(&inst, "fi1_a");
    let used = invite(&inst, "fi1_b");
    inst.invitation_withdraw(&taken).unwrap().unwrap();
    edit(&sb, |d| d.links[1].used = Some(at(T0 + 40)));
    let before = on_disk(&sb).unwrap();
    assert_eq!(inst.invitation_withdraw(&taken).unwrap(), Err(LinkRefusal::NoSuchLink));
    assert_eq!(inst.invitation_withdraw(&used).unwrap(), Err(LinkRefusal::NoSuchLink));
    assert_eq!(
        inst.invitation_withdraw(&LinkId::from_u128(5)).unwrap(),
        Err(LinkRefusal::NoSuchLink)
    );
    assert_eq!(on_disk(&sb).unwrap(), before);
}

#[test]
fn an_unknown_slug_in_the_grants_is_refused_and_nothing_is_written() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let mut new = invitation("fi1_aaa");
    new.grants.push(("nowhere".into(), Level::Writer));
    assert_eq!(
        inst.invitation_create(new).unwrap().unwrap_err(),
        LinkRefusal::NoSuchLibrary("nowhere".into())
    );
    assert!(on_disk(&sb).is_none());
}

#[test]
fn a_bad_name_is_refused_and_nothing_is_written() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let mut new = invitation("fi1_aaa");
    new.name = "   ".into();
    assert_eq!(inst.invitation_create(new).unwrap().unwrap_err(), LinkRefusal::BadName);
    assert!(on_disk(&sb).is_none());
}

#[test]
fn an_end_in_the_past_is_refused() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let mut new = invitation("fi1_aaa");
    new.ends = Some(at(T0 - 10));
    assert_eq!(inst.invitation_create(new).unwrap().unwrap_err(), LinkRefusal::BadEnd);
    let mut new = invitation("fi1_aaa");
    new.account_ends = Some(at(T0 - 10));
    assert_eq!(inst.invitation_create(new).unwrap().unwrap_err(), LinkRefusal::BadEnd);
    assert!(on_disk(&sb).is_none());
    // An end ahead is kept.
    let mut new = invitation("fi1_aaa");
    new.ends = Some(at(T0 + 3600));
    new.account_ends = Some(at(T0 + 9 * 86_400));
    let (doc, _) = inst.invitation_create(new).unwrap().unwrap();
    assert_eq!(doc.links[0].ends, Some(at(T0 + 3600)));
    assert_eq!(doc.links[0].account_ends, Some(at(T0 + 9 * 86_400)));
}

#[test]
fn an_invitation_whose_id_an_account_carries_is_not_live_whatever_the_document_says() {
    let sb = Sandbox::new();
    let inst = sb.open();
    anna(&inst);
    let id = invite(&inst, "fi1_aaa");
    let links = inst.links().unwrap();
    assert!(live_invitation(&links, &inst.accounts().unwrap(), "fi1_aaa", at(T0 + 100)).is_some());
    // The account is written, the link is not yet marked: a crash between the two.
    let mut accounts = inst.accounts().unwrap();
    accounts.accounts[0].invitation = Some(id.clone());
    assert!(links.links[0].used.is_none());
    assert!(live_invitation(&links, &accounts, "fi1_aaa", at(T0 + 100)).is_none());
    assert_eq!(invitation_token(&links, &accounts, &id, at(T0 + 100)), None);
    let shown = invitation_views(&links, &accounts, inst.libraries(), at(T0 + 100));
    assert_eq!(shown[0].state, "used");
}

#[test]
fn a_reset_link_stores_only_a_hash() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let admin = anna(&inst);
    let ben = member(&inst, "ben");
    let token = new_link_token("fr1_").unwrap();
    let (doc, _) = inst
        .reset_create(&ben, Some(admin.clone()), link_token_hash(&token))
        .unwrap()
        .unwrap();
    let link = &doc.links[0];
    assert_eq!(link.kind, RESET);
    assert_eq!(link.token, None);
    assert_eq!(link.hash.as_deref(), Some(link_token_hash(&token).as_str()));
    assert_eq!(link.account_id, Some(ben));
    assert_eq!(link.by, Some(admin));
    assert_eq!(link.ends.unwrap().unix_seconds() - link.created.unix_seconds(), RESET_LIFE_S);
    let bytes = String::from_utf8(on_disk(&sb).unwrap()).unwrap();
    assert!(!bytes.contains(&token), "{bytes}");
    assert!(live_reset(&doc, &token, at(T0 + 100)).is_some());
    assert!(live_reset(&doc, "fr1_other", at(T0 + 100)).is_none());
}

#[test]
fn a_reset_link_for_a_disabled_ended_or_removed_account_is_refused() {
    use fotela_core::accounts::AccountChange;
    let sb = Sandbox::new();
    let inst = sb.open();
    let admin = anna(&inst);
    let disabled = member(&inst, "ben");
    let ended = member(&inst, "cleo");
    let removed = member(&inst, "dan");
    inst.account_change(
        &disabled,
        AccountChange {
            disabled: Some(true),
            ..Default::default()
        },
    )
    .unwrap()
    .unwrap();
    inst.account_change(
        &ended,
        AccountChange {
            ends: Some(Some(at(T0 + 1_000))),
            ..Default::default()
        },
    )
    .unwrap()
    .unwrap();
    // The clock ticks a second a reading, so give the end time to pass by editing it back.
    let mut accounts = inst.accounts().unwrap();
    accounts.accounts.iter_mut().find(|a| a.account_id == ended).unwrap().ends = Some(at(T0));
    fs::write(sb.data().join("meta/system/accounts.json"), accounts.to_bytes()).unwrap();
    inst.account_remove(&removed, Some(&admin), Default::default())
        .unwrap()
        .unwrap();
    for who in [&disabled, &ended, &removed] {
        assert_eq!(
            inst.reset_create(who, None, link_token_hash("fr1_x")).unwrap().unwrap_err(),
            LinkRefusal::AccountNotUsable,
            "{who}"
        );
    }
    assert_eq!(
        inst.reset_create(&AccountId::from_u128(9), None, link_token_hash("fr1_x"))
            .unwrap()
            .unwrap_err(),
        LinkRefusal::NoSuchAccount
    );
    assert!(on_disk(&sb).is_none());
}

#[test]
fn using_a_reset_link_sets_the_password_and_drops_the_devices_and_works_only_once() {
    use fotela_core::accounts::{NewDevice, device_token_hash, proof_key};
    let sb = Sandbox::new();
    let inst = sb.open();
    anna(&inst);
    let ben = member(&inst, "ben");
    let old = proof_key(&inst.accounts().unwrap().accounts[1]);
    inst.device_add(NewDevice {
        account_id: ben.clone(),
        name: "Phone".into(),
        token_hash: device_token_hash("fd1_x"),
        verified: old,
        by: None,
    })
    .unwrap()
    .unwrap();
    assert_eq!(inst.accounts().unwrap().devices.len(), 1);
    let token = new_link_token("fr1_").unwrap();
    inst.reset_create(&ben, None, link_token_hash(&token)).unwrap().unwrap();
    let fresh = hash_password("a new password", CHEAP).unwrap();
    let (accounts, links, id) = inst.reset_use(&token, fresh.clone()).unwrap().unwrap();
    assert_eq!(id, ben);
    assert!(links.links[0].used.is_some());
    assert!(accounts.devices.is_empty());
    let stored = &accounts.accounts.iter().find(|a| a.account_id == ben).unwrap().password;
    assert_eq!(stored, &fresh);
    assert!(verify_password("a new password", stored));
    // Once.
    let again = hash_password("another password", CHEAP).unwrap();
    assert_eq!(inst.reset_use(&token, again).unwrap().unwrap_err(), LinkRefusal::DeadLink);
    assert_eq!(&inst.accounts().unwrap().accounts[1].password, &fresh);
    assert_eq!(
        inst.reset_use("fr1_unknown", fresh).unwrap().unwrap_err(),
        LinkRefusal::DeadLink
    );
}

#[test]
fn no_link_sets_the_password_of_an_account_tied_to_an_outside_id() {
    use fotela_core::accounts::Refusal;
    let outside = || LinkRefusal::Account(Refusal::Outside);
    let sb = Sandbox::new();
    let inst = sb.open();
    anna(&inst);
    let ben = member(&inst, "ben");
    // Made while Ben had a password, and tried after he was tied: refused each time, and not used up.
    inst.reset_create(&ben, None, link_token_hash("fr1_a")).unwrap().unwrap();
    inst.account_tie(&ben, "user-0001").unwrap().unwrap();
    let before = (on_disk(&sb), inst.accounts().unwrap());
    for _ in 0..2 {
        let hash = hash_password("a new password", CHEAP).unwrap();
        assert_eq!(inst.reset_use("fr1_a", hash).unwrap().unwrap_err(), outside());
    }
    assert_eq!(
        inst.reset_create(&ben, None, link_token_hash("fr1_b")).unwrap().unwrap_err(),
        outside()
    );
    assert_eq!((on_disk(&sb), inst.accounts().unwrap()), before);
}

#[test]
fn no_first_link_is_made_for_an_administrator_tied_to_an_outside_id() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let anna = without_password(&inst);
    inst.first_link(link_token_hash("fr1_a")).unwrap().unwrap();
    inst.account_tie(&anna, "user-0001").unwrap().unwrap();
    let before = on_disk(&sb);
    assert_eq!(
        inst.first_link(link_token_hash("fr1_b")).unwrap().unwrap_err(),
        NoFirstLink::Outside
    );
    assert_eq!(on_disk(&sb), before);
}

/// The administrator `account create --no-password` makes.
fn without_password(inst: &Instance) -> AccountId {
    inst.account_without_password("anna".into(), "Anna".into())
        .unwrap()
        .unwrap()
        .1
}

#[test]
fn only_the_newest_first_link_works_and_none_is_made_once_it_was_used() {
    let sb = Sandbox::new();
    let inst = sb.open();
    assert_eq!(
        inst.first_link(link_token_hash("fr1_a")).unwrap().unwrap_err(),
        NoFirstLink::NoAccount
    );
    assert!(on_disk(&sb).is_none());

    let anna = without_password(&inst);
    inst.first_link(link_token_hash("fr1_a")).unwrap().unwrap();
    let (doc, _) = inst.first_link(link_token_hash("fr1_b")).unwrap().unwrap();
    assert_eq!(doc.links.len(), 1);
    let hash = hash_password("a new password", CHEAP).unwrap();
    assert_eq!(
        inst.reset_use("fr1_a", hash.clone()).unwrap().unwrap_err(),
        LinkRefusal::DeadLink
    );
    let (accounts, _, id) = inst.reset_use("fr1_b", hash).unwrap().unwrap();
    assert_eq!(id, anna);
    assert!(verify_password("a new password", &accounts.accounts[0].password));

    let before = on_disk(&sb);
    assert_eq!(
        inst.first_link(link_token_hash("fr1_c")).unwrap().unwrap_err(),
        NoFirstLink::InUse
    );
    assert_eq!(on_disk(&sb), before);
}

#[test]
fn no_first_link_is_made_beside_a_second_account_or_after_a_password_set_another_way() {
    use fotela_core::accounts::AccountChange;
    let sb = Sandbox::new();
    let inst = sb.open();
    without_password(&inst);
    let ben = member(&inst, "ben");
    let refused = || inst.first_link(link_token_hash("fr1_a")).unwrap().unwrap_err();
    assert_eq!(refused(), NoFirstLink::InUse);
    inst.account_remove(&ben, None, Vec::new()).unwrap().unwrap();
    assert_eq!(refused(), NoFirstLink::InUse, "a removed account had a password");

    let sb = Sandbox::new();
    let inst = sb.open();
    let anna = without_password(&inst);
    let change = AccountChange {
        password_hash: Some(hash_password("a new password", CHEAP).unwrap()),
        ..Default::default()
    };
    inst.account_change(&anna, change).unwrap().unwrap();
    assert_eq!(
        inst.first_link(link_token_hash("fr1_a")).unwrap().unwrap_err(),
        NoFirstLink::InUse
    );
}

#[test]
fn only_the_first_account_is_made_without_a_password() {
    use fotela_core::accounts::Refusal;
    let sb = Sandbox::new();
    let inst = sb.open();
    let new = |login: &str| NewAccount {
        login: login.into(),
        name: login.into(),
        role: Role::Administrator,
        password_hash: "unset".into(),
    };
    assert_eq!(inst.account_create(new("ben")).unwrap().unwrap_err(), Refusal::BadPassword);
    anna(&inst);
    let second = inst.account_without_password("ben".into(), "Ben".into());
    assert_eq!(second.unwrap().unwrap_err(), Refusal::AccountsExist);
    assert_eq!(inst.accounts().unwrap().accounts.len(), 1);
}

#[test]
fn a_reset_link_for_an_account_disabled_since_is_dead() {
    use fotela_core::accounts::AccountChange;
    let sb = Sandbox::new();
    let inst = sb.open();
    anna(&inst);
    let ben = member(&inst, "ben");
    inst.reset_create(&ben, None, link_token_hash("fr1_x")).unwrap().unwrap();
    inst.account_change(
        &ben,
        AccountChange {
            disabled: Some(true),
            ..Default::default()
        },
    )
    .unwrap()
    .unwrap();
    let hash = hash_password("a new password", CHEAP).unwrap();
    assert_eq!(inst.reset_use("fr1_x", hash).unwrap().unwrap_err(), LinkRefusal::DeadLink);
    assert!(inst.links().unwrap().links[0].used.is_none());
}

#[test]
fn a_reset_link_ends_after_a_day() {
    let sb = Sandbox::new();
    let inst = sb.open();
    anna(&inst);
    let ben = member(&inst, "ben");
    let (doc, _) = inst.reset_create(&ben, None, link_token_hash("fr1_x")).unwrap().unwrap();
    let created = doc.links[0].created.unix_seconds();
    assert!(live_reset(&doc, "fr1_x", at(created + RESET_LIFE_S - 1)).is_some());
    assert!(live_reset(&doc, "fr1_x", at(created + RESET_LIFE_S)).is_none());
    edit(&sb, |d| d.links[0].ends = Some(at(T0 + 1)));
    let hash = hash_password("a new password", CHEAP).unwrap();
    assert_eq!(inst.reset_use("fr1_x", hash).unwrap().unwrap_err(), LinkRefusal::DeadLink);
}

#[test]
fn tidying_erases_ended_tokens_and_drops_what_is_a_month_old() {
    let sb = Sandbox::new();
    let inst = sb.open();
    anna(&inst);
    let ben = member(&inst, "ben");
    let live = invite(&inst, "fi1_live");
    let ended = invite(&inst, "fi1_ended");
    let old_ended = invite(&inst, "fi1_oldended");
    let old_used = invite(&inst, "fi1_oldused");
    let old_taken = invite(&inst, "fi1_oldtaken");
    let recent_used = invite(&inst, "fi1_recentused");
    inst.reset_create(&ben, None, link_token_hash("fr1_x")).unwrap().unwrap();
    let month_ago = T0 - KEEP_S - 100;
    edit(&sb, |d| {
        d.links[1].ends = Some(at(T0 + 2));
        d.links[2].ends = Some(at(month_ago));
        d.links[3].used = Some(at(month_ago));
        d.links[4].withdrawn = Some(at(month_ago));
        d.links[5].used = Some(at(T0 + 3));
    });
    let doc = inst.links_tidy().unwrap().expect("something changed");
    let ids: Vec<&LinkId> = doc.links.iter().map(|l| &l.link_id).collect();
    assert!(ids.contains(&&live) && ids.contains(&&ended) && ids.contains(&&recent_used));
    assert!(!ids.contains(&&old_ended) && !ids.contains(&&old_used) && !ids.contains(&&old_taken));
    assert_eq!(doc.links.len(), 4); // and the reset link
    let by_id = |id: &LinkId| doc.links.iter().find(|l| &l.link_id == id).unwrap();
    assert_eq!(by_id(&live).token.as_deref(), Some("fi1_live"));
    assert_eq!(by_id(&ended).token, None);
    assert!(!String::from_utf8(on_disk(&sb).unwrap()).unwrap().contains("fi1_ended"));
    // Nothing more to do: nothing is written.
    let bytes = on_disk(&sb).unwrap();
    assert_eq!(inst.links_tidy().unwrap(), None);
    assert_eq!(on_disk(&sb).unwrap(), bytes);
}

#[test]
fn tidying_a_directory_without_links_writes_nothing() {
    let sb = Sandbox::new();
    assert_eq!(sb.open().links_tidy().unwrap(), None);
    assert!(on_disk(&sb).is_none());
}

#[test]
fn a_damaged_document_is_an_error_and_not_an_empty_one_and_no_change_overwrites_it() {
    let sb = Sandbox::new();
    let inst = sb.open();
    anna(&inst);
    let ben = member(&inst, "ben");
    let id = invite(&inst, "fi1_aaa");
    let bytes = on_disk(&sb).unwrap();
    let damaged = &bytes[..bytes.len() / 2];
    fs::write(doc_path(&sb), damaged).unwrap();
    match inst.links() {
        Err(Error::Damaged(why)) => {
            assert!(why.starts_with("meta/system/links.json cannot be read: "), "{why}");
            assert!(!why.contains("fi1_aaa"), "{why}");
        }
        other => panic!("{other:?}"),
    }
    assert!(matches!(
        inst.invitation_create(invitation("fi1_bbb")),
        Err(Error::Damaged(_))
    ));
    assert!(matches!(inst.invitation_withdraw(&id), Err(Error::Damaged(_))));
    assert!(matches!(
        inst.reset_create(&ben, None, link_token_hash("fr1_x")),
        Err(Error::Damaged(_))
    ));
    assert!(matches!(
        inst.reset_use("fr1_x", hash_password("a new password", CHEAP).unwrap()),
        Err(Error::Damaged(_))
    ));
    assert!(matches!(inst.links_tidy(), Err(Error::Damaged(_))));
    assert_eq!(on_disk(&sb).unwrap(), damaged);
    drop(inst);
    assert!(matches!(sb.open_read_only().links(), Err(Error::Damaged(_))));
}

#[test]
fn the_index_can_be_deleted_and_an_invitation_still_works() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let id = invite(&inst, "fi1_aaa");
    drop(inst);
    fs::remove_dir_all(sb.data().join("db")).unwrap();
    let inst = sb.open();
    let (links, accounts) = (inst.links().unwrap(), inst.accounts().unwrap());
    assert!(live_invitation(&links, &accounts, "fi1_aaa", at(T0 + 100)).is_some());
    assert_eq!(
        invitation_token(&links, &accounts, &id, at(T0 + 100)).as_deref(),
        Some("fi1_aaa")
    );
}

#[test]
fn a_new_invitations_debug_hides_the_token() {
    let shown = format!("{:?}", invitation("fi1_secret"));
    assert!(!shown.contains("fi1_secret") && shown.contains("<hidden>"), "{shown}");
}

#[test]
fn a_read_only_instance_makes_no_link() {
    let sb = Sandbox::new();
    let ro = sb.open_read_only();
    assert!(ro.invitation_create(invitation("fi1_aaa")).is_err());
    assert!(ro.links_tidy().is_err());
}

fn joining(token: &str, login: &str) -> Join {
    Join {
        token: token.into(),
        login: login.into(),
        name: "Grandma Rose".into(),
        password_hash: hash_password("a good password", CHEAP).unwrap(),
    }
}

fn own_library_invitation(token: &str) -> NewInvitation {
    NewInvitation {
        own_library: true,
        ..invitation(token)
    }
}

#[test]
fn joining_makes_exactly_the_invitations_role_grants_and_end() {
    let sb = Sandbox::new();
    let mut inst = sb.open();
    anna(&inst);
    let end = at(T0 + 90 * 86_400);
    let id = inst
        .invitation_create(NewInvitation {
            account_ends: Some(end),
            ..invitation("fi1_aaa")
        })
        .unwrap()
        .unwrap()
        .1;
    let joined = inst.join(joining("fi1_aaa", "Rose")).unwrap().unwrap();
    assert!(joined.library.is_none());
    let account = joined
        .accounts
        .accounts
        .iter()
        .find(|a| a.account_id == joined.account_id)
        .unwrap();
    assert_eq!(account.login, "rose");
    assert_eq!(account.name, "Grandma Rose");
    assert_eq!(account.role, Role::Member);
    assert!(!account.disabled && !account.removed);
    assert_eq!(account.ends, Some(end));
    assert_eq!(account.invitation, Some(id.clone()));
    let family = inst
        .libraries()
        .iter()
        .find(|l| l.slug.as_str() == "family")
        .unwrap()
        .library_id
        .clone();
    assert_eq!(account.grants.len(), 1);
    assert_eq!(
        (&account.grants[0].library_id, account.grants[0].level),
        (&family, Level::Reader)
    );
    assert!(verify_password("a good password", &account.password));
    let link = joined.links.links.iter().find(|l| l.link_id == id).unwrap();
    assert!(link.used.is_some());
    assert_eq!(link.token, None);
    assert_eq!(inst.links().unwrap(), joined.links);
    assert_eq!(inst.accounts().unwrap(), joined.accounts);
}

#[test]
fn a_library_of_ones_own_is_owned_by_the_new_account_and_no_one_else() {
    let sb = Sandbox::new();
    let mut inst = sb.open();
    anna(&inst);
    let id = inst.invitation_create(own_library_invitation("fi1_aaa")).unwrap().unwrap().1;
    let joined = inst.join(joining("fi1_aaa", "rose.m_b")).unwrap().unwrap();
    let library = joined.library.expect("a library was made");
    assert_eq!(library.slug.as_str(), "rose-m-b");
    assert_eq!(library.name, "Grandma Rose");
    assert!(inst.libraries().iter().any(|l| l.library_id == library.library_id));
    let owners: Vec<&AccountId> = joined
        .accounts
        .accounts
        .iter()
        .filter(|a| a.grants.iter().any(|g| g.library_id == library.library_id))
        .map(|a| &a.account_id)
        .collect();
    assert_eq!(owners, vec![&joined.account_id]);
    let account = joined
        .accounts
        .accounts
        .iter()
        .find(|a| a.account_id == joined.account_id)
        .unwrap();
    let own = account.grants.iter().find(|g| g.library_id == library.library_id).unwrap();
    assert_eq!(own.level, Level::Owner);
    assert_eq!(account.grants.len(), 2, "the invitation's grant and the library of one's own");
    let link = joined.links.links.iter().find(|l| l.link_id == id).unwrap();
    assert_eq!(link.library_id, Some(library.library_id.clone()));
}

#[test]
fn a_taken_login_is_refused_and_the_invitation_still_works() {
    let sb = Sandbox::new();
    let mut inst = sb.open();
    anna(&inst);
    inst.invitation_create(own_library_invitation("fi1_aaa")).unwrap().unwrap();
    let links_before = on_disk(&sb).unwrap();
    let libraries_before = inst.libraries().len();
    assert_eq!(
        inst.join(joining("fi1_aaa", "ANNA")).unwrap(),
        Err(LinkRefusal::Account(fotela_core::accounts::Refusal::LoginTaken))
    );
    assert_eq!(on_disk(&sb).unwrap(), links_before);
    assert_eq!(inst.libraries().len(), libraries_before, "no library made for a refused join");
    assert!(inst.join(joining("fi1_aaa", "rose")).unwrap().is_ok());
}

#[test]
fn a_second_join_with_the_same_invitation_is_refused_as_a_dead_link() {
    let sb = Sandbox::new();
    let mut inst = sb.open();
    anna(&inst);
    invite(&inst, "fi1_aaa");
    inst.join(joining("fi1_aaa", "rose")).unwrap().unwrap();
    let (links, accounts) = (on_disk(&sb).unwrap(), inst.accounts().unwrap());
    assert_eq!(inst.join(joining("fi1_aaa", "other")).unwrap(), Err(LinkRefusal::DeadLink));
    assert_eq!(inst.join(joining("fi1_nope", "other")).unwrap(), Err(LinkRefusal::DeadLink));
    assert_eq!(on_disk(&sb).unwrap(), links);
    assert_eq!(inst.accounts().unwrap(), accounts);
}

#[test]
fn a_second_try_after_the_library_was_recorded_and_no_account_written_reuses_that_library() {
    let sb = Sandbox::new();
    let mut inst = sb.open();
    anna(&inst);
    let id = inst.invitation_create(own_library_invitation("fi1_aaa")).unwrap().unwrap().1;
    // What a crash at join.library_recorded leaves: a library, its id on the invitation, no account.
    let library = inst.create_library("rose", Some("Grandma Rose")).unwrap();
    edit(&sb, |d| d.links[0].library_id = Some(library.library_id.clone()));
    let count = inst.libraries().len();
    let joined = inst.join(joining("fi1_aaa", "rose")).unwrap().unwrap();
    assert!(joined.library.is_none(), "reused, not made");
    assert_eq!(inst.libraries().len(), count);
    let account = joined
        .accounts
        .accounts
        .iter()
        .find(|a| a.account_id == joined.account_id)
        .unwrap();
    assert!(
        account
            .grants
            .iter()
            .any(|g| g.library_id == library.library_id && g.level == Level::Owner)
    );
    let link = joined.links.links.iter().find(|l| l.link_id == id).unwrap();
    assert!(link.used.is_some());
}

#[test]
fn an_invitation_whose_account_was_written_and_link_not_marked_is_dead() {
    let sb = Sandbox::new();
    let mut inst = sb.open();
    anna(&inst);
    invite(&inst, "fi1_aaa");
    inst.join(joining("fi1_aaa", "rose")).unwrap().unwrap();
    // What a crash at join.account_written leaves: the account, and the link as it was.
    edit(&sb, |d| {
        d.links[0].used = None;
        d.links[0].token = Some("fi1_aaa".into());
    });
    assert_eq!(inst.join(joining("fi1_aaa", "other")).unwrap(), Err(LinkRefusal::DeadLink));
    let views = invitation_views(
        &inst.links().unwrap(),
        &inst.accounts().unwrap(),
        inst.libraries(),
        at(T0 + 100),
    );
    assert_eq!(views[0].state, "used");
}

#[test]
fn a_login_whose_address_is_not_free_gets_a_number() {
    let sb = Sandbox::new();
    let mut inst = sb.open();
    anna(&inst);
    inst.invitation_create(own_library_invitation("fi1_aaa")).unwrap().unwrap();
    inst.invitation_create(own_library_invitation("fi1_bbb")).unwrap().unwrap();
    let one = inst.join(joining("fi1_aaa", "system")).unwrap().unwrap();
    assert_eq!(one.library.unwrap().slug.as_str(), "system-2");
    let two = inst.join(joining("fi1_bbb", "family")).unwrap().unwrap();
    assert_eq!(two.library.unwrap().slug.as_str(), "family-2");
}

#[test]
fn a_library_address_is_the_login_with_dots_and_underscores_as_dashes_cut_to_29_characters() {
    assert_eq!(library_slug_for("rose.m_b", &[]).as_deref(), Some("rose-m-b"));
    let long = "a".repeat(32);
    assert_eq!(library_slug_for(&long, &[]).as_deref(), Some("a".repeat(29).as_str()));
    let cut = "a".repeat(29);
    assert_eq!(library_slug_for(&long, &[cut.as_str()]), Some(format!("{cut}-2")));
    assert_eq!(library_slug_for("audit", &[]).as_deref(), Some("audit-2"));
    assert_eq!(library_slug_for("rose", &["rose", "rose-2"]).as_deref(), Some("rose-3"));
    let all: Vec<String> = std::iter::once("rose".to_string())
        .chain((2..=99).map(|n| format!("rose-{n}")))
        .collect();
    let all: Vec<&str> = all.iter().map(String::as_str).collect();
    assert_eq!(library_slug_for("rose", &all), None);
}

#[test]
fn a_join_shown_for_debugging_hides_the_token_and_the_hash() {
    let shown = format!("{:?}", joining("fi1_secret", "rose"));
    assert!(!shown.contains("fi1_secret") && !shown.contains("argon2"), "{shown}");
}

fn group(inst: &Instance, name: &str) -> GroupId {
    inst.group_create(name.into(), Vec::new()).unwrap().unwrap().1
}

#[test]
fn an_invitation_naming_an_unknown_group_is_refused_and_nothing_is_written() {
    let sb = Sandbox::new();
    let inst = sb.open();
    anna(&inst);
    let mut new = invitation("fi1_aaa");
    new.groups = vec![GroupId::from_u128(777)];
    assert_eq!(inst.invitation_create(new).unwrap().unwrap_err(), LinkRefusal::NoSuchGroup);
    assert!(on_disk(&sb).is_none());
}

#[test]
fn joining_puts_the_account_in_the_invitations_groups_in_the_same_write_as_the_account() {
    let sb = Sandbox::new();
    let mut inst = sb.open();
    anna(&inst);
    let cousins = group(&inst, "Cousins");
    let friends = group(&inst, "Friends");
    let other = group(&inst, "Other");
    let mut new = invitation("fi1_aaa");
    // A repeated id counts once.
    new.groups = vec![friends.clone(), cousins.clone(), friends.clone()];
    inst.invitation_create(new).unwrap().unwrap();
    let joined = inst.join(joining("fi1_aaa", "rose")).unwrap().unwrap();
    let members =
        |doc: &fotela_protocol::AccountsDoc, id: &GroupId| doc.groups.iter().find(|g| &g.group_id == id).unwrap().members.clone();
    for doc in [joined.accounts.clone(), inst.accounts().unwrap()] {
        assert_eq!(members(&doc, &cousins), std::slice::from_ref(&joined.account_id));
        assert_eq!(members(&doc, &friends), std::slice::from_ref(&joined.account_id));
        assert!(members(&doc, &other).is_empty());
    }
}

#[test]
fn a_group_removed_after_the_invitation_was_made_is_skipped() {
    let sb = Sandbox::new();
    let mut inst = sb.open();
    anna(&inst);
    let gone = group(&inst, "Gone");
    let kept = group(&inst, "Kept");
    let mut new = invitation("fi1_aaa");
    new.groups = vec![gone.clone(), kept.clone()];
    inst.invitation_create(new).unwrap().unwrap();
    inst.group_remove(&gone).unwrap().unwrap();
    let joined = inst.join(joining("fi1_aaa", "rose")).unwrap().unwrap();
    assert_eq!(joined.accounts.groups.len(), 1);
    assert_eq!(joined.accounts.groups[0].group_id, kept);
    assert_eq!(joined.accounts.groups[0].members, [joined.account_id]);
}

#[test]
fn the_listing_shows_the_groups_by_name_and_leaves_out_one_that_is_gone() {
    let sb = Sandbox::new();
    let inst = sb.open();
    anna(&inst);
    let cousins = group(&inst, "Cousins");
    let gone = group(&inst, "Gone");
    let mut new = invitation("fi1_aaa");
    new.groups = vec![cousins.clone(), gone.clone()];
    inst.invitation_create(new).unwrap().unwrap();
    let show = |inst: &Instance| {
        invitation_views(
            &inst.links().unwrap(),
            &inst.accounts().unwrap(),
            inst.libraries(),
            at(T0 + 100),
        )
    };
    let views = show(&inst);
    assert_eq!(views[0].groups.len(), 2);
    assert_eq!(views[0].groups[0].group_id, cousins.to_string());
    assert_eq!(views[0].groups[0].name, "Cousins");
    inst.group_remove(&gone).unwrap().unwrap();
    let views = show(&inst);
    assert_eq!(views[0].groups.len(), 1);
    assert_eq!(views[0].groups[0].name, "Cousins");
}

// ---- A relation on the invitation ------------------------------------------------------------

fn related(token: &str, kind: &str, of: &MemberId) -> NewInvitation {
    NewInvitation {
        relation: Some((kind.into(), of.clone())),
        ..invitation(token)
    }
}

#[test]
fn joining_with_a_relation_makes_the_member_and_the_fact_and_the_new_account_reads_its_relative() {
    let sb = Sandbox::new();
    let mut inst = sb.open();
    let anna = anna(&inst);
    let (_, hers) = inst.family_own_member(&anna, "Anna").unwrap();
    inst.invitation_create(related("fi1_aaa", "parent", &hers)).unwrap().unwrap();
    let joined = inst.join(joining("fi1_aaa", "rose")).unwrap().unwrap();

    let family = joined.family.clone().expect("the family was written");
    assert_eq!(inst.family().unwrap(), family);
    let mine = family.member_of(&joined.account_id).expect("a member for the account");
    assert_eq!(mine.name, "Grandma Rose");
    assert_eq!(family.relations.len(), 1);
    // "Rose is Anna's parent": the new member is `a`.
    assert_eq!(family.relations[0].kind, "parent");
    assert_eq!(family.relations[0].a, mine.member_id);
    assert_eq!(family.relations[0].b, hers);
    assert_eq!(
        fotela_core::family::relation_to(&family, &mine.member_id, &hers),
        Some("child")
    );
    assert_eq!(
        fotela_core::family::relation_to(&family, &hers, &mine.member_id),
        Some("parent")
    );
}

#[test]
fn an_invitation_without_a_relation_makes_no_member() {
    let sb = Sandbox::new();
    let mut inst = sb.open();
    anna(&inst);
    invite(&inst, "fi1_aaa");
    let joined = inst.join(joining("fi1_aaa", "rose")).unwrap().unwrap();
    assert!(joined.family.is_none());
    assert!(inst.family().unwrap().members.is_empty());
}

#[test]
fn an_invitation_whose_member_does_not_exist_or_whose_kind_is_unknown_is_refused_and_nothing_is_written() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let anna = anna(&inst);
    let (_, hers) = inst.family_own_member(&anna, "Anna").unwrap();
    let ghost = MemberId::from_u128(7);
    assert_eq!(
        inst.invitation_create(related("fi1_aaa", "parent", &ghost))
            .unwrap()
            .unwrap_err(),
        LinkRefusal::NoSuchMember
    );
    assert_eq!(
        inst.invitation_create(related("fi1_aaa", "cousin", &hers))
            .unwrap()
            .unwrap_err(),
        LinkRefusal::BadKind
    );
    assert!(on_disk(&sb).is_none());
}

#[test]
fn a_fact_the_checks_refuse_is_skipped_and_the_join_goes_on() {
    let sb = Sandbox::new();
    let mut inst = sb.open();
    anna(&inst);
    let (_, kit) = inst.family_member_create("Kit".into(), None).unwrap().unwrap();
    inst.invitation_create(related("fi1_aaa", "friend", &kit)).unwrap().unwrap();
    inst.family_member_remove(&kit).unwrap().unwrap();
    let joined = inst.join(joining("fi1_aaa", "rose")).unwrap().unwrap();
    let family = joined.family.unwrap();
    assert!(family.member_of(&joined.account_id).is_some());
    assert!(family.relations.is_empty());
}

#[test]
fn removing_an_account_keeps_its_member_with_its_name_and_relations() {
    let sb = Sandbox::new();
    let mut inst = sb.open();
    let anna = anna(&inst);
    let (_, hers) = inst.family_own_member(&anna, "Anna").unwrap();
    inst.invitation_create(related("fi1_aaa", "partner", &hers)).unwrap().unwrap();
    let joined = inst.join(joining("fi1_aaa", "rose")).unwrap().unwrap();
    let before = inst.family().unwrap();
    inst.account_remove(&joined.account_id, Some(&anna), Vec::new())
        .unwrap()
        .unwrap();
    let family = inst.family().unwrap();
    assert_eq!(family, before);
    let mine = family.member_of(&joined.account_id).unwrap().member_id.clone();
    let accounts = inst.accounts().unwrap();
    let shown = fotela_core::family::member_views(
        &family,
        &accounts,
        None,
        &family.members.iter().map(|m| m.member_id.clone()).collect(),
    );
    let view = shown.iter().find(|v| v.member_id == mine).unwrap();
    assert!(!view.has_account);
    assert_eq!(view.name, "Grandma Rose");
    assert_eq!(family.relations.len(), 1);
}

#[test]
fn tidying_erases_the_token_of_a_collect_link_whose_album_is_deleted_or_that_was_never_recorded() {
    use fotela_protocol::Op;
    let sb = Sandbox::new();
    let inst = sb.open();
    let collected = |album: &str, link: &LinkId| {
        inst.submit(
            "family",
            Op::AlbumCreate {
                album_id: album.into(),
                title: album.into(),
            },
            None,
            "anna",
        )
        .unwrap();
        inst.collect_token_put(link, album, format!("fc1_{album}")).unwrap();
        inst.submit(
            "family",
            Op::AlbumCollect {
                album_id: album.into(),
                link_id: link.to_string(),
                ends: None,
                on: true,
                review: true,
                guests_see: false,
            },
            None,
            "anna",
        )
        .unwrap();
    };
    let (live, deleted, orphan, fresh) = (
        LinkId::from_u128(1),
        LinkId::from_u128(2),
        LinkId::from_u128(3),
        LinkId::from_u128(4),
    );
    collected("01KEPT0000000000000000000A", &live);
    collected("01GONE0000000000000000000A", &deleted);
    inst.submit(
        "family",
        Op::AlbumDelete {
            album_id: "01GONE0000000000000000000A".into(),
        },
        None,
        "anna",
    )
    .unwrap();
    // Two tokens the journal never got: one left a day ago by a crash, one being made now.
    inst.collect_token_put(&orphan, "01LOST0000000000000000000A", "fc1_orphan".into())
        .unwrap();
    inst.collect_token_put(&fresh, "01NEWS0000000000000000000A", "fc1_fresh".into())
        .unwrap();
    edit(&sb, |d| {
        let l = d.links.iter_mut().find(|l| l.link_id == orphan).unwrap();
        l.created = at(T0 - 86_400 - 10);
    });

    let doc = inst.links_tidy().unwrap().expect("something changed");
    let by_id = |id: &LinkId| doc.links.iter().find(|l| &l.link_id == id).unwrap();
    assert_eq!(by_id(&live).token.as_deref(), Some("fc1_01KEPT0000000000000000000A"));
    assert_eq!(by_id(&fresh).token.as_deref(), Some("fc1_fresh"));
    for gone in [&deleted, &orphan] {
        assert_eq!(by_id(gone).token, None, "{gone}");
        assert!(by_id(gone).withdrawn.is_some(), "{gone}");
    }
    let text = String::from_utf8(on_disk(&sb).unwrap()).unwrap();
    assert!(!text.contains("fc1_orphan") && !text.contains("fc1_01GONE"), "{text}");
    assert_eq!(inst.links_tidy().unwrap(), None);
}

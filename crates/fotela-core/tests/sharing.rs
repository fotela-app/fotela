//! Groups, an owner sharing a library, leaving what was shared, and what is new to a person.

use crate::common;
use common::*;
use fotela_core::Instance;
use fotela_core::accounts::{AccountChange, NewAccount, PasswordCost, hash_password};
use fotela_core::sharing::{Grantee, ShareRefusal, access_view, effective_grants, group_views, groups_of, shared_libraries};
use fotela_protocol::{Account, AccountId, AccountsDoc, GroupId, Level, LibraryId, Role};

const CHEAP: PasswordCost = PasswordCost {
    memory_kib: 64,
    passes: 1,
};

fn make(inst: &Instance, login: &str, role: Role) -> AccountId {
    let new = NewAccount {
        login: login.into(),
        name: login.into(),
        role,
        password_hash: hash_password("a good password", CHEAP).unwrap(),
    };
    inst.account_create(new).unwrap().unwrap().1
}

fn member(inst: &Instance, login: &str) -> AccountId {
    make(inst, login, Role::Member)
}

/// A sandbox with libraries `family` and `trips`, an administrator and an instance.
fn setup() -> (Sandbox, Instance) {
    let sb = Sandbox::new();
    let mut inst = sb.open();
    inst.create_library("trips", Some("Trips")).unwrap();
    make(&inst, "root", Role::Administrator);
    (sb, inst)
}

fn lib(inst: &Instance, slug: &str) -> LibraryId {
    inst.libraries()
        .iter()
        .find(|l| l.slug.as_str() == slug)
        .unwrap()
        .library_id
        .clone()
}

fn account(doc: &AccountsDoc, id: &AccountId) -> Account {
    doc.accounts.iter().find(|a| &a.account_id == id).unwrap().clone()
}

fn level_of(doc: &AccountsDoc, id: &AccountId, library: &LibraryId) -> Option<Level> {
    effective_grants(doc, &account(doc, id))
        .iter()
        .find(|g| &g.library_id == library)
        .map(|g| g.level)
}

fn group(inst: &Instance, name: &str, members: Vec<AccountId>) -> GroupId {
    inst.group_create(name.into(), members).unwrap().unwrap().1
}

fn share(inst: &Instance, slug: &str, to: Grantee, level: Option<Level>) -> AccountsDoc {
    inst.library_share(slug, to, level).unwrap().unwrap()
}

fn make_owner(inst: &Instance, id: &AccountId, slug: &str) {
    let change = AccountChange {
        grants: Some(vec![(slug.into(), Level::Owner)]),
        ..Default::default()
    };
    inst.account_change(id, change).unwrap().unwrap();
}

fn on_disk(sb: &Sandbox) -> Vec<u8> {
    std::fs::read(sb.data().join("meta/system/accounts.json")).unwrap()
}

#[test]
fn a_groups_reader_grant_gives_its_members_reader_and_nobody_else() {
    let (_sb, inst) = setup();
    let (anna, bob) = (member(&inst, "anna"), member(&inst, "bob"));
    let g = group(&inst, "Cousins", vec![anna.clone()]);
    let family = lib(&inst, "family");
    let doc = share(&inst, "family", Grantee::Group(g), Some(Level::Reader));
    assert_eq!(level_of(&doc, &anna, &family), Some(Level::Reader));
    assert_eq!(level_of(&doc, &bob, &family), None);
}

#[test]
fn an_accounts_level_is_the_highest_of_its_own_and_its_groups() {
    let (_sb, inst) = setup();
    let anna = member(&inst, "anna");
    let g = group(&inst, "Cousins", vec![anna.clone()]);
    let family = lib(&inst, "family");
    share(&inst, "family", Grantee::Group(g), Some(Level::Writer));
    let doc = share(&inst, "family", Grantee::Account(anna.clone()), Some(Level::Reader));
    assert_eq!(level_of(&doc, &anna, &family), Some(Level::Writer));
    let doc = share(&inst, "family", Grantee::Account(anna.clone()), Some(Level::Writer));
    assert_eq!(level_of(&doc, &anna, &family), Some(Level::Writer));
    assert_eq!(effective_grants(&doc, &account(&doc, &anna)).len(), 1);
}

#[test]
fn joining_a_group_later_gives_the_library_and_leaving_the_group_takes_it_away() {
    let (_sb, inst) = setup();
    let anna = member(&inst, "anna");
    let g = group(&inst, "Cousins", vec![]);
    let family = lib(&inst, "family");
    let doc = share(&inst, "family", Grantee::Group(g.clone()), Some(Level::Reader));
    assert_eq!(level_of(&doc, &anna, &family), None);
    let doc = inst.group_change(&g, None, Some(vec![anna.clone()])).unwrap().unwrap();
    assert_eq!(level_of(&doc, &anna, &family), Some(Level::Reader));
    assert_eq!(groups_of(&doc, &anna), vec![g.clone()]);
    let doc = inst.group_change(&g, None, Some(vec![])).unwrap().unwrap();
    assert_eq!(level_of(&doc, &anna, &family), None);
    assert!(groups_of(&doc, &anna).is_empty());
}

#[test]
fn removing_a_group_takes_what_it_gave_and_a_new_group_of_the_same_name_gives_none_of_it() {
    let (_sb, inst) = setup();
    let anna = member(&inst, "anna");
    let g = group(&inst, "Cousins", vec![anna.clone()]);
    let family = lib(&inst, "family");
    share(&inst, "family", Grantee::Group(g.clone()), Some(Level::Reader));
    let doc = inst.group_remove(&g).unwrap().unwrap();
    assert_eq!(level_of(&doc, &anna, &family), None);
    let (doc, again) = inst.group_create("Cousins".into(), vec![anna.clone()]).unwrap().unwrap();
    assert_ne!(again, g);
    assert_eq!(level_of(&doc, &anna, &family), None);
    assert_eq!(inst.group_remove(&g).unwrap(), Err(ShareRefusal::NoSuchGroup));
}

#[test]
fn a_groups_grant_is_never_owner() {
    let (_sb, inst) = setup();
    let g = group(&inst, "Cousins", vec![]);
    assert_eq!(
        inst.library_share("family", Grantee::Group(g), Some(Level::Owner)).unwrap(),
        Err(ShareRefusal::OwnerLevel)
    );
}

#[test]
fn an_owner_gives_and_takes_reader_and_writer_to_an_account_and_to_a_group() {
    let (_sb, inst) = setup();
    let anna = member(&inst, "anna");
    let g = group(&inst, "Cousins", vec![]);
    let family = lib(&inst, "family");
    let doc = share(&inst, "family", Grantee::Account(anna.clone()), Some(Level::Reader));
    assert_eq!(level_of(&doc, &anna, &family), Some(Level::Reader));
    let doc = share(&inst, "family", Grantee::Account(anna.clone()), Some(Level::Writer));
    assert_eq!(level_of(&doc, &anna, &family), Some(Level::Writer));
    let doc = share(&inst, "family", Grantee::Account(anna.clone()), None);
    assert_eq!(level_of(&doc, &anna, &family), None);
    let doc = share(&inst, "family", Grantee::Group(g.clone()), Some(Level::Writer));
    assert_eq!(access_view(&doc, &family).groups[0].level, Level::Writer);
    let doc = share(&inst, "family", Grantee::Group(g), None);
    assert!(access_view(&doc, &family).groups.is_empty());
}

#[test]
fn giving_owner_is_refused_and_taking_an_owners_grant_is_refused() {
    let (sb, inst) = setup();
    let anna = member(&inst, "anna");
    let bob = member(&inst, "bob");
    make_owner(&inst, &anna, "family");
    let before = on_disk(&sb);
    assert_eq!(
        inst.library_share("family", Grantee::Account(bob), Some(Level::Owner))
            .unwrap(),
        Err(ShareRefusal::OwnerLevel)
    );
    assert_eq!(
        inst.library_share("family", Grantee::Account(anna.clone()), None).unwrap(),
        Err(ShareRefusal::IsOwner)
    );
    assert_eq!(
        inst.library_share("family", Grantee::Account(anna), Some(Level::Reader))
            .unwrap(),
        Err(ShareRefusal::IsOwner)
    );
    assert_eq!(on_disk(&sb), before);
}

#[test]
fn giving_to_a_disabled_ended_or_removed_account_is_refused() {
    let (_sb, inst) = setup();
    let (a, b, c) = (member(&inst, "anna"), member(&inst, "bob"), member(&inst, "cy"));
    let disable = AccountChange {
        disabled: Some(true),
        ..Default::default()
    };
    inst.account_change(&a, disable).unwrap().unwrap();
    let end = AccountChange {
        ends: Some(Some(fotela_protocol::Timestamp::from_unix_seconds(1_000))),
        ..Default::default()
    };
    inst.account_change(&b, end).unwrap().unwrap();
    inst.account_remove(&c, None, vec![]).unwrap().unwrap();
    for id in [a, b] {
        assert_eq!(
            inst.library_share("family", Grantee::Account(id), Some(Level::Reader))
                .unwrap(),
            Err(ShareRefusal::AccountNotUsable)
        );
    }
    assert_eq!(
        inst.library_share("family", Grantee::Account(c), Some(Level::Reader))
            .unwrap(),
        Err(ShareRefusal::NoSuchAccount)
    );
    assert_eq!(
        inst.library_share("nowhere", Grantee::Account(AccountId::from_u128(1)), None)
            .unwrap(),
        Err(ShareRefusal::NoSuchLibrary("nowhere".into()))
    );
}

#[test]
fn leaving_a_direct_grant_removes_it() {
    let (_sb, inst) = setup();
    let anna = member(&inst, "anna");
    let family = lib(&inst, "family");
    share(&inst, "family", Grantee::Account(anna.clone()), Some(Level::Writer));
    let doc = inst.library_leave("family", &anna).unwrap().unwrap();
    assert_eq!(level_of(&doc, &anna, &family), None);
    assert!(account(&doc, &anna).left.is_empty());
}

#[test]
fn leaving_what_a_group_gives_marks_it_left_and_the_groups_other_members_keep_it() {
    let (_sb, inst) = setup();
    let (anna, bob) = (member(&inst, "anna"), member(&inst, "bob"));
    let g = group(&inst, "Cousins", vec![anna.clone(), bob.clone()]);
    let family = lib(&inst, "family");
    share(&inst, "family", Grantee::Group(g), Some(Level::Reader));
    let doc = inst.library_leave("family", &anna).unwrap().unwrap();
    assert_eq!(account(&doc, &anna).left, vec![family.clone()]);
    assert_eq!(level_of(&doc, &anna, &family), None);
    assert_eq!(level_of(&doc, &bob, &family), Some(Level::Reader));
    assert_eq!(inst.library_leave("family", &anna).unwrap(), Err(ShareRefusal::NotShared));
}

#[test]
fn a_grant_by_name_after_leaving_gives_the_library_back() {
    let (_sb, inst) = setup();
    let anna = member(&inst, "anna");
    let g = group(&inst, "Cousins", vec![anna.clone()]);
    let family = lib(&inst, "family");
    share(&inst, "family", Grantee::Group(g.clone()), Some(Level::Reader));
    inst.library_leave("family", &anna).unwrap().unwrap();
    let doc = share(&inst, "family", Grantee::Account(anna.clone()), Some(Level::Writer));
    assert!(account(&doc, &anna).left.is_empty());
    assert_eq!(level_of(&doc, &anna, &family), Some(Level::Writer));
    // The same through an administrator's change of the account's grants.
    let doc = inst.library_leave("family", &anna).unwrap().unwrap();
    assert_eq!(level_of(&doc, &anna, &family), None);
    let change = AccountChange {
        grants: Some(vec![("family".into(), Level::Reader)]),
        ..Default::default()
    };
    let doc = inst.account_change(&anna, change).unwrap().unwrap();
    assert!(account(&doc, &anna).left.is_empty());
    assert_eq!(level_of(&doc, &anna, &family), Some(Level::Reader));
}

#[test]
fn an_owner_cannot_leave() {
    let (sb, inst) = setup();
    let anna = member(&inst, "anna");
    make_owner(&inst, &anna, "family");
    let before = on_disk(&sb);
    assert_eq!(
        inst.library_leave("family", &anna).unwrap(),
        Err(ShareRefusal::OwnerCannotLeave)
    );
    assert_eq!(on_disk(&sb), before);
}

#[test]
fn leaving_what_is_not_shared_is_refused() {
    let (sb, inst) = setup();
    let anna = member(&inst, "anna");
    let before = on_disk(&sb);
    assert_eq!(inst.library_leave("family", &anna).unwrap(), Err(ShareRefusal::NotShared));
    assert_eq!(
        inst.library_leave("nowhere", &anna).unwrap(),
        Err(ShareRefusal::NoSuchLibrary("nowhere".into()))
    );
    assert_eq!(
        inst.library_leave("family", &AccountId::from_u128(7)).unwrap(),
        Err(ShareRefusal::NoSuchAccount)
    );
    assert_eq!(on_disk(&sb), before);
}

#[test]
fn a_new_grant_has_a_since_and_changing_its_level_keeps_it() {
    let (_sb, inst) = setup();
    let anna = member(&inst, "anna");
    let doc = share(&inst, "family", Grantee::Account(anna.clone()), Some(Level::Reader));
    let since = account(&doc, &anna).grants[0].since;
    assert!(since.is_some());
    let doc = share(&inst, "family", Grantee::Account(anna.clone()), Some(Level::Writer));
    assert_eq!(account(&doc, &anna).grants[0].since, since);
    assert_eq!(account(&doc, &anna).grants[0].level, Level::Writer);
    let change = AccountChange {
        grants: Some(vec![("family".into(), Level::Reader), ("trips".into(), Level::Reader)]),
        ..Default::default()
    };
    let doc = inst.account_change(&anna, change).unwrap().unwrap();
    let grants = account(&doc, &anna).grants;
    assert!(grants.iter().all(|g| g.since.is_some()));
    assert!(grants.iter().any(|g| g.since == since));
}

#[test]
fn a_shared_library_is_new_until_the_account_says_it_looked() {
    let (_sb, inst) = setup();
    let anna = member(&inst, "anna");
    share(&inst, "family", Grantee::Account(anna.clone()), Some(Level::Reader));
    let doc = inst.accounts().unwrap();
    let shown = shared_libraries(&doc, &account(&doc, &anna), inst.libraries());
    assert_eq!(shown.len(), 1);
    assert_eq!(
        (shown[0].slug.as_str(), shown[0].name.as_str(), shown[0].new),
        ("family", "Family", true)
    );
    let doc = inst.shared_seen(&anna).unwrap().unwrap();
    assert!(!shared_libraries(&doc, &account(&doc, &anna), inst.libraries())[0].new);
    let doc = share(&inst, "trips", Grantee::Account(anna.clone()), Some(Level::Reader));
    let shown = shared_libraries(&doc, &account(&doc, &anna), inst.libraries());
    assert_eq!(
        shown.iter().map(|s| (s.slug.as_str(), s.new)).collect::<Vec<_>>(),
        vec![("family", false), ("trips", true)]
    );
    let root = doc.accounts.iter().find(|a| a.role == Role::Administrator).unwrap();
    assert!(shared_libraries(&doc, root, inst.libraries()).is_empty());
}

#[test]
fn a_member_of_a_group_who_is_removed_is_in_no_group() {
    let (_sb, inst) = setup();
    let (anna, bob) = (member(&inst, "anna"), member(&inst, "bob"));
    let g = group(&inst, "Cousins", vec![anna.clone(), bob.clone()]);
    let doc = inst.account_remove(&anna, None, vec![]).unwrap().unwrap();
    assert!(groups_of(&doc, &anna).is_empty());
    assert!(effective_grants(&doc, &account(&doc, &anna)).is_empty());
    let views = group_views(&doc);
    assert_eq!(views[0].group_id, g.to_string());
    assert_eq!(views[0].members.len(), 1);
    assert_eq!(views[0].members[0].account_id, bob.to_string());
    assert_eq!(
        inst.group_create("Other".into(), vec![anna]).unwrap(),
        Err(ShareRefusal::NoSuchAccount)
    );
}

#[test]
fn group_names_are_unique_whatever_their_case() {
    let (_sb, inst) = setup();
    let g = group(&inst, "Cousins", vec![]);
    let other = group(&inst, "Friends", vec![]);
    assert_eq!(
        inst.group_create("  cOUSINS ".into(), vec![]).unwrap(),
        Err(ShareRefusal::GroupNameTaken)
    );
    assert_eq!(
        inst.group_change(&other, Some("COUSINS".into()), None).unwrap(),
        Err(ShareRefusal::GroupNameTaken)
    );
    // Its own name, in another case, is allowed.
    inst.group_change(&g, Some("cousins".into()), None).unwrap().unwrap();
    assert_eq!(inst.group_create(" ".into(), vec![]).unwrap(), Err(ShareRefusal::BadName));
}

#[test]
fn a_refused_change_leaves_the_document_byte_for_byte() {
    let (sb, inst) = setup();
    let anna = member(&inst, "anna");
    let g = group(&inst, "Cousins", vec![anna.clone()]);
    let before = on_disk(&sb);
    let ghost = AccountId::from_u128(99);
    let ghost_group = GroupId::from_u128(99);
    assert!(inst.group_create("Cousins".into(), vec![]).unwrap().is_err());
    assert!(inst.group_create("New".into(), vec![ghost.clone()]).unwrap().is_err());
    assert!(inst.group_change(&ghost_group, None, None).unwrap().is_err());
    assert!(inst.group_change(&g, Some("".into()), None).unwrap().is_err());
    assert!(inst.group_remove(&ghost_group).unwrap().is_err());
    assert!(
        inst.library_share("family", Grantee::Group(ghost_group), Some(Level::Reader))
            .unwrap()
            .is_err()
    );
    assert!(
        inst.library_share("family", Grantee::Account(ghost.clone()), Some(Level::Reader))
            .unwrap()
            .is_err()
    );
    assert!(inst.shared_seen(&ghost).unwrap().is_err());
    assert!(inst.library_leave("family", &anna).unwrap().is_err());
    assert_eq!(on_disk(&sb), before);
    // Taking a grant that does not exist changes nothing and is not a refusal.
    assert!(inst.library_share("family", Grantee::Account(anna), None).unwrap().is_ok());
    assert_eq!(on_disk(&sb), before);
}

#[test]
fn an_administrator_has_its_own_grants_only_and_a_group_grant_is_the_earliest_since_of_the_highest_level() {
    let (_sb, inst) = setup();
    let anna = member(&inst, "anna");
    let g1 = group(&inst, "A", vec![anna.clone()]);
    let g2 = group(&inst, "B", vec![anna.clone()]);
    let family = lib(&inst, "family");
    let first = share(&inst, "family", Grantee::Group(g1), Some(Level::Reader));
    let first_since = first.groups[0].grants[0].since.unwrap();
    share(&inst, "family", Grantee::Group(g2), Some(Level::Reader));
    let doc = inst.accounts().unwrap();
    let got = effective_grants(&doc, &account(&doc, &anna));
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].library_id, family);
    assert_eq!(got[0].since, Some(first_since));
    let root = doc.accounts.iter().find(|a| a.role == Role::Administrator).unwrap().clone();
    let mut doc2 = doc.clone();
    doc2.groups[0].members.push(root.account_id.clone());
    assert!(effective_grants(&doc2, &root).is_empty());
}

#[test]
fn an_owner_takes_access_away_from_an_account_that_is_disabled() {
    let (_sb, inst) = setup();
    let anna = member(&inst, "anna");
    share(&inst, "family", Grantee::Account(anna.clone()), Some(Level::Reader));
    let disable = AccountChange {
        disabled: Some(true),
        ..Default::default()
    };
    inst.account_change(&anna, disable).unwrap().unwrap();
    let doc = share(&inst, "family", Grantee::Account(anna.clone()), None);
    assert!(account(&doc, &anna).grants.is_empty());
}

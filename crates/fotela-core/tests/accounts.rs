//! The account document: its rules, what survives a change, and that only a
//! document that can be read counts as one.

use crate::common;
use common::*;
use fotela_core::accounts::{
    ACCOUNTS_SHOWN, AccountChange, MAX_DEVICES, NewAccount, NewDevice, PasswordCost, Refusal, by_outside_id, device_token_hash,
    device_views, hash_password, new_device_token, proof_key, usable, verify_password, views,
};
use fotela_core::{Error, Instance, VerifyOptions};
use fotela_protocol::accounts::{PASSWORD_OUTSIDE, Proof};
use fotela_protocol::{AccountId, AccountsDoc, DEVICE_BY_CODE, DeviceId, Grant, Group, GroupId, Level, Role, Timestamp};
use std::fs;
use std::path::PathBuf;

const CHEAP: PasswordCost = PasswordCost {
    memory_kib: 64,
    passes: 1,
};

fn doc_path(sb: &Sandbox) -> PathBuf {
    sb.data().join("meta/system/accounts.json")
}

fn on_disk(sb: &Sandbox) -> Option<Vec<u8>> {
    fs::read(doc_path(sb)).ok()
}

fn new(login: &str, role: Role) -> NewAccount {
    NewAccount {
        login: login.into(),
        name: format!("Person {login}"),
        role,
        password_hash: hash_password("a good password", CHEAP).unwrap(),
    }
}

/// Create an account that must be accepted; returns its id.
fn create(inst: &Instance, login: &str, role: Role) -> AccountId {
    inst.account_create(new(login, role)).unwrap().unwrap().1
}

fn change(inst: &Instance, id: &AccountId, change: AccountChange) -> Result<AccountsDoc, Refusal> {
    inst.account_change(id, change).unwrap()
}

#[test]
fn a_directory_without_the_document_has_no_accounts() {
    let sb = Sandbox::new();
    assert_eq!(sb.open().accounts().unwrap(), AccountsDoc::empty());
    assert_eq!(sb.open_read_only().accounts().unwrap(), AccountsDoc::empty());
    assert!(on_disk(&sb).is_none());
}

#[test]
fn the_first_account_must_be_an_administrator() {
    let sb = Sandbox::new();
    let inst = sb.open();
    assert_eq!(
        inst.account_create(new("ben", Role::Member)).unwrap().unwrap_err(),
        Refusal::FirstMustBeAdministrator
    );
    assert!(on_disk(&sb).is_none());
    create(&inst, "anna", Role::Administrator);
    let (doc, ben) = inst.account_create(new("ben", Role::Member)).unwrap().unwrap();
    assert_eq!(doc.accounts.len(), 2);
    assert_eq!(doc.accounts[1].account_id, ben);
    assert_eq!(doc.accounts[1].role, Role::Member);
}

#[test]
fn an_account_survives_reopening_the_directory() {
    let sb = Sandbox::new();
    let (doc, id) = sb.open().account_create(new("Anna", Role::Administrator)).unwrap().unwrap();
    let account = &doc.accounts[0];
    assert_eq!(account.account_id, id);
    assert_eq!(account.login, "anna");
    assert_eq!(account.name, "Person Anna");
    assert!(!account.disabled && account.grants.is_empty() && account.extra.is_empty());
    assert!(verify_password("a good password", &account.password));
    assert_eq!(sb.open().accounts().unwrap(), doc);
    assert_eq!(sb.open_read_only().accounts().unwrap(), doc);
}

#[test]
fn a_login_name_is_taken_whatever_its_case() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let anna = create(&inst, "anna", Role::Administrator);
    let ben = create(&inst, "ben", Role::Member);
    change(
        &inst,
        &ben,
        AccountChange {
            disabled: Some(true),
            ..Default::default()
        },
    )
    .unwrap();
    for login in ["anna", "ANNA", "Anna", "ben", "BEN"] {
        assert_eq!(
            inst.account_create(new(login, Role::Member)).unwrap().unwrap_err(),
            Refusal::LoginTaken,
            "{login}"
        );
    }
    assert_eq!(inst.accounts().unwrap().accounts.len(), 2);
    assert_ne!(anna, ben);
}

#[test]
fn bad_fields_of_a_new_account_are_refused() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let refused = |n: NewAccount| inst.account_create(n).unwrap().unwrap_err();
    assert_eq!(
        refused(NewAccount {
            login: "an na".into(),
            ..new("x", Role::Administrator)
        }),
        Refusal::BadLogin
    );
    assert_eq!(
        refused(NewAccount {
            name: " ".into(),
            ..new("anna", Role::Administrator)
        }),
        Refusal::BadName
    );
    assert_eq!(
        refused(NewAccount {
            password_hash: "a good password".into(),
            ..new("anna", Role::Administrator)
        }),
        Refusal::BadPassword
    );
    assert!(on_disk(&sb).is_none());
}

#[test]
fn setup_is_refused_once_an_account_exists() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let (doc, id) = inst.account_setup(new("anna", Role::Member)).unwrap().unwrap();
    assert_eq!(doc.accounts.len(), 1);
    assert_eq!(
        (&doc.accounts[0].account_id, doc.accounts[0].role),
        (&id, Role::Administrator)
    );
    let before = on_disk(&sb).unwrap();
    assert_eq!(
        inst.account_setup(new("ben", Role::Administrator)).unwrap().unwrap_err(),
        Refusal::AccountsExist
    );
    assert_eq!(on_disk(&sb).unwrap(), before);
}

#[test]
fn the_last_enabled_administrator_cannot_be_disabled_or_demoted() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let anna = create(&inst, "anna", Role::Administrator);
    let ben = create(&inst, "ben", Role::Member);
    let disable = || AccountChange {
        disabled: Some(true),
        ..Default::default()
    };
    let demote = || AccountChange {
        role: Some(Role::Member),
        ..Default::default()
    };
    let both = || AccountChange {
        role: Some(Role::Member),
        disabled: Some(true),
        ..Default::default()
    };
    let before = on_disk(&sb).unwrap();
    assert_eq!(change(&inst, &anna, disable()), Err(Refusal::LastAdministrator));
    assert_eq!(change(&inst, &anna, demote()), Err(Refusal::LastAdministrator));
    assert_eq!(change(&inst, &anna, both()), Err(Refusal::LastAdministrator));
    assert_eq!(on_disk(&sb).unwrap(), before);

    // A disabled administrator does not count.
    change(
        &inst,
        &ben,
        AccountChange {
            role: Some(Role::Administrator),
            disabled: Some(true),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(change(&inst, &anna, disable()), Err(Refusal::LastAdministrator));
    assert_eq!(change(&inst, &anna, demote()), Err(Refusal::LastAdministrator));
    assert_eq!(change(&inst, &anna, both()), Err(Refusal::LastAdministrator));
    // Nor does one who is demoted in the same change that enables it.
    assert_eq!(
        change(
            &inst,
            &ben,
            AccountChange {
                role: Some(Role::Member),
                disabled: Some(false),
                ..Default::default()
            }
        )
        .map(|_| ()),
        Ok(())
    );
    assert_eq!(change(&inst, &anna, disable()), Err(Refusal::LastAdministrator));
    change(
        &inst,
        &ben,
        AccountChange {
            role: Some(Role::Administrator),
            disabled: Some(true),
            ..Default::default()
        },
    )
    .unwrap();

    // Once a second enabled administrator exists, either may go.
    change(
        &inst,
        &ben,
        AccountChange {
            disabled: Some(false),
            ..Default::default()
        },
    )
    .unwrap();
    let doc = change(&inst, &anna, demote()).unwrap();
    assert_eq!(doc.accounts[0].role, Role::Member);
    assert_eq!(change(&inst, &ben, disable()), Err(Refusal::LastAdministrator));
    change(
        &inst,
        &anna,
        AccountChange {
            role: Some(Role::Administrator),
            ..Default::default()
        },
    )
    .unwrap();
    let doc = change(&inst, &ben, disable()).unwrap();
    assert!(doc.accounts[1].disabled);
}

#[test]
fn changing_an_account_that_does_not_exist_is_refused() {
    let sb = Sandbox::new();
    let inst = sb.open();
    create(&inst, "anna", Role::Administrator);
    let before = on_disk(&sb).unwrap();
    let nobody = AccountId::from_u128(12345);
    assert_eq!(change(&inst, &nobody, AccountChange::default()), Err(Refusal::NoSuchAccount));
    assert_eq!(on_disk(&sb).unwrap(), before);
}

#[test]
fn grants_name_libraries_by_slug_and_are_stored_by_id() {
    let sb = Sandbox::new();
    sb.open().create_library("trips", None).unwrap();
    let inst = sb.open();
    let id_of = |slug: &str| inst.library(slug).unwrap().library_id.clone();
    create(&inst, "anna", Role::Administrator);
    let ben = create(&inst, "ben", Role::Member);
    let grants = vec![
        ("trips".to_owned(), Level::Reader),
        ("family".to_owned(), Level::Writer),
        ("family".to_owned(), Level::Owner),
    ];
    let doc = change(
        &inst,
        &ben,
        AccountChange {
            grants: Some(grants),
            ..Default::default()
        },
    )
    .unwrap();
    let stored: Vec<_> = doc.accounts[1]
        .grants
        .iter()
        .map(|g| (g.library_id.clone(), g.level))
        .collect();
    let mut wanted = vec![(id_of("family"), Level::Owner), (id_of("trips"), Level::Reader)];
    wanted.sort();
    assert_eq!(stored, wanted);
    assert_eq!(inst.accounts().unwrap(), doc);

    // Named in the other order, the stored list is the same.
    let grants = vec![
        ("family".to_owned(), Level::Writer),
        ("trips".to_owned(), Level::Reader),
        ("family".to_owned(), Level::Owner),
    ];
    let again = change(
        &inst,
        &ben,
        AccountChange {
            grants: Some(grants),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(again, doc);

    // An unknown slug changes nothing, not even the grants named before it.
    let before = on_disk(&sb).unwrap();
    let grants = vec![("family".to_owned(), Level::Reader), ("holidays".to_owned(), Level::Reader)];
    assert_eq!(
        change(
            &inst,
            &ben,
            AccountChange {
                grants: Some(grants),
                name: Some("Ben".into()),
                ..Default::default()
            }
        ),
        Err(Refusal::NoSuchLibrary("holidays".into()))
    );
    assert_eq!(on_disk(&sb).unwrap(), before);

    // An empty list removes every grant.
    let doc = change(
        &inst,
        &ben,
        AccountChange {
            grants: Some(vec![]),
            ..Default::default()
        },
    )
    .unwrap();
    assert!(doc.accounts[1].grants.is_empty());
}

#[test]
fn a_refusal_leaves_the_document_byte_for_byte() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let anna = create(&inst, "anna", Role::Administrator);
    let before = on_disk(&sb).unwrap();
    let refusals = [
        inst.account_create(new("Anna", Role::Member)).unwrap().map(|_| ()),
        inst.account_create(new("", Role::Member)).unwrap().map(|_| ()),
        inst.account_setup(new("ben", Role::Member)).unwrap().map(|_| ()),
        change(
            &inst,
            &anna,
            AccountChange {
                name: Some("\u{0}".into()),
                ..Default::default()
            },
        )
        .map(|_| ()),
        change(
            &inst,
            &anna,
            AccountChange {
                password_hash: Some("plain".into()),
                ..Default::default()
            },
        )
        .map(|_| ()),
        change(
            &inst,
            &anna,
            AccountChange {
                name: Some("Anna".into()),
                disabled: Some(true),
                ..Default::default()
            },
        )
        .map(|_| ()),
    ];
    for (n, refusal) in refusals.iter().enumerate() {
        assert!(refusal.is_err(), "case {n}");
    }
    assert_eq!(on_disk(&sb).unwrap(), before);
    assert_eq!(inst.accounts().unwrap().accounts[0].name, "Person anna");
}

#[test]
fn a_changed_password_hash_is_stored_as_given() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let anna = create(&inst, "anna", Role::Administrator);
    let hash = hash_password("another password", CHEAP).unwrap();
    let doc = change(
        &inst,
        &anna,
        AccountChange {
            password_hash: Some(hash.clone()),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(doc.accounts[0].password, hash);
    assert!(!verify_password("a good password", &doc.accounts[0].password));
}

#[test]
fn unknown_keys_survive_a_change() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let anna = create(&inst, "anna", Role::Administrator);
    let family = inst.library("family").unwrap().library_id.clone();
    let mut value: serde_json::Value = serde_json::from_slice(&on_disk(&sb).unwrap()).unwrap();
    value["zeta"] = serde_json::json!([1]);
    value["accounts"][0]["avatar"] = "a.png".into();
    value["accounts"][0]["grants"] = serde_json::json!([
        {"library_id": family.as_str(), "level": "reader", "until": "2027-01-01"},
        {"library_id": AccountId::from_u128(77).as_str(), "level": "owner", "note": "gone"},
    ]);
    fs::write(doc_path(&sb), serde_json::to_vec_pretty(&value).unwrap()).unwrap();

    change(
        &inst,
        &anna,
        AccountChange {
            name: Some("Anna".into()),
            ..Default::default()
        },
    )
    .unwrap();
    let written: serde_json::Value = serde_json::from_slice(&on_disk(&sb).unwrap()).unwrap();
    assert_eq!(written["zeta"], serde_json::json!([1]));
    let account = &written["accounts"][0];
    assert_eq!(account["name"], "Anna");
    assert_eq!(account["avatar"], "a.png");
    // Grants not replaced are kept, even on a library that no longer exists.
    assert_eq!(account["grants"][0]["until"], "2027-01-01");
    assert_eq!(account["grants"][1]["note"], "gone");

    // Replaced, a grant on a library that is gone is dropped.
    let grants = Some(vec![("family".to_owned(), Level::Writer)]);
    change(
        &inst,
        &anna,
        AccountChange {
            grants,
            ..Default::default()
        },
    )
    .unwrap();
    let written: serde_json::Value = serde_json::from_slice(&on_disk(&sb).unwrap()).unwrap();
    let account = &written["accounts"][0];
    assert_eq!(written["zeta"], serde_json::json!([1]));
    assert_eq!(account["avatar"], "a.png");
    assert_eq!(account["grants"].as_array().unwrap().len(), 1);
    assert_eq!(account["grants"][0]["library_id"], family.as_str());
    assert_eq!(account["grants"][0]["level"], "writer");
}

#[test]
fn a_truncated_document_is_an_error_not_an_empty_list() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let anna = create(&inst, "anna", Role::Administrator);
    let bytes = on_disk(&sb).unwrap();
    fs::write(doc_path(&sb), &bytes[..bytes.len() / 2]).unwrap();
    match inst.accounts() {
        Err(Error::Damaged(why)) => {
            assert!(why.starts_with(&format!("{ACCOUNTS_SHOWN} cannot be read: ")), "{why}");
            assert!(!why.contains("$argon2id$"), "{why}");
        }
        other => panic!("{other:?}"),
    }
    // And nothing is written over it.
    assert!(matches!(
        inst.account_create(new("ben", Role::Administrator)),
        Err(Error::Damaged(_))
    ));
    assert!(matches!(
        inst.account_setup(new("ben", Role::Administrator)),
        Err(Error::Damaged(_))
    ));
    let rename = AccountChange {
        name: Some("Anna".into()),
        ..Default::default()
    };
    assert!(matches!(inst.account_change(&anna, rename), Err(Error::Damaged(_))));
    assert_eq!(on_disk(&sb).unwrap(), &bytes[..bytes.len() / 2]);
    drop(inst);
    assert!(matches!(sb.open_read_only().accounts(), Err(Error::Damaged(_))));
}

#[test]
fn verify_reports_a_document_that_cannot_be_read() {
    let sb = Sandbox::new();
    create(&sb.open(), "anna", Role::Administrator);
    let report = sb.open_read_only().verify(None, VerifyOptions { full: true }).unwrap();
    assert!(report.ok(), "{report:#?}");

    fs::write(doc_path(&sb), b"{\"v\": 1, \"accounts\": [").unwrap();
    for only in [None, Some("family")] {
        let report = sb.open_read_only().verify(only, VerifyOptions::default()).unwrap();
        let issues: Vec<_> = report.errors.iter().filter(|i| i.kind == "accounts-unreadable").collect();
        assert_eq!(issues.len(), 1, "{report:#?}");
        assert_eq!(issues[0].library, "");
        assert_eq!(issues[0].subject, ACCOUNTS_SHOWN);
        assert!(issues[0].detail.contains("cannot be read"), "{report:#?}");
    }
}

#[test]
fn the_views_carry_no_hash() {
    let sb = Sandbox::new();
    let inst = sb.open();
    create(&inst, "anna", Role::Administrator);
    let ben = create(&inst, "ben", Role::Member);
    let grants = Some(vec![("family".to_owned(), Level::Reader)]);
    let doc = change(
        &inst,
        &ben,
        AccountChange {
            grants,
            ..Default::default()
        },
    )
    .unwrap();
    let shown = views(&doc, inst.libraries());
    assert_eq!(shown.len(), 2);
    assert_eq!((shown[0].login.as_str(), shown[1].login.as_str()), ("anna", "ben"));
    assert_eq!(shown[1].account_id, ben.to_string());
    assert_eq!(shown[1].grants[0].library, "family");
    let text = serde_json::to_string(&shown).unwrap();
    assert!(!text.contains("$argon2id$") && !text.contains("password"), "{text}");
    assert!(text.contains("\"library\":\"family\""), "{text}");

    // A grant on a library no library has is left out.
    assert!(views(&doc, &[])[1].grants.is_empty());
}

#[test]
fn removing_the_index_changes_no_account() {
    let sb = Sandbox::new();
    let inst = sb.open();
    create(&inst, "anna", Role::Administrator);
    let ben = create(&inst, "ben", Role::Member);
    let grants = Some(vec![("family".to_owned(), Level::Writer)]);
    let doc = change(
        &inst,
        &ben,
        AccountChange {
            grants,
            ..Default::default()
        },
    )
    .unwrap();
    drop(inst);
    let before = on_disk(&sb).unwrap();
    fs::remove_dir_all(sb.data().join("db")).unwrap();
    assert_eq!(sb.open().accounts().unwrap(), doc);
    assert_eq!(on_disk(&sb).unwrap(), before);
}

/// The stored password hash of an account.
fn proof_of(inst: &Instance, id: &AccountId) -> [u8; 32] {
    proof_key(
        inst.accounts()
            .unwrap()
            .accounts
            .iter()
            .find(|a| &a.account_id == id)
            .unwrap(),
    )
}

fn device_for(inst: &Instance, id: &AccountId, name: &str) -> NewDevice {
    NewDevice {
        account_id: id.clone(),
        name: name.into(),
        token_hash: device_token_hash(&new_device_token().unwrap()),
        verified: proof_of(inst, id),
        by: None,
    }
}

/// Add a device that must be accepted; returns its id.
fn add_device(inst: &Instance, id: &AccountId, name: &str) -> DeviceId {
    inst.device_add(device_for(inst, id, name)).unwrap().unwrap().1
}

fn device_refusal(inst: &Instance, new: NewDevice) -> Refusal {
    inst.device_add(new).unwrap().unwrap_err()
}

#[test]
fn a_device_is_added_to_its_account_and_listed_without_its_hash() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let anna = create(&inst, "anna", Role::Administrator);
    let token = new_device_token().unwrap();
    let hash = device_token_hash(&token);
    let (doc, id) = inst
        .device_add(NewDevice {
            token_hash: hash.clone(),
            ..device_for(&inst, &anna, "Anna's phone")
        })
        .unwrap()
        .unwrap();
    assert_eq!(doc.devices.len(), 1);
    let device = &doc.devices[0];
    assert_eq!(
        (&device.device_id, &device.account_id, device.name.as_str()),
        (&id, &anna, "Anna's phone")
    );
    assert_eq!(device.token, hash);
    assert!(device.extra.is_empty());
    assert_eq!(inst.accounts().unwrap(), doc);

    let shown = device_views(&doc);
    assert_eq!(shown.len(), 1);
    assert_eq!(
        (
            shown[0].device_id.as_str(),
            shown[0].account_id.as_str(),
            shown[0].login.as_str()
        ),
        (id.to_string().as_str(), anna.to_string().as_str(), "anna")
    );
    assert_eq!((shown[0].name.as_str(), shown[0].created), ("Anna's phone", device.created));
    let text = serde_json::to_string(&shown).unwrap();
    assert!(
        !text.contains("blake3") && !text.contains(&hash) && !text.contains(&token),
        "{text}"
    );
}

#[test]
fn how_a_device_was_added_is_kept_when_the_document_is_written_again() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let anna = create(&inst, "anna", Role::Administrator);
    inst.device_add(NewDevice {
        by: Some(DEVICE_BY_CODE.into()),
        ..device_for(&inst, &anna, "by a code")
    })
    .unwrap()
    .unwrap();
    add_device(&inst, &anna, "by the password");
    let kept: Vec<Option<String>> = (inst.accounts().unwrap().devices.into_iter()).map(|d| d.by).collect();
    assert_eq!(kept, [Some("code".to_owned()), None]);
}

#[test]
fn a_token_is_fd1_and_64_hex_characters_and_two_are_never_the_same() {
    let a = new_device_token().unwrap();
    let b = new_device_token().unwrap();
    for token in [&a, &b] {
        let hex = token.strip_prefix("fd1_").expect(token);
        assert_eq!(hex.len(), 64, "{token}");
        assert!(hex.chars().all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c)), "{token}");
    }
    assert_ne!(a, b);
}

#[test]
fn the_stored_hash_is_blake3_of_the_token_and_not_the_token() {
    let token = new_device_token().unwrap();
    let hash = device_token_hash(&token);
    assert_eq!(hash, format!("blake3:{}", blake3::hash(token.as_bytes()).to_hex()));
    assert_eq!(hash.len(), "blake3:".len() + 64);
    assert!(!hash.contains(&token));
    assert_eq!(hash, device_token_hash(&token));
    assert_ne!(hash, device_token_hash("fd1_other"));

    let sb = Sandbox::new();
    let inst = sb.open();
    let anna = create(&inst, "anna", Role::Administrator);
    add_device(&inst, &anna, "phone");
    let text = String::from_utf8(on_disk(&sb).unwrap()).unwrap();
    assert!(!text.contains("fd1_"), "{text}");
}

#[test]
fn a_device_name_is_trimmed_and_an_empty_or_too_long_one_is_refused() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let anna = create(&inst, "anna", Role::Administrator);
    let (doc, _) = inst.device_add(device_for(&inst, &anna, "  Phone \t")).unwrap().unwrap();
    assert_eq!(doc.devices[0].name, "Phone");
    let (doc, _) = inst.device_add(device_for(&inst, &anna, &"本".repeat(64))).unwrap().unwrap();
    assert_eq!(doc.devices[1].name.chars().count(), 64);
    for name in ["", "   ", "\t", "a\nb", "a\u{7}", &"a".repeat(65)] {
        assert_eq!(
            device_refusal(&inst, device_for(&inst, &anna, name)),
            Refusal::BadDeviceName,
            "{name:?}"
        );
    }
    assert_eq!(inst.accounts().unwrap().devices.len(), 2);
}

#[test]
fn the_51st_device_of_an_account_is_refused_and_the_50_remain() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let anna = create(&inst, "anna", Role::Administrator);
    for n in 0..MAX_DEVICES {
        add_device(&inst, &anna, &format!("phone {n}"));
    }
    let before = on_disk(&sb).unwrap();
    assert_eq!(
        device_refusal(&inst, device_for(&inst, &anna, "one more")),
        Refusal::TooManyDevices
    );
    assert_eq!(inst.accounts().unwrap().devices.len(), MAX_DEVICES);
    assert_eq!(on_disk(&sb).unwrap(), before);
}

#[test]
fn another_account_still_gets_its_first_device_when_one_account_is_full() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let anna = create(&inst, "anna", Role::Administrator);
    let ben = create(&inst, "ben", Role::Member);
    for n in 0..MAX_DEVICES {
        add_device(&inst, &anna, &format!("phone {n}"));
    }
    let id = add_device(&inst, &ben, "Ben's phone");
    let doc = inst.accounts().unwrap();
    assert_eq!(doc.devices.len(), MAX_DEVICES + 1);
    assert_eq!(doc.devices.last().unwrap().device_id, id);
    assert_eq!(doc.devices.last().unwrap().account_id, ben);
}

#[test]
fn a_device_is_not_added_when_the_password_changed_since_it_was_checked() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let anna = create(&inst, "anna", Role::Administrator);
    let checked = device_for(&inst, &anna, "phone");
    let fresh = hash_password("another password", CHEAP).unwrap();
    change(
        &inst,
        &anna,
        AccountChange {
            password_hash: Some(fresh),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(device_refusal(&inst, checked), Refusal::NotVerified);
    // A made-up account id is refused the same way.
    let nobody = NewDevice {
        account_id: AccountId::from_u128(999_999),
        ..device_for(&inst, &anna, "phone")
    };
    assert_eq!(device_refusal(&inst, nobody), Refusal::NotVerified);
    assert!(inst.accounts().unwrap().devices.is_empty());
}

#[test]
fn a_device_is_not_added_to_a_disabled_account() {
    let sb = Sandbox::new();
    let inst = sb.open();
    create(&inst, "anna", Role::Administrator);
    let ben = create(&inst, "ben", Role::Member);
    let checked = device_for(&inst, &ben, "phone");
    change(
        &inst,
        &ben,
        AccountChange {
            disabled: Some(true),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(device_refusal(&inst, checked), Refusal::NotVerified);
    assert!(inst.accounts().unwrap().devices.is_empty());
}

#[test]
fn removing_a_device_leaves_the_others_and_the_accounts_alone() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let anna = create(&inst, "anna", Role::Administrator);
    let ben = create(&inst, "ben", Role::Member);
    let first = add_device(&inst, &anna, "one");
    let second = add_device(&inst, &ben, "two");
    let third = add_device(&inst, &anna, "three");
    let before = inst.accounts().unwrap();
    let doc = inst.device_remove(&second, None).unwrap().unwrap();
    let left: Vec<_> = doc.devices.iter().map(|d| d.device_id.clone()).collect();
    assert_eq!(left, [first.clone(), third.clone()]);
    assert_eq!(doc.accounts, before.accounts);
    assert_eq!(inst.accounts().unwrap(), doc);
    assert_eq!(inst.device_remove(&second, None).unwrap().unwrap_err(), Refusal::NoSuchDevice);
    let doc = inst.device_remove(&first, Some(&anna)).unwrap().unwrap();
    assert_eq!(doc.devices.len(), 1);
    assert_eq!(doc.devices[0].device_id, third);
}

/// What a message from a sign-in service that ends the person's sessions removes.
#[test]
fn the_devices_made_up_to_a_moment_go_and_the_later_ones_and_other_accounts_stay() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let anna = create(&inst, "anna", Role::Administrator);
    let ben = create(&inst, "ben", Role::Member);
    let old = add_device(&inst, &anna, "one");
    let same = add_device(&inst, &anna, "two");
    let bens = add_device(&inst, &ben, "two");
    let when = |id: &DeviceId| {
        let doc = inst.accounts().unwrap();
        let found = doc.devices.iter().find(|d| &d.device_id == id).unwrap();
        found.created
    };
    let until = when(&same);
    assert!(when(&old) <= until, "all three were added in the same second or earlier");

    let accounts = inst.accounts().unwrap().accounts;
    let doc = inst.devices_until(&anna, until).unwrap().unwrap();
    let left: Vec<_> = doc.devices.iter().map(|d| d.device_id.clone()).collect();
    assert_eq!(left, std::slice::from_ref(&bens), "the moment counts, and whose it is");
    assert_eq!(inst.accounts().unwrap(), doc);
    assert_eq!(doc.accounts, accounts, "the accounts are left alone");

    // The same again, and one about a moment before a phone was added: nothing is written at all.
    let before = on_disk(&sb).unwrap();
    assert!(inst.devices_until(&anna, until).unwrap().is_none(), "it has no such device");
    let earlier = Timestamp::from_unix_seconds(when(&bens).unix_seconds() - 1);
    assert!(inst.devices_until(&ben, earlier).unwrap().is_none(), "its phone came later");
    assert_eq!(on_disk(&sb).unwrap(), before);
    assert_eq!(inst.accounts().unwrap().devices.len(), 1);
}

#[test]
fn a_device_of_another_account_cannot_be_removed_by_naming_an_owner() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let anna = create(&inst, "anna", Role::Administrator);
    let ben = create(&inst, "ben", Role::Member);
    let device = add_device(&inst, &anna, "phone");
    let before = on_disk(&sb).unwrap();
    assert_eq!(
        inst.device_remove(&device, Some(&ben)).unwrap().unwrap_err(),
        Refusal::NoSuchDevice
    );
    assert_eq!(on_disk(&sb).unwrap(), before);
    assert_eq!(inst.accounts().unwrap().devices.len(), 1);
}

#[test]
fn setting_a_password_drops_that_accounts_devices_in_the_same_document() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let anna = create(&inst, "anna", Role::Administrator);
    let ben = create(&inst, "ben", Role::Member);
    add_device(&inst, &anna, "one");
    let kept = add_device(&inst, &ben, "two");
    add_device(&inst, &anna, "three");
    let fresh = hash_password("another password", CHEAP).unwrap();
    change(
        &inst,
        &anna,
        AccountChange {
            password_hash: Some(fresh.clone()),
            ..Default::default()
        },
    )
    .unwrap();
    let doc = AccountsDoc::parse(&on_disk(&sb).unwrap()).unwrap();
    assert_eq!(doc.accounts[0].password, fresh);
    assert_eq!(doc.devices.len(), 1);
    assert_eq!((&doc.devices[0].device_id, &doc.devices[0].account_id), (&kept, &ben));
}

#[test]
fn a_password_change_that_keeps_a_device_drops_only_the_others() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let anna = create(&inst, "anna", Role::Administrator);
    let ben = create(&inst, "ben", Role::Member);
    let asking = add_device(&inst, &anna, "one");
    add_device(&inst, &anna, "three");
    let bens = add_device(&inst, &ben, "two");
    let fresh = hash_password("another password", CHEAP).unwrap();
    change(
        &inst,
        &anna,
        AccountChange {
            password_hash: Some(fresh.clone()),
            keep_device: Some(asking.clone()),
            ..Default::default()
        },
    )
    .unwrap();
    let doc = AccountsDoc::parse(&on_disk(&sb).unwrap()).unwrap();
    assert_eq!(doc.accounts[0].password, fresh);
    assert_eq!(doc.devices.len(), 2);
    assert_eq!((&doc.devices[0].device_id, &doc.devices[0].account_id), (&asking, &anna));
    assert_eq!((&doc.devices[1].device_id, &doc.devices[1].account_id), (&bens, &ben));
}

#[test]
fn keeping_a_device_of_another_account_is_refused_and_writes_nothing() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let anna = create(&inst, "anna", Role::Administrator);
    let ben = create(&inst, "ben", Role::Member);
    add_device(&inst, &anna, "one");
    let bens = add_device(&inst, &ben, "two");
    let before = on_disk(&sb);
    let refused = inst
        .account_change(
            &anna,
            AccountChange {
                password_hash: Some(hash_password("another password", CHEAP).unwrap()),
                keep_device: Some(bens),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(refused.unwrap_err(), Refusal::NoSuchDevice);
    assert_eq!(on_disk(&sb), before);
}

#[test]
fn without_keep_device_a_password_change_drops_every_device_as_before() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let anna = create(&inst, "anna", Role::Administrator);
    let ben = create(&inst, "ben", Role::Member);
    add_device(&inst, &anna, "one");
    add_device(&inst, &anna, "three");
    let bens = add_device(&inst, &ben, "two");
    change(
        &inst,
        &anna,
        AccountChange {
            password_hash: Some(hash_password("another password", CHEAP).unwrap()),
            ..Default::default()
        },
    )
    .unwrap();
    let doc = AccountsDoc::parse(&on_disk(&sb).unwrap()).unwrap();
    assert_eq!(doc.devices.len(), 1);
    assert_eq!((&doc.devices[0].device_id, &doc.devices[0].account_id), (&bens, &ben));
}

#[test]
fn disabling_an_account_drops_its_devices_and_enabling_it_brings_none_back() {
    let sb = Sandbox::new();
    let inst = sb.open();
    create(&inst, "anna", Role::Administrator);
    let ben = create(&inst, "ben", Role::Member);
    add_device(&inst, &ben, "phone");
    let disable = |disabled| AccountChange {
        disabled: Some(disabled),
        ..Default::default()
    };
    let doc = change(&inst, &ben, disable(true)).unwrap();
    assert!(doc.devices.is_empty());
    let doc = change(&inst, &ben, disable(false)).unwrap();
    assert!(doc.devices.is_empty() && !doc.accounts[1].disabled);
    assert!(inst.accounts().unwrap().devices.is_empty());
}

#[test]
fn changing_a_name_or_a_grant_keeps_the_devices() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let anna = create(&inst, "anna", Role::Administrator);
    add_device(&inst, &anna, "phone");
    change(
        &inst,
        &anna,
        AccountChange {
            name: Some("Anna B".into()),
            grants: Some(vec![("family".to_owned(), Level::Writer)]),
            disabled: Some(false),
            role: Some(Role::Administrator),
            ..Default::default()
        },
    )
    .unwrap();
    let doc = inst.accounts().unwrap();
    assert_eq!(doc.accounts[0].name, "Anna B");
    assert_eq!(doc.devices.len(), 1);
}

#[test]
fn a_document_without_devices_is_still_written_without_the_key() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let anna = create(&inst, "anna", Role::Administrator);
    change(
        &inst,
        &anna,
        AccountChange {
            name: Some("Anna B".into()),
            ..Default::default()
        },
    )
    .unwrap();
    let text = String::from_utf8(on_disk(&sb).unwrap()).unwrap();
    assert!(text.contains("Anna B") && !text.contains("\"devices\""), "{text}");
}

#[test]
fn printing_a_new_device_for_debugging_shows_neither_hash() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let anna = create(&inst, "anna", Role::Administrator);
    let new = device_for(&inst, &anna, "phone");
    // As the bytes would be written: `[1, 2, ...`.
    let (token_hash, verified) = (new.token_hash.clone(), format!("{:?}", &new.verified[..4]).replace(']', ""));
    let shown = format!("{new:?}");
    assert!(
        !shown.contains(&token_hash) && !shown.contains("blake3") && !shown.contains(&verified),
        "{shown}"
    );
    assert!(
        !shown.contains("$argon2id$") && shown.contains("<hidden>") && shown.contains("phone"),
        "{shown}"
    );
}

fn at(secs: i64) -> Timestamp {
    Timestamp::from_unix_seconds(secs)
}

/// Long before the test clock (2026-11-25) and long after it.
const PAST: i64 = 1_000_000_000;
const FUTURE: i64 = 4_000_000_000;

fn ends(secs: Option<i64>) -> AccountChange {
    AccountChange {
        ends: Some(secs.map(at)),
        ..Default::default()
    }
}

fn grant(inst: &Instance, id: &AccountId, slug: &str, level: Level) {
    change(
        inst,
        id,
        AccountChange {
            grants: Some(vec![(slug.to_owned(), level)]),
            ..Default::default()
        },
    )
    .unwrap();
}

fn find<'a>(doc: &'a AccountsDoc, id: &AccountId) -> &'a fotela_protocol::Account {
    doc.accounts.iter().find(|a| &a.account_id == id).unwrap()
}

#[test]
fn an_account_is_usable_until_its_end_and_not_from_it() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let anna = create(&inst, "anna", Role::Administrator);
    let mut account = find(&inst.accounts().unwrap(), &anna).clone();
    assert!(usable(&account, at(FUTURE)));
    account.ends = Some(at(1000));
    assert!(usable(&account, at(999)));
    assert!(!usable(&account, at(1000)));
    assert!(!usable(&account, at(1001)));
}

#[test]
fn a_removed_or_disabled_account_is_never_usable() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let anna = create(&inst, "anna", Role::Administrator);
    let mut account = find(&inst.accounts().unwrap(), &anna).clone();
    account.disabled = true;
    assert!(!usable(&account, at(0)));
    account.disabled = false;
    account.removed = true;
    assert!(!usable(&account, at(0)));
    account.disabled = true;
    assert!(!usable(&account, at(0)));
}

#[test]
fn giving_the_only_administrator_without_an_end_an_end_is_refused() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let anna = create(&inst, "anna", Role::Administrator);
    let ben = create(&inst, "ben", Role::Administrator);
    let before = on_disk(&sb).unwrap();
    // Another administrator with no end remains: fine.
    assert!(change(&inst, &anna, ends(Some(FUTURE))).is_ok());
    // Ben is now the only one without an end.
    let before_ben = on_disk(&sb).unwrap();
    assert_ne!(before, before_ben);
    assert_eq!(change(&inst, &ben, ends(Some(FUTURE))), Err(Refusal::LastAdministrator));
    assert_eq!(on_disk(&sb).unwrap(), before_ben);
}

#[test]
fn an_end_can_be_moved_and_taken_away() {
    let sb = Sandbox::new();
    let inst = sb.open();
    create(&inst, "anna", Role::Administrator);
    let ben = create(&inst, "ben", Role::Member);
    let doc = change(&inst, &ben, ends(Some(FUTURE))).unwrap();
    assert_eq!(find(&doc, &ben).ends, Some(at(FUTURE)));
    let doc = change(&inst, &ben, ends(Some(FUTURE + 100))).unwrap();
    assert_eq!(find(&doc, &ben).ends, Some(at(FUTURE + 100)));
    let shown = views(&doc, inst.libraries());
    assert_eq!(shown[1].ends, Some(at(FUTURE + 100)));
    let doc = change(&inst, &ben, ends(None)).unwrap();
    assert_eq!(find(&doc, &ben).ends, None);
    assert_eq!(views(&doc, inst.libraries())[1].ends, None);
    // A change that leaves the end alone keeps it.
    change(&inst, &ben, ends(Some(FUTURE))).unwrap();
    let doc = change(
        &inst,
        &ben,
        AccountChange {
            name: Some("Ben B".into()),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(find(&doc, &ben).ends, Some(at(FUTURE)));
    assert_eq!(find(&doc, &ben).name, "Ben B");
}

#[test]
fn an_end_already_passed_drops_the_devices_and_a_later_one_does_not() {
    let sb = Sandbox::new();
    let inst = sb.open();
    create(&inst, "anna", Role::Administrator);
    let ben = create(&inst, "ben", Role::Member);
    add_device(&inst, &ben, "phone");
    change(&inst, &ben, ends(Some(FUTURE))).unwrap();
    assert_eq!(inst.accounts().unwrap().devices.len(), 1);
    change(&inst, &ben, ends(Some(PAST))).unwrap();
    assert!(inst.accounts().unwrap().devices.is_empty());
}

#[test]
fn a_device_cannot_be_added_to_an_account_whose_end_has_passed() {
    let sb = Sandbox::new();
    let inst = sb.open();
    create(&inst, "anna", Role::Administrator);
    let ben = create(&inst, "ben", Role::Member);
    let new = device_for(&inst, &ben, "phone");
    change(&inst, &ben, ends(Some(PAST))).unwrap();
    assert_eq!(device_refusal(&inst, new), Refusal::NotVerified);
}

#[test]
fn an_administrator_whose_end_has_passed_does_not_count_as_the_last_one() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let anna = create(&inst, "anna", Role::Administrator);
    let ben = create(&inst, "ben", Role::Administrator);
    // Hand-edit: Anna has an end in the past.
    let mut doc = inst.accounts().unwrap();
    doc.accounts[0].ends = Some(at(PAST));
    fs::write(doc_path(&sb), doc.to_bytes()).unwrap();
    assert_eq!(
        change(
            &inst,
            &ben,
            AccountChange {
                role: Some(Role::Member),
                ..Default::default()
            }
        ),
        Err(Refusal::LastAdministrator)
    );
    assert_eq!(
        inst.account_remove(&ben, None, vec![]).unwrap(),
        Err(Refusal::LastAdministrator)
    );
    let _ = anna;
}

#[test]
fn removing_leaves_only_the_id_name_and_creation_time() {
    let sb = Sandbox::new();
    let inst = sb.open();
    create(&inst, "anna", Role::Administrator);
    let ben = create(&inst, "ben", Role::Member);
    grant(&inst, &ben, "family", Level::Writer);
    change(&inst, &ben, ends(Some(FUTURE))).unwrap();
    add_device(&inst, &ben, "phone");
    let created = find(&inst.accounts().unwrap(), &ben).created;
    let doc = inst.account_remove(&ben, None, vec![]).unwrap().unwrap();
    let gone = find(&doc, &ben);
    assert!(gone.removed && gone.disabled);
    assert_eq!(gone.name, "Person ben");
    assert_eq!(gone.created, created);
    assert_eq!(gone.login, format!("gone-{}", ben.as_str().to_ascii_lowercase()));
    assert!(gone.grants.is_empty() && gone.left.is_empty() && gone.ends.is_none() && gone.seen_shared.is_none());
    assert_eq!(gone.password, "removed");
    assert!(doc.devices.is_empty());
    assert_eq!(inst.accounts().unwrap(), doc);
    let shown = &views(&doc, inst.libraries())[1];
    assert!(shown.removed && shown.disabled && shown.grants.is_empty());
}

#[test]
fn a_removed_accounts_login_is_free_for_a_new_account_with_another_id() {
    let sb = Sandbox::new();
    let inst = sb.open();
    create(&inst, "anna", Role::Administrator);
    let ben = create(&inst, "ben", Role::Member);
    inst.account_remove(&ben, None, vec![]).unwrap().unwrap();
    let again = create(&inst, "ben", Role::Member);
    assert_ne!(again, ben);
    assert_eq!(find(&inst.accounts().unwrap(), &again).login, "ben");
}

#[test]
fn a_removed_account_cannot_be_changed_or_removed_again() {
    let sb = Sandbox::new();
    let inst = sb.open();
    create(&inst, "anna", Role::Administrator);
    let ben = create(&inst, "ben", Role::Member);
    inst.account_remove(&ben, None, vec![]).unwrap().unwrap();
    let before = on_disk(&sb).unwrap();
    assert_eq!(
        change(
            &inst,
            &ben,
            AccountChange {
                disabled: Some(false),
                ..Default::default()
            }
        ),
        Err(Refusal::Removed)
    );
    assert_eq!(change(&inst, &ben, ends(None)), Err(Refusal::Removed));
    assert_eq!(inst.account_remove(&ben, None, vec![]).unwrap(), Err(Refusal::Removed));
    assert_eq!(on_disk(&sb).unwrap(), before);
}

#[test]
fn removing_an_account_that_does_not_exist_is_refused() {
    let sb = Sandbox::new();
    let inst = sb.open();
    create(&inst, "anna", Role::Administrator);
    let nobody = AccountId::from_u128(999);
    assert_eq!(
        inst.account_remove(&nobody, None, vec![]).unwrap(),
        Err(Refusal::NoSuchAccount)
    );
}

#[test]
fn an_administrator_cannot_remove_themselves() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let anna = create(&inst, "anna", Role::Administrator);
    create(&inst, "ben", Role::Administrator);
    let before = on_disk(&sb).unwrap();
    assert_eq!(
        inst.account_remove(&anna, Some(&anna), vec![]).unwrap(),
        Err(Refusal::RemoveSelf)
    );
    assert_eq!(on_disk(&sb).unwrap(), before);
}

#[test]
fn the_last_administrator_cannot_be_removed() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let anna = create(&inst, "anna", Role::Administrator);
    let ben = create(&inst, "ben", Role::Member);
    let before = on_disk(&sb).unwrap();
    assert_eq!(
        inst.account_remove(&anna, None, vec![]).unwrap(),
        Err(Refusal::LastAdministrator)
    );
    assert_eq!(
        inst.account_remove(&anna, Some(&ben), vec![]).unwrap(),
        Err(Refusal::LastAdministrator)
    );
    assert_eq!(on_disk(&sb).unwrap(), before);
}

#[test]
fn removing_the_only_owner_of_a_library_needs_a_new_owner_and_gives_it_owner() {
    let sb = Sandbox::new();
    sb.open().create_library("trips", None).unwrap();
    let inst = sb.open();
    create(&inst, "anna", Role::Administrator);
    let ben = create(&inst, "ben", Role::Member);
    let cat = create(&inst, "cat", Role::Member);
    let dan = create(&inst, "dan", Role::Member);
    grant(&inst, &ben, "family", Level::Owner);
    grant(&inst, &cat, "family", Level::Reader);
    let before = on_disk(&sb).unwrap();
    assert_eq!(
        inst.account_remove(&ben, None, vec![]).unwrap(),
        Err(Refusal::NeedsNewOwner("family".into()))
    );
    assert_eq!(
        inst.account_remove(&ben, None, vec![("nowhere".into(), cat.clone())])
            .unwrap(),
        Err(Refusal::NeedsNewOwner("family".into()))
    );
    assert_eq!(
        inst.account_remove(
            &ben,
            None,
            vec![("family".into(), cat.clone()), ("nowhere".into(), cat.clone())]
        )
        .unwrap(),
        Err(Refusal::NoSuchLibrary("nowhere".into()))
    );
    for bad in [ben.clone(), AccountId::from_u128(999)] {
        assert_eq!(
            inst.account_remove(&ben, None, vec![("family".into(), bad)]).unwrap(),
            Err(Refusal::BadNewOwner)
        );
    }
    change(&inst, &dan, ends(Some(PAST))).unwrap();
    let before = {
        assert_ne!(on_disk(&sb).unwrap(), before);
        on_disk(&sb).unwrap()
    };
    assert_eq!(
        inst.account_remove(&ben, None, vec![("family".into(), dan.clone())]).unwrap(),
        Err(Refusal::BadNewOwner)
    );
    assert_eq!(on_disk(&sb).unwrap(), before);
    let doc = inst
        .account_remove(&ben, None, vec![("family".into(), cat.clone())])
        .unwrap()
        .unwrap();
    let family = inst.library("family").unwrap().library_id.clone();
    let grants = &find(&doc, &cat).grants;
    assert_eq!(grants.len(), 1);
    assert_eq!((&grants[0].library_id, grants[0].level), (&family, Level::Owner));
    // A library that another account owns needs no new owner.
    let eve = create(&inst, "eve", Role::Member);
    grant(&inst, &eve, "trips", Level::Owner);
    let fay = create(&inst, "fay", Role::Member);
    grant(&inst, &fay, "trips", Level::Owner);
    assert!(inst.account_remove(&eve, None, vec![]).unwrap().is_ok());
}

#[test]
fn a_new_owner_keeps_the_unknown_keys_of_the_grant_it_replaces() {
    let sb = Sandbox::new();
    let inst = sb.open();
    create(&inst, "anna", Role::Administrator);
    let ben = create(&inst, "ben", Role::Member);
    let cat = create(&inst, "cat", Role::Member);
    grant(&inst, &cat, "family", Level::Reader);
    let mut doc = inst.accounts().unwrap();
    let account = doc.accounts.iter_mut().find(|a| a.account_id == cat).unwrap();
    account.grants[0].extra.insert("note".into(), serde_json::json!("kept"));
    fs::write(doc_path(&sb), doc.to_bytes()).unwrap();
    let doc = inst
        .account_remove(&ben, None, vec![("family".into(), cat.clone())])
        .unwrap()
        .unwrap();
    let grant: &Grant = &find(&doc, &cat).grants[0];
    assert_eq!(grant.level, Level::Owner);
    assert_eq!(grant.extra.get("note"), Some(&serde_json::json!("kept")));
}

#[test]
fn removing_takes_the_account_out_of_every_group_and_drops_its_devices() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let anna = create(&inst, "anna", Role::Administrator);
    let ben = create(&inst, "ben", Role::Member);
    add_device(&inst, &ben, "phone");
    add_device(&inst, &anna, "laptop");
    let mut doc = inst.accounts().unwrap();
    for n in [1u128, 2] {
        doc.groups.push(Group {
            group_id: GroupId::from_u128(n),
            name: format!("Group {n}"),
            members: vec![ben.clone(), anna.clone()],
            grants: Vec::new(),
            extra: Default::default(),
        });
    }
    fs::write(doc_path(&sb), doc.to_bytes()).unwrap();
    let doc = inst.account_remove(&ben, Some(&anna), vec![]).unwrap().unwrap();
    assert!(doc.groups.iter().all(|g| g.members == vec![anna.clone()]));
    assert_eq!(doc.devices.len(), 1);
    assert_eq!(doc.devices[0].account_id, anna);
}

#[test]
fn a_refused_removal_leaves_the_document_byte_for_byte() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let anna = create(&inst, "anna", Role::Administrator);
    let ben = create(&inst, "ben", Role::Member);
    grant(&inst, &ben, "family", Level::Owner);
    add_device(&inst, &ben, "phone");
    let before = on_disk(&sb).unwrap();
    assert!(inst.account_remove(&ben, None, vec![]).unwrap().is_err());
    assert!(inst.account_remove(&anna, Some(&anna), vec![]).unwrap().is_err());
    assert!(inst.account_remove(&anna, None, vec![]).unwrap().is_err());
    assert!(
        inst.account_remove(&AccountId::from_u128(999), None, vec![])
            .unwrap()
            .is_err()
    );
    assert_eq!(on_disk(&sb).unwrap(), before);
}

#[test]
fn a_removed_accounts_password_never_verifies() {
    let sb = Sandbox::new();
    let inst = sb.open();
    create(&inst, "anna", Role::Administrator);
    let ben = create(&inst, "ben", Role::Member);
    let doc = inst.account_remove(&ben, None, vec![]).unwrap().unwrap();
    let phc = &find(&doc, &ben).password;
    assert!(!verify_password("a good password", phc));
    assert!(!verify_password("removed", phc));
    assert!(!verify_password("", phc));
}

#[test]
fn a_persons_own_name_is_changed_with_only_the_name_set() {
    let sb = Sandbox::new();
    let inst = sb.open();
    create(&inst, "anna", Role::Administrator);
    let ben = create(&inst, "ben", Role::Member);
    let before = find(&inst.accounts().unwrap(), &ben).clone();
    let doc = change(
        &inst,
        &ben,
        AccountChange {
            name: Some("Benjamin".into()),
            ..Default::default()
        },
    )
    .unwrap();
    let after = find(&doc, &ben);
    assert_eq!(after.name, "Benjamin");
    assert_eq!(
        fotela_protocol::Account {
            name: before.name.clone(),
            ..after.clone()
        },
        before
    );
}

#[test]
fn a_change_shown_for_debugging_carries_the_end() {
    let shown = format!("{:?}", ends(Some(FUTURE)));
    assert!(shown.contains("ends: Some(Some("), "{shown}");
}

#[test]
fn moving_the_end_of_an_ended_account_drops_the_devices_it_had_before_its_end() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let _anna = create(&inst, "anna", Role::Administrator);
    let ben = create(&inst, "ben", Role::Member);
    inst.device_add(device_for(&inst, &ben, "phone")).unwrap().unwrap();
    // Its end passed while the device was there (written as the time passing would leave it).
    let mut doc = inst.accounts().unwrap();
    doc.accounts.iter_mut().find(|a| a.account_id == ben).unwrap().ends = Some(at(1_000));
    std::fs::write(sb.data().join("meta/system/accounts.json"), doc.to_bytes()).unwrap();
    assert_eq!(inst.accounts().unwrap().devices.len(), 1);
    let doc = inst.account_change(&ben, ends(Some(4_000_000_000))).unwrap().unwrap();
    assert!(doc.devices.is_empty());
}

/// An administrator with a password, and a member tied to `user-0001`.
fn anna_and_ben_outside(inst: &Instance) -> (AccountId, AccountId) {
    let anna = create(inst, "anna", Role::Administrator);
    let (_, ben) = inst
        .account_outside("ben".into(), "Ben".into(), Role::Member, "user-0001")
        .unwrap()
        .unwrap();
    (anna, ben)
}

fn password_change(untie: bool) -> AccountChange {
    AccountChange {
        password_hash: Some(hash_password("another good one", CHEAP).unwrap()),
        untie,
        ..Default::default()
    }
}

#[test]
fn an_account_is_made_tied_to_an_outside_id_that_only_one_has() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let make = |login: &str, role, id: &str| inst.account_outside(login.into(), login.into(), role, id).unwrap();
    assert_eq!(
        make("anna", Role::Member, "user-0001").unwrap_err(),
        Refusal::FirstMustBeAdministrator
    );
    let (doc, anna) = make("anna", Role::Administrator, "user-0001").unwrap();
    assert_eq!(doc.accounts[0].password, PASSWORD_OUTSIDE);
    assert!(doc.accounts[0].proof() == Proof::Outside("user-0001"));
    let shown = views(&doc, inst.libraries());
    assert!(shown[0].outside && !shown[0].no_password);
    assert!(!serde_json::to_string(&shown).unwrap().contains("user-0001"));

    assert_eq!(make("ben", Role::Member, "user-0001").unwrap_err(), Refusal::OutsideIdTaken);
    assert_eq!(make("anna", Role::Member, "user-0002").unwrap_err(), Refusal::LoginTaken);
    // Compared exactly: another case is another id.
    let (doc, ben) = make("ben", Role::Member, "USER-0001").unwrap();
    assert_eq!(by_outside_id(&doc, "user-0001").unwrap().account_id, anna);
    assert_eq!(by_outside_id(&doc, "USER-0001").unwrap().account_id, ben);
    assert!(by_outside_id(&doc, "user-0001 ").is_none() && by_outside_id(&doc, "").is_none());
}

#[test]
fn an_outside_id_is_1_to_255_visible_ascii_characters_and_a_refusal_does_not_repeat_it() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let anna = create(&inst, "anna", Role::Administrator);
    let before = on_disk(&sb);
    for id in ["", " ", "a b", "tab\t", "line\n", "\u{7f}", "bén", &"x".repeat(256)] {
        assert_eq!(
            inst.account_tie(&anna, id).unwrap().unwrap_err(),
            Refusal::BadOutsideId,
            "{id:?}"
        );
    }
    assert!(!Refusal::BadOutsideId.to_string().contains("bén"));
    assert_eq!(on_disk(&sb), before);
    for id in ["1", "!~", "auth0|5f7c8ec7c33c6c004bbafe82", &"x".repeat(255)] {
        let doc = inst.account_tie(&anna, id).unwrap().unwrap();
        assert!(doc.accounts[0].proof() == Proof::Outside(id));
    }
}

#[test]
fn tying_takes_the_password_and_the_devices_away_and_the_same_id_again_changes_nothing() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let anna = create(&inst, "anna", Role::Administrator);
    let ben = create(&inst, "ben", Role::Member);
    add_device(&inst, &anna, "Phone");
    let kept = add_device(&inst, &ben, "Ben's phone");
    let with_password = proof_of(&inst, &anna);
    let doc = inst.account_tie(&anna, "user-0001").unwrap().unwrap();
    assert_eq!(doc.accounts[0].password, PASSWORD_OUTSIDE);
    assert_eq!(doc.devices.iter().map(|d| &d.device_id).collect::<Vec<_>>(), [&kept]);
    let first_id = proof_of(&inst, &anna);
    let before = on_disk(&sb);
    inst.account_tie(&anna, "user-0001").unwrap().unwrap();
    assert_eq!((on_disk(&sb), proof_of(&inst, &anna)), (before, first_id));
    assert_eq!(
        inst.account_tie(&ben, "user-0001").unwrap().unwrap_err(),
        Refusal::OutsideIdTaken
    );

    // What a session remembers changes with the password, with tying, with another id and with untying.
    inst.account_tie(&anna, "user-0002").unwrap().unwrap();
    let second_id = proof_of(&inst, &anna);
    change(&inst, &anna, password_change(true)).unwrap();
    let all = [with_password, first_id, second_id, proof_of(&inst, &anna)];
    for (i, one) in all.iter().enumerate() {
        assert!(all[..i].iter().all(|before| before != one), "{i}");
    }
}

#[test]
fn a_tied_account_takes_a_password_only_from_who_unties_it() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let (_, ben) = anna_and_ben_outside(&inst);
    let before = on_disk(&sb);
    let refused = change(&inst, &ben, password_change(false)).unwrap_err();
    assert_eq!(refused, Refusal::Outside);
    assert_eq!(on_disk(&sb), before);

    // Everything else of it changes as any account's does.
    let renamed = AccountChange {
        name: Some("Benjamin".into()),
        ..Default::default()
    };
    let doc = change(&inst, &ben, renamed).unwrap();
    assert!(doc.accounts[1].proof() == Proof::Outside("user-0001"));

    let doc = change(&inst, &ben, password_change(true)).unwrap();
    assert!(verify_password("another good one", &doc.accounts[1].password));
    assert_eq!(doc.accounts[1].outside_id, None);
    assert!(by_outside_id(&doc, "user-0001").is_none());
}

#[test]
fn an_id_an_older_build_left_beside_a_password_counts_for_nothing_and_goes_with_the_next_password() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let (anna, ben) = anna_and_ben_outside(&inst);
    // What a build that does not know the key leaves once it has set a password.
    let mut doc = inst.accounts().unwrap();
    doc.accounts[1].password = hash_password("set by an older one", CHEAP).unwrap();
    fs::write(doc_path(&sb), doc.to_bytes()).unwrap();
    let doc = inst.accounts().unwrap();
    assert!(!doc.accounts[1].is_outside() && by_outside_id(&doc, "user-0001").is_none());
    assert!(!views(&doc, inst.libraries())[1].outside);

    let doc = change(&inst, &ben, password_change(false)).unwrap();
    assert_eq!(doc.accounts[1].outside_id, None);
    // The id is free for somebody else.
    inst.account_tie(&anna, "user-0001").unwrap().unwrap();
}

#[test]
fn an_id_two_accounts_have_in_a_document_edited_by_hand_signs_in_to_neither() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let (_, ben) = anna_and_ben_outside(&inst);
    let mut doc = inst.accounts().unwrap();
    assert_eq!(by_outside_id(&doc, "user-0001").unwrap().account_id, ben);
    doc.accounts[0].password = PASSWORD_OUTSIDE.into();
    doc.accounts[0].outside_id = Some("user-0001".into());
    assert!(by_outside_id(&doc, "user-0001").is_none());
}

#[test]
fn a_removed_account_is_tied_to_nothing() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let (anna, ben) = anna_and_ben_outside(&inst);
    let doc = inst.account_remove(&ben, Some(&anna), Vec::new()).unwrap().unwrap();
    assert_eq!(doc.accounts[1].outside_id, None);
    assert_eq!(inst.account_tie(&ben, "user-0002").unwrap().unwrap_err(), Refusal::Removed);
    inst.account_tie(&anna, "user-0001").unwrap().unwrap();
}

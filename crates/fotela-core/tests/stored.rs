//! An encrypted library whose originals were moved to a storage: what asks for an original where
//! nobody may wait for the network, and what is said when the storage does not answer. Every other
//! test that holds on such a library is run on one with `FOTELA_TEST_ORIGINALS=1`.
#![cfg(not(windows))]

use crate::common;
use common::*;
use fotela_core::watch::config::Named;
use fotela_core::watch::run::run_once;
use fotela_core::{Instance, OriginalsChoice, Resolved, VerifyOptions, VerifyReport, Writer, trash};
use fotela_protocol::Op;
use fotela_store::s3::pretend::{Pretend, Trouble};
use std::fs;
use std::path::PathBuf;

const FULL: VerifyOptions = VerifyOptions { full: true };
const SIZES: VerifyOptions = VerifyOptions { full: false };

fn storage(sb: &Sandbox) -> &Pretend {
    sb.storage.as_ref().unwrap()
}

fn away(sb: &Sandbox, away: bool) {
    storage(sb).trouble(Trouble {
        away,
        ..Default::default()
    });
}

fn with_photos(n: u32) -> (Sandbox, Instance) {
    let sb = Sandbox::stored();
    for i in 0..n {
        sb.write(&format!("{i}.jpg"), &photo(i));
    }
    let inst = sb.open();
    inst.import("family", &sb.src()).unwrap();
    assert_eq!(storage(&sb).names().len(), n as usize, "all are in the storage");
    assert!(sb.original_files().iter().all(|file| !file.exists()), "and none is here");
    (sb, inst)
}

/// Changes one byte in the middle of the only original in the storage.
fn damage(sb: &Sandbox) {
    let name = storage(sb).names().remove(0);
    let mut bytes = storage(sb).file(&name).unwrap();
    let middle = bytes.len() / 2;
    bytes[middle] ^= 1;
    storage(sb).set_file(&name, Some(&bytes));
}

fn kinds(report: &VerifyReport) -> Vec<&str> {
    report.errors.iter().map(|issue| issue.kind).collect()
}

/// The folder `phone`, watched with the delete switch, holding photo 0 as `copy.jpg`.
fn watched(sb: &Sandbox, inst: &Instance) -> PathBuf {
    let dir = sb.dir.path().join("phone");
    fs::create_dir_all(&dir).unwrap();
    let dir = dir.canonicalize().unwrap();
    let outside = Resolved::external_roots(inst.libraries());
    inst.watch_add(&Named::look(&dir), "family", true, &outside).unwrap();
    fs::write(dir.join("copy.jpg"), photo(0)).unwrap();
    dir.join("copy.jpg")
}

#[test]
fn verify_finds_nothing_wrong_and_names_what_is_missing_damaged_or_unknown() {
    let (sb, inst) = with_photos(3);
    assert_eq!(inst.verify(None, FULL).unwrap().errors, []);

    let names = storage(&sb).names();
    let mut longer = storage(&sb).file(&names[0]).unwrap();
    longer.extend([0; 16]);
    storage(&sb).set_file(&names[0], Some(&longer));
    let (folder, id) = names[1].rsplit_once('/').unwrap();
    let stranger = format!("{}/{}{}", folder, &id[..2], "0".repeat(62));
    storage(&sb).set_file(&stranger, Some(b"nobody's"));
    storage(&sb).set_file(&names[2], None);
    let mut found = inst.verify(None, SIZES).unwrap();
    found.errors.sort_by_key(|issue| issue.kind);
    assert_eq!(
        kinds(&found),
        ["missing-blob", "orphan-original", "size-mismatch"],
        "{found:?}"
    );
}

#[test]
fn a_photo_the_storage_lists_late_is_not_missing() {
    let (sb, inst) = with_photos(1);
    storage(&sb).trouble(Trouble {
        old_listing: true,
        ..Default::default()
    });
    sb.write("late.jpg", &photo(7));
    inst.import("family", &sb.src()).unwrap();
    assert_eq!(inst.verify(None, SIZES).unwrap().errors, []);
}

#[test]
fn verify_says_that_a_storage_does_not_answer_and_calls_no_photo_missing() {
    let (sb, inst) = with_photos(2);
    away(&sb, true);
    let report = inst.verify(None, FULL).unwrap();
    assert_eq!(report.errors, []);
    let warned: Vec<&str> = report.warnings.iter().map(|issue| issue.kind).collect();
    assert_eq!(warned, ["storage-unreachable"], "{report:?}");
}

#[test]
fn a_duplicate_is_trusted_to_be_there_until_verify_found_it_damaged_and_then_heals_it() {
    let (sb, inst) = with_photos(1);
    damage(&sb);
    storage(&sb).asked();
    inst.import("family", &sb.src()).unwrap();
    assert_eq!(storage(&sb).asked(), Vec::<String>::new(), "nobody asked the storage");

    assert_eq!(kinds(&inst.verify(None, FULL).unwrap()), ["unreadable-blob"]);
    inst.import("family", &sb.src()).unwrap();
    assert_eq!(inst.verify(None, FULL).unwrap().errors, []);
    assert_eq!(storage(&sb).names().len(), 1);
}

#[test]
fn the_trash_is_emptied_while_the_storage_does_not_answer() {
    let (sb, inst) = with_photos(2);
    let op = Op::AssetTrash { assets: sb.asset_ids() };
    inst.submit("family", op, None, "user:test").unwrap();
    away(&sb, true);
    let report = trash::empty(&inst, "family", 0, "user:test").unwrap().unwrap();
    assert_eq!(report.purged, 2);
    assert!(sb.sidecars().is_empty());
    assert_eq!(storage(&sb).names().len(), 2, "still there");
    let lib = inst.library("family").unwrap().library_id.clone();
    let left = inst.stores_beside().unwrap().leaving(&lib).unwrap();
    assert_eq!(left.len(), 2, "each with its note");

    away(&sb, false);
    for original in left {
        inst.stores_beside().unwrap().let_go(&lib, &original).unwrap();
    }
    assert_eq!(storage(&sb).names(), Vec::<String>::new());
    assert_eq!(inst.verify(None, FULL).unwrap().errors, []);
}

#[test]
fn a_file_leaves_a_watched_folder_once_its_original_was_read_back_from_the_storage() {
    let (sb, inst) = with_photos(1);
    let file = watched(&sb, &inst);
    // The writer thread panics if it is the one that asks.
    let writer = Writer::start(inst);

    away(&sb, true);
    let status = run_once(&writer).unwrap();
    assert!(file.exists(), "nothing is known of the original");
    assert!(status[0].problem.as_ref().unwrap().contains("does not answer"), "{status:?}");
    away(&sb, false);
    run_once(&writer).unwrap();
    assert!(!file.exists());
    assert_eq!(sb.sidecars().len(), 1);
}

#[test]
fn a_file_stays_in_a_watched_folder_when_its_original_in_the_storage_is_damaged() {
    let (sb, inst) = with_photos(1);
    let file = watched(&sb, &inst);
    damage(&sb);
    let writer = Writer::start(inst);
    let status = run_once(&writer).unwrap();
    assert_eq!(status[0].failed.len(), 1, "{status:?}");
    assert_eq!(fs::read(&file).unwrap(), photo(0));
}

/// Why a data directory with this `[originals]` table is not opened.
fn refusal(encrypted: bool, taken: OriginalsChoice) -> String {
    let sb = Sandbox::with(encrypted);
    let config = sb.data().join("config.toml");
    let table = "[originals]\nendpoint = \"https://s3.invalid\"\nbucket = \"b\"\nkey_file = \"/nowhere\"\n";
    fs::write(config, table).unwrap();
    let mut env = env(7);
    env.storage.originals = taken;
    Instance::open(&sb.data(), env).err().unwrap().to_string()
}

#[test]
fn originals_go_to_a_storage_only_from_an_encrypted_library_and_not_in_this_version_yet() {
    assert!(refusal(false, OriginalsChoice::Moved).contains("only an encrypted data directory"));
    assert!(refusal(true, OriginalsChoice::Refused).contains("cannot keep originals in a storage yet"));
    assert!(
        refusal(true, OriginalsChoice::Moved).contains("/nowhere"),
        "its key is looked for"
    );
}

#[test]
fn a_photo_whose_metadata_is_lost_is_taken_in_again_from_the_storage() {
    let (sb, inst) = with_photos(2);
    drop(inst);
    fs::remove_file(sb.sidecar_files().remove(0)).unwrap();
    fs::remove_dir_all(sb.data().join("db")).unwrap();
    let inst = sb.open();
    let report = inst.adopt_orphans(None).unwrap();
    assert_eq!((report.adopted.len(), report.left.len()), (1, 0), "{report:?}");
    drop(inst);
    assert_eq!(storage(&sb).names().len(), 2);
    let checked = sb.open().verify(None, FULL).unwrap();
    assert!(checked.ok() && checked.warnings.is_empty(), "{checked:#?}");
}

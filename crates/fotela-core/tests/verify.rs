//! `verify` must notice every kind of damage, and must never change anything.

use crate::common;
use common::*;
use fotela_core::{VerifyOptions, VerifyReport};
use fotela_protocol::Op;
use serde_json::json;
use std::fs;
use std::path::PathBuf;

const FULL: VerifyOptions = VerifyOptions { full: true };

/// A healthy library: three photos, one Live Photo, a sealed journal segment.
fn healthy() -> Sandbox {
    let sb = Sandbox::new();
    for n in 0..3 {
        sb.write(&format!("{n}.jpg"), &photo(n));
    }
    sb.write("IMG_9.HEIC", &photo(9));
    sb.write("IMG_9.MOV", &live_video(9));
    let inst = sb.open();
    inst.import("family", &sb.src()).unwrap();
    let ids = sb.asset_ids();
    for n in 0..7 {
        let op = Op::parse("favorite.set", &json!({"assets": [ids[n % ids.len()]], "value": n % 2 == 0}))
            .unwrap()
            .unwrap();
        inst.submit("family", op, None, "user:test").unwrap();
    }
    drop(inst);
    let report = sb.open_read_only().verify(None, FULL).unwrap();
    assert!(report.ok() && report.warnings.is_empty(), "{report:#?}");
    sb
}

/// Every file of the data directory with a digest of its content. SQLite's
/// own scratch files next to the index are not part of the comparison.
fn snapshot(sb: &Sandbox) -> Vec<(String, String)> {
    let root = sb.data();
    list(&root)
        .into_iter()
        .filter(|p| p != "LOCK" && !p.ends_with("-wal") && !p.ends_with("-shm"))
        .map(|p| {
            (
                p.clone(),
                blake3::hash(&fs::read(root.join(&p)).unwrap()).to_hex().to_string(),
            )
        })
        .collect()
}

/// Run both flavours of verify, check that nothing on disk moved.
fn verify(sb: &Sandbox) -> (VerifyReport, VerifyReport) {
    let before = snapshot(sb);
    let inst = sb.open_read_only();
    let quick = inst.verify(None, VerifyOptions::default()).unwrap();
    let full = inst.verify(None, FULL).unwrap();
    drop(inst);
    assert_eq!(snapshot(sb), before, "verify is read-only");
    (quick, full)
}

fn kinds(report: &VerifyReport) -> Vec<&'static str> {
    let mut k: Vec<&str> = report.errors.iter().map(|e| e.kind).collect();
    k.sort();
    k.dedup();
    k
}

fn first_original(sb: &Sandbox) -> PathBuf {
    sb.data().join("originals/family").join(&sb.originals()[0])
}
fn first_sidecar(sb: &Sandbox) -> PathBuf {
    sb.data().join("meta/family/assets").join(&sb.sidecars()[0])
}
fn segment(sb: &Sandbox, first_seq: u64) -> PathBuf {
    sb.data().join(format!("meta/family/journal/seg-{first_seq:012}.jsonl"))
}

#[test]
fn missing_original() {
    let sb = healthy();
    fs::remove_file(first_original(&sb)).unwrap();
    let (quick, full) = verify(&sb);
    assert_eq!(kinds(&quick), ["missing-blob"]);
    assert_eq!(kinds(&full), ["missing-blob"]);
    assert!(
        quick.errors[0].subject.starts_with("p:2019/06/"),
        "the locator is named: {:?}",
        quick.errors[0]
    );
}

#[test]
fn truncated_original() {
    let sb = healthy();
    let path = first_original(&sb);
    let data = fs::read(&path).unwrap();
    fs::write(&path, &data[..data.len() - 1]).unwrap();
    assert_eq!(kinds(&verify(&sb).0), ["size-mismatch"]);
}

#[test]
fn silently_corrupted_original_needs_the_full_pass_or_its_sampling_day() {
    let sb = healthy();
    let path = first_original(&sb);
    let mut data = fs::read(&path).unwrap();
    let last = data.len() - 3;
    data[last] ^= 0x01;
    fs::write(&path, &data).unwrap();
    let (_, full) = verify(&sb);
    assert_eq!(kinds(&full), ["hash-mismatch"]);
    assert_eq!(full.blobs_hashed, 5);

    // The quick pass hashes a rotating 1%: over a hundred days it sees everything.
    let mut caught = 0;
    let mut hashed = 0;
    for day in 0..100i64 {
        let env = fotela_core::Env {
            clock: Box::new(FixedClock(day * 86_400)),
            ..env(900 + day as u128)
        };
        let report = fotela_core::Instance::open_read_only(&sb.data(), env)
            .unwrap()
            .verify(None, VerifyOptions::default())
            .unwrap();
        hashed += report.blobs_hashed;
        caught += report.errors.iter().filter(|e| e.kind == "hash-mismatch").count();
    }
    assert_eq!(hashed, 5, "each original is hashed on exactly one day in a hundred");
    assert_eq!(caught, 1);
}

struct FixedClock(i64);
impl fotela_core::Clock for FixedClock {
    fn now(&self) -> fotela_protocol::Timestamp {
        fotela_protocol::Timestamp::from_unix_seconds(self.0)
    }
}

#[test]
fn orphan_original() {
    let sb = healthy();
    fs::write(sb.data().join("originals/family/2019/06/stray.jpg"), photo(77)).unwrap();
    let (quick, _) = verify(&sb);
    assert_eq!(kinds(&quick), ["orphan-original"]);
    assert_eq!(quick.errors[0].subject, "p:2019/06/stray.jpg");

    // Adoption turns it into an asset; a second run finds nothing to do.
    let inst = sb.open();
    let report = inst.adopt_orphans(None).unwrap();
    assert_eq!((report.adopted.len(), report.left.len()), (1, 0));
    assert_eq!(inst.adopt_orphans(None).unwrap().adopted.len(), 0);
    drop(inst);
    let (_, full) = verify(&sb);
    assert!(full.ok(), "{full:#?}");
    let sidecar = fs::read_to_string(sb.data().join("meta/family/assets/2019/06/stray.jpg.json")).unwrap();
    assert!(
        sidecar.contains("\"kind\": \"adopt\"") && sidecar.contains("\"captured_local\": \"2019-06-22T08:01:17\""),
        "{sidecar}"
    );
}

#[test]
fn orphans_that_cannot_be_adopted_are_left_alone() {
    let sb = healthy();
    let dir = sb.data().join("originals/family/undated");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("notes.txt"), b"not media").unwrap();
    fs::write(dir.join("copy.jpg"), photo(0)).unwrap(); // content the library already has
    let report = sb.open().adopt_orphans(None).unwrap();
    assert!(report.adopted.is_empty(), "{report:?}");
    assert_eq!(report.left.len(), 2);
    assert!(
        dir.join("notes.txt").exists() && dir.join("copy.jpg").exists(),
        "nothing is deleted"
    );
    assert_eq!(kinds(&verify(&sb).0), ["orphan-original"]);
}

#[test]
fn unreadable_and_duplicated_sidecars() {
    let sb = healthy();
    let path = first_sidecar(&sb);
    let good = fs::read(&path).unwrap();
    fs::write(&path, b"{ this is not json").unwrap();
    let (quick, _) = verify(&sb);
    // The sidecar is unusable, so its original has nobody vouching for it.
    assert_eq!(kinds(&quick), ["bad-sidecar", "index-mismatch", "orphan-original"]);

    fs::write(&path, &good).unwrap();
    fs::write(path.with_file_name("copy.jpg.json"), &good).unwrap();
    let (quick, _) = verify(&sb);
    assert!(kinds(&quick).contains(&"duplicate-asset-id"), "{quick:#?}");
}

#[test]
fn journal_tampering() {
    // A sealed segment changed after sealing.
    let sb = healthy();
    let text = fs::read_to_string(segment(&sb, 1)).unwrap();
    fs::write(segment(&sb, 1), text.replace("\"value\":true", "\"value\":false")).unwrap();
    let (quick, full) = verify(&sb);
    assert_eq!(kinds(&quick), ["journal-chain"]);
    assert_eq!(
        kinds(&full),
        ["index-mismatch", "journal-chain"],
        "and the index no longer matches a rebuild"
    );

    // A record removed from a sealed segment.
    let sb = healthy();
    let text = fs::read_to_string(segment(&sb, 1)).unwrap();
    let shorter: String = text.lines().take(4).map(|l| format!("{l}\n")).collect();
    fs::write(segment(&sb, 1), shorter).unwrap();
    let k = kinds(&verify(&sb).0);
    assert!(k.contains(&"journal-chain") && k.contains(&"journal-gap"), "{k:?}");

    // A whole sealed segment missing.
    let sb = healthy();
    fs::remove_file(segment(&sb, 1)).unwrap();
    assert!(kinds(&verify(&sb).0).contains(&"journal-gap"));

    // A record removed from the open segment: the index is ahead of it.
    let sb = healthy();
    let text = fs::read_to_string(segment(&sb, 6)).unwrap();
    let shorter: String = text.lines().take(2).map(|l| format!("{l}\n")).collect();
    fs::write(segment(&sb, 6), shorter).unwrap();
    assert_eq!(kinds(&verify(&sb).0), ["index-mismatch"]);

    // Garbage in the middle of the open segment.
    let sb = healthy();
    let text = fs::read_to_string(segment(&sb, 6)).unwrap();
    fs::write(
        segment(&sb, 6),
        text.replacen("{\"v\":1,\"seq\":6", "{\"v\":1,\"seq\":6 oops", 1),
    )
    .unwrap();
    assert!(kinds(&verify(&sb).0).contains(&"bad-journal"));
}

#[test]
fn a_torn_journal_tail_is_a_warning_and_the_next_writer_removes_it() {
    let sb = healthy();
    let path = segment(&sb, 6);
    let clean = fs::read(&path).unwrap();
    let mut torn = clean.clone();
    torn.extend_from_slice(b"{\"v\":1,\"seq\":8,\"ts\":\"2026");
    fs::write(&path, &torn).unwrap();
    let (quick, full) = verify(&sb);
    assert!(quick.ok() && full.ok(), "{quick:#?}");
    assert!(quick.warnings.iter().any(|w| w.kind == "torn-journal-tail"));

    let inst = sb.open();
    assert!(
        inst.recovery_notes().iter().any(|n| n.contains("unfinished journal record")),
        "{:?}",
        inst.recovery_notes()
    );
    drop(inst);
    assert_eq!(fs::read(&path).unwrap(), clean);
    let (quick, _) = verify(&sb);
    assert!(quick.ok() && quick.warnings.is_empty());
}

#[test]
fn an_index_that_disagrees_with_the_truth_files() {
    // Edited behind our back: counts still match, only the full pass sees it.
    let sb = healthy();
    {
        let conn = rusqlite::Connection::open(sb.data().join("db/index.db")).unwrap();
        conn.execute("UPDATE asset SET favorite = 1 - favorite WHERE rowid = 1", [])
            .unwrap();
    }
    let (quick, full) = verify(&sb);
    assert!(quick.ok());
    assert_eq!(kinds(&full), ["index-mismatch"]);
    assert!(full.errors[0].detail.contains("first difference"), "{:?}", full.errors[0]);

    // A row missing: the quick pass sees it too.
    {
        let conn = rusqlite::Connection::open(sb.data().join("db/index.db")).unwrap();
        conn.execute("DELETE FROM asset WHERE rowid = 1", []).unwrap();
    }
    assert_eq!(kinds(&verify(&sb).0), ["index-mismatch"]);

    // No index at all is only a warning: it is a cache.
    fs::remove_file(sb.data().join("db/index.db")).unwrap();
    let (quick, full) = verify(&sb);
    assert!(quick.ok() && full.ok());
    assert!(quick.warnings.iter().any(|w| w.kind == "no-index"));
    // `rebuild` is the cure for all three.
    drop(sb.open());
    let (quick, full) = verify(&sb);
    assert!(quick.ok() && full.ok() && full.warnings.is_empty(), "{full:#?}");
}

#[test]
fn an_original_purged_while_a_full_verify_reads_is_no_finding_and_one_damaged_meanwhile_is() {
    let sb = healthy();
    let inst = sb.open();
    let trashed = sb.asset_ids()[0].clone();
    fotela_core::trash::trash(&inst, "family", &[trashed], "user:test").unwrap();
    let before = sb.originals();
    let mut run = inst.verify_begin(None, FULL).unwrap();
    while run.step(&inst).unwrap() {}

    // Between the steps on the writer and the reading off it.
    let emptied = fotela_core::trash::empty(&inst, "family", 0, "trash").unwrap().unwrap();
    assert_eq!(emptied.purged, 1);
    let after = sb.originals();
    assert!(after.len() < before.len(), "its originals are gone");
    let damaged = sb.data().join("originals/family").join(&after[0]);
    let mut bytes = fs::read(&damaged).unwrap();
    let middle = bytes.len() / 2;
    bytes[middle] ^= 0xff;
    fs::write(&damaged, bytes).unwrap();

    while run.read() {}
    let report = run.finish(&inst).unwrap();
    let found: Vec<(&str, &str)> = (report.errors.iter()).map(|e| (e.kind, e.subject.as_str())).collect();
    assert_eq!(found, [("hash-mismatch", format!("p:{}", after[0]).as_str())], "{report:#?}");
    assert!(report.warnings.is_empty(), "{report:#?}");
}

#[test]
fn sidecars_that_come_back_while_a_full_verify_reads_are_no_mismatch() {
    let sb = healthy();
    let (sidecar, key) = (sb.sidecar_files()[0].clone(), sb.sidecars()[0].clone());
    let original = sb.original_of(&key);
    let (photo, words) = (fs::read(&original).unwrap(), fs::read(&sidecar).unwrap());
    fs::remove_file(&original).unwrap();
    fs::remove_file(&sidecar).unwrap();
    sb.open().rebuild_index().unwrap();
    let inst = sb.open();
    let mut run = inst.verify_begin(None, FULL).unwrap();
    while run.step(&inst).unwrap() {}

    // As putting back leaves them until the last is there and the index is built again.
    let marker = sb.data().join("meta/family/.returning");
    fs::write(&marker, b"now").unwrap();
    fs::write(&original, &photo).unwrap();
    fs::write(&sidecar, &words).unwrap();
    while run.read() {}
    let report = run.finish(&inst).unwrap();
    assert_eq!(report.errors, [], "{report:#?}");

    fs::remove_file(&marker).unwrap();
    let mut run = inst.verify_begin(None, FULL).unwrap();
    while run.step(&inst).unwrap() {}
    while run.read() {}
    let kinds: Vec<_> = run.finish(&inst).unwrap().errors.iter().map(|e| e.kind).collect();
    assert!(kinds.contains(&"index-mismatch"), "without the marker it is one: {kinds:?}");
}

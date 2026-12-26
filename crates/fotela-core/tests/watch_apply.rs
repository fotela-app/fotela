//! Importing a batch of ready files from a watched folder: what becomes of
//! each file, what is remembered, and what the switch removes.

use crate::common;
use common::*;
use fotela_core::watch::{Entry, WatchFolder};
use fotela_core::{Error, Instance};
use fotela_media::testkit::{JpegSpec, MovSpec, jpeg, mov};
use std::fs;
use std::path::PathBuf;
use std::time::UNIX_EPOCH;

fn phone(sb: &Sandbox) -> PathBuf {
    let dir = sb.dir.path().join("phone");
    fs::create_dir_all(&dir).unwrap();
    dir.canonicalize().unwrap()
}

fn put(dir: &std::path::Path, rel: &str, bytes: &[u8]) {
    let path = dir.join(rel);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, bytes).unwrap();
}

fn folder(inst: &Instance, dir: &std::path::Path, delete_after_import: bool) -> WatchFolder {
    WatchFolder {
        dir: dir.to_str().unwrap().to_owned(),
        library_id: inst.library("family").unwrap().library_id.clone(),
        delete_after_import,
    }
}

fn entry(dir: &std::path::Path, rel: &str) -> Entry {
    let meta = fs::metadata(dir.join(rel)).unwrap();
    let ns = meta.modified().unwrap().duration_since(UNIX_EPOCH).unwrap().as_nanos() as i64;
    Entry {
        path: rel.to_owned(),
        size: meta.len(),
        modified_ns: ns,
    }
}

/// Each file on its own, as a unit.
fn singles(dir: &std::path::Path, rels: &[&str]) -> Vec<Vec<Entry>> {
    rels.iter().map(|rel| vec![entry(dir, rel)]).collect()
}

fn pair(dir: &std::path::Path) {
    put(
        dir,
        "IMG_1.HEIC",
        &jpeg(&JpegSpec {
            date_time_original: Some("2020:01:01 10:00:00"),
            payload: b"live still",
            ..Default::default()
        }),
    );
    put(
        dir,
        "IMG_1.MOV",
        &mov(&MovSpec {
            duration_ms: 2500,
            payload: b"live video",
            ..Default::default()
        }),
    );
}

fn outcome_of(inst: &Instance, dir: &std::path::Path, rel: &str) -> Option<(String, Option<String>)> {
    inst.watch_seen(dir.to_str().unwrap())
        .unwrap()
        .into_iter()
        .find(|(p, _)| p == rel)
        .map(|(_, s)| (s.outcome, s.reason))
}

#[test]
fn ready_files_become_the_assets_a_folder_import_gives() {
    let sb = Sandbox::new();
    let dir = phone(&sb);
    for n in 0..5 {
        put(&dir, &format!("p{n}.jpg"), &photo(n));
        sb.write(&format!("p{n}.jpg"), &photo(n));
    }
    let inst = sb.open();
    let rels = ["p0.jpg", "p1.jpg", "p2.jpg", "p3.jpg", "p4.jpg"];
    let report = inst.watch_import(&folder(&inst, &dir, false), &singles(&dir, &rels)).unwrap();
    assert_eq!(report.imported, 5, "{report:?}");

    let other = Sandbox::new();
    for n in 0..5 {
        other.write(&format!("p{n}.jpg"), &photo(n));
    }
    other.open().import("family", &other.src()).unwrap();
    assert_eq!(sb.sidecars().len(), other.sidecars().len());
    // The names too, where they do not come from a key of the library's own.
    let held = |sb: &Sandbox| {
        let mut held: Vec<Vec<u8>> = sb.original_files().iter().map(|file| sb.original_bytes(file)).collect();
        held.sort();
        held
    };
    assert!(held(&sb) == held(&other), "not the same photos");
    assert!(encrypted() || sb.originals() == other.originals());
}

#[test]
fn a_picture_and_its_video_in_one_unit_become_one_asset() {
    let sb = Sandbox::new();
    let dir = phone(&sb);
    pair(&dir);
    let inst = sb.open();
    let unit = vec![entry(&dir, "IMG_1.HEIC"), entry(&dir, "IMG_1.MOV")];
    let report = inst.watch_import(&folder(&inst, &dir, false), &[unit]).unwrap();
    assert_eq!(report.imported, 2, "{report:?}");
    assert_eq!(sb.sidecars().len(), 1);
}

#[test]
fn every_file_gets_a_row_saying_what_became_of_it() {
    let sb = Sandbox::new();
    let dir = phone(&sb);
    put(&dir, "a.jpg", &photo(1));
    let inst = sb.open();
    let f = folder(&inst, &dir, false);
    inst.watch_import(&f, &singles(&dir, &["a.jpg"])).unwrap();
    put(&dir, "b.jpg", &photo(1));
    put(&dir, "notes.txt", b"remember the milk");
    put(&dir, "empty.jpg", b"");
    let report = inst
        .watch_import(&f, &singles(&dir, &["b.jpg", "notes.txt", "empty.jpg"]))
        .unwrap();
    assert_eq!((report.duplicates, report.skipped, report.failed), (1, 2, 0), "{report:?}");
    assert_eq!(outcome_of(&inst, &dir, "a.jpg").unwrap().0, "imported");
    assert_eq!(outcome_of(&inst, &dir, "b.jpg").unwrap(), ("duplicate".into(), None));
    let (outcome, reason) = outcome_of(&inst, &dir, "notes.txt").unwrap();
    assert_eq!(outcome, "skipped");
    assert!(reason.is_some_and(|r| !r.is_empty()));
    assert_eq!(
        outcome_of(&inst, &dir, "empty.jpg").unwrap(),
        ("skipped".into(), Some("empty file".into()))
    );
    assert_eq!(report.recorded.len(), 3);
}

#[test]
fn the_folder_is_as_it_was_without_the_switch() {
    let sb = Sandbox::new();
    let dir = phone(&sb);
    put(&dir, "a.jpg", &photo(1));
    put(&dir, "2026/b.jpg", &photo(2));
    put(&dir, "notes.txt", b"text");
    let before = folder_snapshot(&dir);
    let inst = sb.open();
    let report = inst
        .watch_import(
            &folder(&inst, &dir, false),
            &singles(&dir, &["a.jpg", "2026/b.jpg", "notes.txt"]),
        )
        .unwrap();
    assert_eq!(report.imported, 2);
    assert!(report.removed.is_empty());
    assert_eq!(folder_snapshot(&dir), before);
}

#[test]
fn a_file_that_changed_since_it_was_listed_is_left_for_later_with_its_whole_unit() {
    let sb = Sandbox::new();
    let dir = phone(&sb);
    pair(&dir);
    let unit = vec![entry(&dir, "IMG_1.HEIC"), entry(&dir, "IMG_1.MOV")];
    put(&dir, "IMG_1.HEIC", &photo(7));
    let inst = sb.open();
    let report = inst.watch_import(&folder(&inst, &dir, false), &[unit]).unwrap();
    assert_eq!(report.deferred, ["IMG_1.HEIC", "IMG_1.MOV"]);
    assert_eq!(report.imported, 0);
    assert!(sb.sidecars().is_empty());
    assert!(inst.watch_seen(dir.to_str().unwrap()).unwrap().is_empty());
}

#[test]
fn a_file_that_vanished_since_it_was_listed_is_left_for_later() {
    let sb = Sandbox::new();
    let dir = phone(&sb);
    put(&dir, "a.jpg", &photo(1));
    put(&dir, "b.jpg", &photo(2));
    let units = singles(&dir, &["a.jpg", "b.jpg"]);
    fs::remove_file(dir.join("a.jpg")).unwrap();
    let inst = sb.open();
    let report = inst.watch_import(&folder(&inst, &dir, false), &units).unwrap();
    assert_eq!(report.deferred, ["a.jpg"]);
    assert_eq!(report.imported, 1);
    assert_eq!(sb.sidecars().len(), 1);
    assert!(outcome_of(&inst, &dir, "a.jpg").is_none());
}

#[test]
fn with_the_switch_imported_files_are_gone_and_the_library_holds_their_bytes() {
    let sb = Sandbox::new();
    let dir = phone(&sb);
    put(&dir, "a.jpg", &photo(1));
    put(&dir, "b.jpg", &photo(2));
    let inst = sb.open();
    let report = inst
        .watch_import(&folder(&inst, &dir, true), &singles(&dir, &["a.jpg", "b.jpg"]))
        .unwrap();
    assert_eq!(report.removed, ["a.jpg", "b.jpg"]);
    assert_eq!(report.imported, 2);
    assert!(report.recorded.is_empty());
    assert!(!dir.join("a.jpg").exists() && !dir.join("b.jpg").exists());
    let stored: Vec<Vec<u8>> = sb.original_files().iter().map(|file| sb.original_bytes(file)).collect();
    assert!(stored.contains(&photo(1)) && stored.contains(&photo(2)));
}

#[test]
fn with_the_switch_a_file_the_library_already_had_is_removed_too() {
    let sb = Sandbox::new();
    let dir = phone(&sb);
    put(&dir, "a.jpg", &photo(1));
    let inst = sb.open();
    inst.watch_import(&folder(&inst, &dir, false), &singles(&dir, &["a.jpg"]))
        .unwrap();
    put(&dir, "copy.jpg", &photo(1));
    let report = inst
        .watch_import(&folder(&inst, &dir, true), &singles(&dir, &["copy.jpg"]))
        .unwrap();
    assert_eq!(report.duplicates, 1, "{report:?}");
    assert_eq!(report.removed, ["copy.jpg"]);
    assert!(!dir.join("copy.jpg").exists());
    assert_eq!(sb.sidecars().len(), 1);
}

#[test]
fn with_the_switch_skipped_files_stay_and_are_listed() {
    let sb = Sandbox::new();
    let dir = phone(&sb);
    put(&dir, "a.jpg", &photo(1));
    put(&dir, "notes.txt", b"text");
    let inst = sb.open();
    let report = inst
        .watch_import(&folder(&inst, &dir, true), &singles(&dir, &["a.jpg", "notes.txt"]))
        .unwrap();
    assert_eq!(report.removed, ["a.jpg"]);
    assert_eq!(report.skipped, 1);
    assert!(dir.join("notes.txt").exists());
    assert_eq!(outcome_of(&inst, &dir, "notes.txt").unwrap().0, "skipped");
}

#[test]
fn with_the_switch_directories_stay() {
    let sb = Sandbox::new();
    let dir = phone(&sb);
    put(&dir, "2026/a.jpg", &photo(1));
    let inst = sb.open();
    let report = inst
        .watch_import(&folder(&inst, &dir, true), &singles(&dir, &["2026/a.jpg"]))
        .unwrap();
    assert_eq!(report.removed, ["2026/a.jpg"]);
    assert!(!dir.join("2026/a.jpg").exists());
    assert!(dir.join("2026").is_dir());
}

#[test]
fn a_folder_whose_library_is_gone_is_refused_without_touching_anything() {
    let sb = Sandbox::new();
    let dir = phone(&sb);
    put(&dir, "a.jpg", &photo(1));
    let units = singles(&dir, &["a.jpg"]);
    let before = folder_snapshot(&dir);
    let elsewhere = Sandbox::new();
    let mut f = folder(&sb.open(), &dir, true);
    let _ = elsewhere.open();
    let mut second = elsewhere.open();
    second.create_library("other", None).unwrap();
    f.library_id = second.library("other").unwrap().library_id.clone();
    assert_ne!(f.library_id, folder(&sb.open(), &dir, true).library_id);
    let inst = sb.open();
    let err = inst.watch_import(&f, &units).unwrap_err();
    assert!(matches!(err, Error::Rejected(_)), "{err:?}");
    assert_eq!(folder_snapshot(&dir), before);
    assert!(sb.sidecars().is_empty());
}

#[test]
fn importing_the_same_batch_twice_adds_nothing() {
    let sb = Sandbox::new();
    let dir = phone(&sb);
    put(&dir, "a.jpg", &photo(1));
    put(&dir, "b.jpg", &photo(2));
    let inst = sb.open();
    let f = folder(&inst, &dir, false);
    let units = singles(&dir, &["a.jpg", "b.jpg"]);
    inst.watch_import(&f, &units).unwrap();
    let again = inst.watch_import(&f, &units).unwrap();
    assert_eq!((again.imported, again.duplicates), (0, 2), "{again:?}");
    assert_eq!(sb.sidecars().len(), 2);
}

#[test]
fn a_purged_photo_still_in_the_folder_does_not_come_back() {
    use fotela_protocol::Op;
    let sb = Sandbox::new();
    let dir = phone(&sb);
    put(&dir, "a.jpg", &photo(1));
    let inst = sb.open();
    let f = folder(&inst, &dir, false);
    inst.watch_import(&f, &singles(&dir, &["a.jpg"])).unwrap();
    let asset = sb.asset_ids().remove(0);
    inst.submit(
        "family",
        Op::AssetTrash {
            assets: vec![asset.clone()],
        },
        None,
        "test",
    )
    .unwrap();
    let purge = Op::AssetPurge {
        asset,
        content_hashes: Vec::new(),
    };
    inst.submit("family", purge, None, "test").unwrap();
    assert!(sb.sidecars().is_empty());

    // As after a rebuild: nothing is remembered of the folder.
    inst.watch_forget(&f.dir, &["a.jpg".to_owned()]).unwrap();
    // The same bytes under a second name in the same batch: skipped as well,
    // not called a duplicate of something the library does not hold.
    put(&dir, "b.jpg", &photo(1));
    let report = inst.watch_import(&f, &singles(&dir, &["a.jpg", "b.jpg"])).unwrap();
    assert_eq!((report.imported, report.duplicates, report.skipped), (0, 0, 2));
    assert!(sb.sidecars().is_empty(), "the purged photo came back");
    assert_eq!(outcome_of(&inst, &dir, "b.jpg").unwrap().0, "skipped");
    let (outcome, reason) = outcome_of(&inst, &dir, "a.jpg").unwrap();
    assert_eq!(outcome, "skipped");
    assert!(reason.unwrap().contains("purged"));
    assert!(dir.join("a.jpg").exists());
}

#[cfg(unix)]
#[test]
fn with_the_switch_a_file_reached_through_a_linked_folder_stays_and_is_listed_once() {
    let sb = Sandbox::new();
    let dir = phone(&sb);
    let real = sb.dir.path().join("elsewhere");
    fs::create_dir_all(&real).unwrap();
    fs::write(real.join("a.jpg"), photo(1)).unwrap();
    std::os::unix::fs::symlink(&real, dir.join("link")).unwrap();
    let inst = sb.open();
    let f = folder(&inst, &dir, true);

    let report = inst.watch_import(&f, &singles(&dir, &["link/a.jpg"])).unwrap();
    assert!(real.join("a.jpg").exists(), "a file outside the folder was removed");
    assert_eq!(sb.sidecars().len(), 1, "its content is in the library all the same");
    assert!(report.removed.is_empty() && report.deferred.is_empty(), "{report:?}");
    assert_eq!((report.imported, report.failed), (0, 1));
    // A row, so that it is not read again at every look.
    let (outcome, reason) = outcome_of(&inst, &dir, "link/a.jpg").unwrap();
    assert_eq!(outcome, "failed");
    assert_eq!(reason.unwrap(), "the file is not the one that was imported; it stays");
}

fn trash_all(sb: &Sandbox, inst: &Instance) {
    let op = fotela_protocol::Op::AssetTrash { assets: sb.asset_ids() };
    inst.submit("family", op, None, "user:test").unwrap();
}

#[test]
fn with_the_switch_a_file_whose_content_stays_in_the_trash_is_kept_and_listed() {
    let sb = Sandbox::new();
    let dir = phone(&sb);
    sb.write("p.jpg", &photo(1));
    let inst = sb.open();
    inst.import("family", &sb.src()).unwrap();
    trash_all(&sb, &inst);
    put(&dir, "p.jpg", &photo(1));
    let report = inst
        .watch_import(&folder(&inst, &dir, true), &singles(&dir, &["p.jpg"]))
        .unwrap();
    assert_eq!(
        (report.skipped, report.duplicates, report.removed.len()),
        (1, 0, 0),
        "{report:?}"
    );
    assert!(dir.join("p.jpg").exists());
    let (outcome, reason) = outcome_of(&inst, &dir, "p.jpg").unwrap();
    assert_eq!(outcome, "skipped");
    assert!(reason.unwrap().contains("trash"));
}

#[test]
fn with_the_switch_a_newly_seen_file_restores_its_asset_and_is_removed() {
    let sb = Sandbox::new();
    let dir = phone(&sb);
    sb.write("p.jpg", &photo(1));
    let inst = sb.open();
    inst.import("family", &sb.src()).unwrap();
    trash_all(&sb, &inst);
    put(&dir, "p.jpg", &photo(1));
    let phone = folder(&inst, &dir, true);
    let report = inst
        .watch_import_as(&phone, &singles(&dir, &["p.jpg"]), true)
        .and_then(|report| inst.watch_prove(&phone, report))
        .unwrap();
    assert_eq!(report.removed, ["p.jpg"], "{report:?}");
    assert!(!dir.join("p.jpg").exists());
    assert_eq!(inst.status().unwrap().libraries[0].trashed, 0);
}

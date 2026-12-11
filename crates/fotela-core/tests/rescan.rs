//! Scanning an external library again: what the user did in the folder since
//! (moved, renamed, edited, deleted, put back) and what becomes of the
//! assets. The folder itself is never changed by any of it.

use crate::common;
use common::*;
use fotela_core::{Instance, MergePair, ScanOptions, ScanReport};
use fotela_media::testkit::{JpegSpec, photo_jpeg};
use fotela_protocol::Op;
use std::collections::BTreeMap;
use std::fs;

const SHARED: &str = "meta/shared/assets";
const TAG: &str = "original missing";

fn put(sb: &Sandbox, rel: &str, bytes: &[u8]) {
    let path = sb.external().join(rel);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, bytes).unwrap();
}

/// Three photos and a video, scanned.
fn library() -> Sandbox {
    let sb = Sandbox::with_external();
    put(&sb, "a.jpg", &photo(1));
    put(&sb, "2019/trip/b.jpg", &photo(2));
    put(&sb, "2019/trip/c.jpg", &photo(3));
    put(&sb, "2019/clip.mov", &long_video(1));
    let report = scan(&sb.open());
    assert_eq!(report.assets, 4, "{report:?}");
    sb
}

fn scan(inst: &Instance) -> ScanReport {
    inst.scan("shared", ScanOptions::default()).unwrap()
}

/// Every asset sidecar of the library, by asset id.
fn sidecars(sb: &Sandbox) -> BTreeMap<String, serde_json::Value> {
    list(&sb.data().join(SHARED))
        .into_iter()
        .map(|rel| {
            let text = fs::read_to_string(sb.data().join(SHARED).join(rel)).unwrap();
            let v: serde_json::Value = serde_json::from_str(&text).unwrap();
            (v["asset_id"].as_str().unwrap().to_owned(), v)
        })
        .filter(|(_, v)| v.get("blobs").is_some())
        .collect()
}

/// The id of the asset one of whose files was last found under this name.
fn asset_named(sb: &Sandbox, name: &str) -> String {
    let found: Vec<String> = sidecars(sb)
        .into_iter()
        .filter(|(_, v)| v["blobs"].as_array().unwrap().iter().any(|b| b["original_name"] == name))
        .map(|(id, _)| id)
        .collect();
    assert_eq!(found.len(), 1, "exactly one asset for {name}: {found:?}");
    found.into_iter().next().unwrap()
}

fn locator_of(sb: &Sandbox, asset: &str) -> String {
    sidecars(sb)[asset]["blobs"][0]["locator"].as_str().unwrap().to_owned()
}

/// A sidecar without the two things a move may change.
fn apart_from_the_place(mut sidecar: serde_json::Value) -> serde_json::Value {
    for blob in sidecar["blobs"].as_array_mut().unwrap() {
        let blob = blob.as_object_mut().unwrap();
        blob.remove("locator");
        blob.remove("original_name");
    }
    sidecar
}

/// The assets carrying the tag, from the canonical dump.
fn tagged(inst: &Instance) -> Vec<String> {
    let mut out = Vec::new();
    for line in inst.dump().unwrap().lines() {
        if let Ok(serde_json::Value::Array(cells)) = serde_json::from_str::<serde_json::Value>(line)
            && cells.len() == 4
            && cells[1] == TAG
        {
            out.push(cells[0].as_str().unwrap().to_owned());
        }
    }
    out
}

fn journal_seq(inst: &Instance) -> u64 {
    let status = inst.status().unwrap();
    status.libraries.iter().find(|l| l.slug == "shared").unwrap().journal_seq
}

fn assets(inst: &Instance) -> u64 {
    let status = inst.status().unwrap();
    status.libraries.iter().find(|l| l.slug == "shared").unwrap().assets
}

/// Whether taking the permissions off a file keeps this user out. It does
/// not for root, and then the tests that lock something prove nothing; they
/// say so instead of passing quietly.
#[cfg(unix)]
fn locks_hold(sb: &Sandbox) -> bool {
    use std::os::unix::fs::PermissionsExt;
    let probe = sb.dir.path().join("probe");
    fs::write(&probe, b"x").unwrap();
    fs::set_permissions(&probe, fs::Permissions::from_mode(0o000)).unwrap();
    let held = fs::read(&probe).is_err();
    fs::remove_file(&probe).unwrap();
    if !held {
        println!("NOT TESTED: this user reads files it has no permission for (root?), so nothing can be made unreadable");
    }
    held
}

#[test]
fn a_renamed_folder_keeps_every_asset_and_its_tags() {
    let sb = library();
    let inst = sb.open();
    let b = asset_named(&sb, "b.jpg");
    inst.submit(
        "shared",
        Op::TagAdd {
            assets: vec![b.clone()],
            tag: "Holiday".into(),
        },
        None,
        "test",
    )
    .unwrap();
    inst.submit(
        "shared",
        Op::FavoriteSet {
            assets: vec![b.clone()],
            value: true,
        },
        None,
        "test",
    )
    .unwrap();
    let before = sidecars(&sb);
    let seq = journal_seq(&inst);

    fs::rename(sb.external().join("2019"), sb.external().join("Italy 2019")).unwrap();
    let report = scan(&inst);
    assert_eq!(
        (report.moved, report.assets, report.missing, report.found, report.duplicates),
        (3, 0, 0, 0, 4),
        "{report:?}"
    );
    assert_eq!(
        report.hashed, 3,
        "the files at new places are read, the one that stayed is not"
    );
    let after = sidecars(&sb);
    assert_eq!(
        after.keys().collect::<Vec<_>>(),
        before.keys().collect::<Vec<_>>(),
        "the same assets"
    );
    assert_eq!(assets(&inst), 4);
    for (id, old) in &before {
        let new = &after[id];
        assert_eq!(apart_from_the_place(new.clone()), apart_from_the_place(old.clone()));
        let moved = old["blobs"][0]["original_name"] != "a.jpg";
        assert_eq!(new["blobs"][0]["locator"] != old["blobs"][0]["locator"], moved, "{id}");
        assert_eq!(new["blobs"][0]["original_name"], old["blobs"][0]["original_name"]);
    }
    assert!(locator_of(&sb, &b).contains("Italy 2019/trip/b.jpg"));
    assert_eq!(journal_seq(&inst), seq, "a move is not a journal matter");
    let dump = inst.dump().unwrap();
    assert!(dump.contains("holiday"), "the tag is still on it: {dump}");
    assert!(tagged(&inst).is_empty());
    assert!(!sb.data().join("meta/shared/.importing").exists());
    // And once more: nothing left to do.
    let again = scan(&inst);
    assert_eq!((again.moved, again.hashed), (0, 0), "{again:?}");
}

#[test]
fn a_moved_and_renamed_file_keeps_its_asset_and_takes_the_new_name() {
    let sb = library();
    let inst = sb.open();
    let a = asset_named(&sb, "a.jpg");
    fs::create_dir_all(sb.external().join("best")).unwrap();
    fs::rename(sb.external().join("a.jpg"), sb.external().join("best/sunset.jpg")).unwrap();
    let report = scan(&inst);
    assert_eq!((report.moved, report.assets, report.missing), (1, 0, 0), "{report:?}");
    assert_eq!(asset_named(&sb, "sunset.jpg"), a);
    assert!(locator_of(&sb, &a).ends_with("best/sunset.jpg"));
    assert_eq!(assets(&inst), 4);
}

#[test]
fn a_file_edited_in_place_is_a_new_asset_and_the_old_one_is_tagged_original_missing() {
    let sb = library();
    let inst = sb.open();
    let old = asset_named(&sb, "a.jpg");
    let old_sidecar = sidecars(&sb)[&old].clone();
    put(&sb, "a.jpg", &photo(77));
    let report = scan(&inst);
    assert_eq!((report.assets, report.missing, report.moved), (1, 1, 0), "{report:?}");
    assert_eq!(assets(&inst), 5);
    assert_eq!(tagged(&inst), std::slice::from_ref(&old));
    let now = sidecars(&sb);
    assert_eq!(now[&old], old_sidecar, "what was known of the old picture is kept as it was");
    let new: Vec<&String> = now
        .iter()
        .filter(|(id, v)| **id != old && v["blobs"][0]["original_name"] == "a.jpg")
        .map(|(id, _)| id)
        .collect();
    assert_eq!(new.len(), 1, "and the edited file is an asset of its own");
    let journal = fs::read_dir(sb.data().join("meta/shared/journal"))
        .unwrap()
        .map(|e| fs::read_to_string(e.unwrap().path()).unwrap())
        .collect::<String>();
    assert!(
        journal.contains("\"actor\":\"scan\"") && journal.contains("\"op\":\"tag.add\""),
        "{journal}"
    );
}

#[test]
fn a_deleted_file_is_tagged_once_however_often_the_library_is_scanned() {
    let sb = library();
    let inst = sb.open();
    let a = asset_named(&sb, "a.jpg");
    fs::remove_file(sb.external().join("a.jpg")).unwrap();
    let first = scan(&inst);
    assert_eq!((first.missing, first.scanned, first.assets), (1, 3, 0), "{first:?}");
    assert!(!first.missing_not_checked);
    assert_eq!(tagged(&inst), [a]);
    let (seq, dump) = (journal_seq(&inst), inst.dump().unwrap());
    for _ in 0..2 {
        let again = scan(&inst);
        assert_eq!((again.missing, again.found), (0, 0), "{again:?}");
    }
    assert_eq!(journal_seq(&inst), seq, "the journal did not grow");
    assert_eq!(inst.dump().unwrap(), dump);
    assert_eq!(assets(&inst), 4, "the asset and what is known of it stay");
}

#[test]
fn a_file_put_back_loses_the_tag_and_is_the_same_asset() {
    let sb = library();
    let inst = sb.open();
    let a = asset_named(&sb, "a.jpg");
    let before = sidecars(&sb);
    fs::remove_file(sb.external().join("a.jpg")).unwrap();
    scan(&inst);
    assert_eq!(tagged(&inst), std::slice::from_ref(&a));
    put(&sb, "a.jpg", &photo(1));
    let back = scan(&inst);
    assert_eq!((back.found, back.missing, back.assets, back.moved), (1, 0, 0, 0), "{back:?}");
    assert!(tagged(&inst).is_empty());
    assert_eq!(sidecars(&sb), before, "the same asset, the same sidecar");
    // Put back somewhere else is as good.
    fs::remove_file(sb.external().join("a.jpg")).unwrap();
    scan(&inst);
    put(&sb, "restored/a (1).jpg", &photo(1));
    let elsewhere = scan(&inst);
    assert_eq!(
        (elsewhere.found, elsewhere.moved, elsewhere.assets),
        (1, 1, 0),
        "{elsewhere:?}"
    );
    assert_eq!(asset_named(&sb, "a (1).jpg"), a);
    assert!(tagged(&inst).is_empty());
}

#[test]
fn a_copy_left_behind_when_the_original_is_deleted_takes_over_as_the_asset_s_file() {
    let sb = library();
    put(&sb, "backup/a copy.jpg", &photo(1));
    let inst = sb.open();
    let a = asset_named(&sb, "a.jpg");
    let with_copy = scan(&inst);
    assert_eq!(
        (with_copy.duplicates, with_copy.moved),
        (5, 0),
        "the asset stays where it was: {with_copy:?}"
    );
    assert!(locator_of(&sb, &a).ends_with(":a.jpg"));
    fs::remove_file(sb.external().join("a.jpg")).unwrap();
    let report = scan(&inst);
    assert_eq!((report.moved, report.missing, report.assets), (1, 0, 0), "{report:?}");
    assert!(locator_of(&sb, &a).ends_with("backup/a copy.jpg"));
    assert!(tagged(&inst).is_empty());
}

#[cfg(unix)]
#[test]
fn nothing_is_tagged_missing_when_part_of_the_folder_could_not_be_read() {
    use std::os::unix::fs::PermissionsExt;
    let sb = library();
    if !locks_hold(&sb) {
        return;
    }
    let inst = sb.open();
    let a = asset_named(&sb, "a.jpg");
    fs::remove_file(sb.external().join("a.jpg")).unwrap();
    let closed = sb.external().join("2019/trip");
    fs::set_permissions(&closed, fs::Permissions::from_mode(0o000)).unwrap();
    let report = inst.scan("shared", ScanOptions::default());
    fs::set_permissions(&closed, fs::Permissions::from_mode(0o755)).unwrap();
    let report = report.unwrap();
    assert!(report.missing_not_checked, "{report:?}");
    assert_eq!(
        report.missing, 0,
        "not the two that could not be seen, and not the one that is gone"
    );
    assert_eq!(report.failed.len(), 1, "{report:?}");
    assert!(tagged(&inst).is_empty());
    // With the folder readable again, the file that really is gone is found out.
    let after = scan(&inst);
    assert_eq!((after.missing, after.hashed), (1, 0), "{after:?}");
    assert!(!after.missing_not_checked);
    assert_eq!(tagged(&inst), [a]);
}

#[test]
fn an_asset_of_two_files_is_tagged_while_either_is_gone_and_only_once() {
    let sb = Sandbox::with_external();
    let picture = photo_jpeg(
        &JpegSpec {
            date_time_original: Some("2021:03:01 10:00:00"),
            ..Default::default()
        },
        40,
        20,
    );
    put(&sb, "live/IMG_1.jpg", &picture);
    put(&sb, "live/IMG_1.mov", &live_video(1));
    put(&sb, "other.jpg", &photo(9));
    let mut inst = sb.open();
    assert_eq!(scan(&inst).assets, 3, "a scan pairs nothing");
    let (kept, absorbed) = (asset_named(&sb, "IMG_1.jpg"), asset_named(&sb, "IMG_1.mov"));
    let pair = MergePair {
        kept: kept.clone(),
        absorbed,
    };
    inst.merge("shared", &[pair], true).unwrap();
    assert_eq!(sidecars(&sb)[&kept]["blobs"].as_array().unwrap().len(), 2);
    let settled = scan(&inst);
    assert_eq!((settled.assets, settled.moved, settled.missing), (0, 0, 0), "{settled:?}");

    // Both files move together: one sidecar, two places.
    fs::rename(sb.external().join("live"), sb.external().join("live photos")).unwrap();
    let moved = scan(&inst);
    assert_eq!((moved.moved, moved.assets, moved.missing), (2, 0, 0), "{moved:?}");
    for blob in sidecars(&sb)[&kept]["blobs"].as_array().unwrap() {
        assert!(blob["locator"].as_str().unwrap().contains("live photos/"), "{blob}");
    }

    fs::remove_file(sb.external().join("live photos/IMG_1.mov")).unwrap();
    let lost = scan(&inst);
    assert_eq!((lost.missing, lost.found), (1, 0), "{lost:?}");
    assert_eq!(tagged(&inst), std::slice::from_ref(&kept));
    let seq = journal_seq(&inst);
    let again = scan(&inst);
    assert_eq!(
        (again.missing, again.found),
        (0, 0),
        "neither added again nor taken off: {again:?}"
    );
    assert_eq!(journal_seq(&inst), seq);

    put(&sb, "live photos/IMG_1.mov", &live_video(1));
    let back = scan(&inst);
    assert_eq!((back.found, back.missing), (1, 0), "{back:?}");
    assert!(tagged(&inst).is_empty());
}

#[test]
fn a_trashed_asset_is_tagged_and_untagged_like_any_other() {
    let sb = library();
    let inst = sb.open();
    let a = asset_named(&sb, "a.jpg");
    inst.submit("shared", Op::AssetTrash { assets: vec![a.clone()] }, None, "test")
        .unwrap();
    fs::remove_file(sb.external().join("a.jpg")).unwrap();
    assert_eq!(scan(&inst).missing, 1);
    assert_eq!(scan(&inst).missing, 0, "once");
    put(&sb, "a.jpg", &photo(1));
    assert_eq!(scan(&inst).found, 1);
    assert!(tagged(&inst).is_empty());
}

fn sidecar_bytes(sb: &Sandbox, asset: &str) -> String {
    for rel in list(&sb.data().join(SHARED)) {
        let text = fs::read_to_string(sb.data().join(SHARED).join(rel)).unwrap();
        let v: serde_json::Value = serde_json::from_str(&text).unwrap();
        if v["asset_id"] == asset && v.get("blobs").is_some() {
            return text;
        }
    }
    panic!("no sidecar for {asset}");
}

#[test]
fn a_move_rewrites_the_sidecar_in_the_locator_and_the_name_and_in_no_other_byte() {
    let sb = library();
    let inst = sb.open();
    let a = asset_named(&sb, "a.jpg");
    let old_text = sidecar_bytes(&sb, &a);
    let old_locator = locator_of(&sb, &a);
    fs::create_dir_all(sb.external().join("best")).unwrap();
    fs::rename(sb.external().join("a.jpg"), sb.external().join("best/sunset.jpg")).unwrap();
    scan(&inst);
    let new_text = sidecar_bytes(&sb, &a);
    let new_locator = locator_of(&sb, &a);
    assert_ne!(new_text, old_text);
    let quote = |s: &str| serde_json::to_string(s).unwrap();
    let put_back = new_text
        .replace(
            &format!("\"locator\": {}", quote(&new_locator)),
            &format!("\"locator\": {}", quote(&old_locator)),
        )
        .replace(r#""original_name": "sunset.jpg""#, r#""original_name": "a.jpg""#);
    assert_eq!(put_back, old_text, "the rest of the file is byte for byte as it was");
}

#[cfg(unix)]
#[test]
fn nothing_is_tagged_missing_when_a_file_could_not_be_read() {
    use std::os::unix::fs::PermissionsExt;
    let sb = library();
    if !locks_hold(&sb) {
        return;
    }
    let inst = sb.open();
    fs::remove_file(sb.external().join("a.jpg")).unwrap();
    put(&sb, "locked.jpg", &photo(90));
    let locked = sb.external().join("locked.jpg");
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
    let report = inst.scan("shared", ScanOptions::default());
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o644)).unwrap();
    let report = report.unwrap();
    assert_eq!(report.failed.len(), 1, "{report:?}");
    assert!(report.missing_not_checked, "{report:?}");
    assert_eq!(report.missing, 0, "{report:?}");
    assert!(tagged(&inst).is_empty());
}

/// Exchange the names of `a.jpg` and `2019/trip/b.jpg`.
fn swap_a_and_b(sb: &Sandbox) {
    let tmp = sb.external().join("tmp.bin");
    fs::rename(sb.external().join("a.jpg"), &tmp).unwrap();
    fs::rename(sb.external().join("2019/trip/b.jpg"), sb.external().join("a.jpg")).unwrap();
    fs::rename(&tmp, sb.external().join("2019/trip/b.jpg")).unwrap();
}

fn set_modified(path: &std::path::Path, seconds_after_2020: u64) {
    let time = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_577_836_800 + seconds_after_2020);
    let file = fs::File::options().write(true).open(path).unwrap();
    file.set_modified(time).unwrap();
}

#[test]
fn two_files_that_swap_names_swap_their_places_and_are_neither_tagged_nor_new() {
    let sb = library();
    let inst = sb.open();
    let (a, b) = (asset_named(&sb, "a.jpg"), asset_named(&sb, "b.jpg"));
    // The two happen to have the same size, and a rename keeps a file's
    // time: what tells them apart afterwards is that their times differ.
    set_modified(&sb.external().join("a.jpg"), 1);
    set_modified(&sb.external().join("2019/trip/b.jpg"), 2);
    scan(&inst);
    swap_a_and_b(&sb);
    let report = scan(&inst);
    assert_eq!((report.moved, report.missing, report.assets), (2, 0, 0), "{report:?}");
    assert!(locator_of(&sb, &a).ends_with("2019/trip/b.jpg"));
    assert!(locator_of(&sb, &b).ends_with(":a.jpg"));
    assert_eq!(asset_named(&sb, "a.jpg"), b);
    assert!(tagged(&inst).is_empty());
}

/// The limit of trusting size and time: two files of the same size and the
/// same modification time that exchange names look exactly as before. (Found
/// on Linux, where files written within a few milliseconds share a time.)
/// Reading everything again is what finds it.
#[test]
fn a_swap_of_two_files_of_the_same_size_and_time_is_found_by_a_full_scan() {
    let sb = library();
    let inst = sb.open();
    let (a, b) = (asset_named(&sb, "a.jpg"), asset_named(&sb, "b.jpg"));
    set_modified(&sb.external().join("a.jpg"), 1);
    set_modified(&sb.external().join("2019/trip/b.jpg"), 1);
    scan(&inst);
    swap_a_and_b(&sb);
    let unseen = scan(&inst);
    assert_eq!((unseen.hashed, unseen.moved, unseen.missing), (0, 0, 0), "{unseen:?}");
    let full = inst
        .scan(
            "shared",
            ScanOptions {
                full: true,
                accept_empty: false,
                from_page: false,
            },
        )
        .unwrap();
    assert_eq!((full.moved, full.missing, full.assets), (2, 0, 0), "{full:?}");
    assert!(locator_of(&sb, &a).ends_with("2019/trip/b.jpg"));
    assert!(locator_of(&sb, &b).ends_with(":a.jpg"));
    assert!(tagged(&inst).is_empty());
    let settled = scan(&inst);
    assert_eq!((settled.hashed, settled.moved), (0, 0), "{settled:?}");
}

#[test]
fn a_file_moved_while_another_one_takes_its_place_is_followed_and_the_other_is_new() {
    let sb = library();
    let inst = sb.open();
    let a = asset_named(&sb, "a.jpg");
    fs::create_dir_all(sb.external().join("best")).unwrap();
    fs::rename(sb.external().join("a.jpg"), sb.external().join("best/a.jpg")).unwrap();
    put(&sb, "a.jpg", &photo(91));
    let report = scan(&inst);
    assert_eq!((report.moved, report.assets, report.missing), (1, 1, 0), "{report:?}");
    assert!(locator_of(&sb, &a).ends_with("best/a.jpg"));
    assert_eq!(assets(&inst), 5);
    assert!(tagged(&inst).is_empty());
    let again = scan(&inst);
    assert_eq!(
        (again.moved, again.assets, again.missing, again.found),
        (0, 0, 0, 0),
        "{again:?}"
    );
}

#[test]
fn a_purged_asset_whose_file_reappears_stays_purged_and_untagged() {
    let sb = library();
    let inst = sb.open();
    let a = asset_named(&sb, "a.jpg");
    fs::remove_file(sb.external().join("a.jpg")).unwrap();
    scan(&inst);
    assert_eq!(tagged(&inst), std::slice::from_ref(&a));
    inst.submit(
        "shared",
        Op::AssetPurge {
            asset: a,
            content_hashes: Vec::new(),
        },
        None,
        "test",
    )
    .unwrap();
    put(&sb, "a.jpg", &photo(1));
    let report = scan(&inst);
    assert_eq!((report.assets, report.missing, report.found), (0, 0, 0), "{report:?}");
    assert_eq!(report.skipped.len(), 1, "{report:?}");
    assert!(tagged(&inst).is_empty());
    assert_eq!(assets(&inst), 3);
}

#[test]
fn a_tag_taken_off_by_hand_while_the_file_is_still_gone_is_put_back_by_the_next_scan() {
    let sb = library();
    let inst = sb.open();
    let a = asset_named(&sb, "a.jpg");
    fs::remove_file(sb.external().join("a.jpg")).unwrap();
    scan(&inst);
    inst.submit(
        "shared",
        Op::TagRemove {
            assets: vec![a.clone()],
            tag: TAG.into(),
        },
        None,
        "person",
    )
    .unwrap();
    assert!(tagged(&inst).is_empty());
    let report = scan(&inst);
    assert_eq!((report.missing, report.found), (1, 0), "{report:?}");
    assert_eq!(tagged(&inst), [a]);
}

#[test]
fn the_rebuilt_index_equals_the_live_one_after_moves_and_losses() {
    let sb = library();
    let mut inst = sb.open();
    fs::rename(sb.external().join("2019/trip"), sb.external().join("trip")).unwrap();
    fs::remove_file(sb.external().join("a.jpg")).unwrap();
    // Another length than before: an edit that kept size and time would not be seen.
    put(&sb, "2019/clip.mov", &long_video(22));
    put(&sb, "new.jpg", &photo(40));
    let report = scan(&inst);
    assert_eq!(
        (report.moved, report.missing, report.assets),
        (2, 2, 2),
        "two moved, one deleted and one edited, two new: {report:?}"
    );
    let dump = inst.dump().unwrap();
    inst.rebuild_index().unwrap();
    assert_eq!(inst.dump().unwrap(), dump);
    let after = scan(&inst);
    assert_eq!(
        (after.moved, after.missing, after.found, after.assets),
        (0, 0, 0, 0),
        "{after:?}"
    );
    assert_eq!(inst.dump().unwrap(), dump);
}

#[test]
fn every_rescan_leaves_the_folder_exactly_as_it_was() {
    let sb = library();
    let inst = sb.open();
    let check = |what: &str| {
        let before = folder_snapshot(&sb.external());
        scan(&inst);
        assert_eq!(folder_snapshot(&sb.external()), before, "after {what}");
    };
    fs::rename(sb.external().join("2019/trip"), sb.external().join("trip")).unwrap();
    check("a move");
    fs::remove_file(sb.external().join("a.jpg")).unwrap();
    check("a loss");
    put(&sb, "a.jpg", &photo(1));
    check("a return");
    put(&sb, "trip/b.jpg", &photo(55));
    check("an edit");
    put(&sb, ".hidden/x.jpg", &photo(60));
    check("a dot-folder");
}

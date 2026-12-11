//! Deleting in an external library only hides: a purge forgets the asset
//! and leaves the user's file alone. And the index of such a library comes
//! back from `meta/` with the folder gone.

use crate::common;
use common::*;
use fotela_core::{Instance, ScanOptions, ScanReport, ThumbSize, Viewer};
use fotela_media::testkit::{JpegSpec, photo_jpeg};
use fotela_protocol::Op;
use std::fs;

const SHARED: &str = "meta/shared/assets";
const ACTOR: &str = "test";

fn put(sb: &Sandbox, rel: &str, bytes: &[u8]) {
    let path = sb.external().join(rel);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, bytes).unwrap();
}

/// Three photos, the last of which decodes, scanned.
fn library() -> Sandbox {
    let sb = Sandbox::with_external();
    put(&sb, "a.jpg", &photo(1));
    put(&sb, "2019/b.jpg", &photo(2));
    let real = photo_jpeg(
        &JpegSpec {
            date_time_original: Some("2021:03:01 10:00:00"),
            ..Default::default()
        },
        400,
        200,
    );
    put(&sb, "2019/c.jpg", &real);
    let report = scan(&sb.open());
    assert_eq!(report.assets, 3, "{report:?}");
    sb
}

fn scan(inst: &Instance) -> ScanReport {
    inst.scan("shared", ScanOptions::default()).unwrap()
}

/// The id of the asset whose file was found under this name.
fn asset_named(sb: &Sandbox, name: &str) -> String {
    for rel in list(&sb.data().join(SHARED)) {
        let text = fs::read_to_string(sb.data().join(SHARED).join(rel)).unwrap();
        let v: serde_json::Value = serde_json::from_str(&text).unwrap();
        if v["blobs"][0]["original_name"] == name {
            return v["asset_id"].as_str().unwrap().to_owned();
        }
    }
    panic!("no asset for {name}");
}

fn purge(inst: &Instance, asset: &str) {
    let op = Op::AssetPurge {
        asset: asset.to_owned(),
        content_hashes: Vec::new(),
    };
    inst.submit("shared", op, None, ACTOR).unwrap();
}

fn sidecar_count(sb: &Sandbox) -> usize {
    list(&sb.data().join(SHARED)).len()
}

#[test]
fn purging_an_external_asset_removes_its_sidecar_and_leaves_its_file() {
    let sb = library();
    let before = folder_snapshot(&sb.external());
    let id = asset_named(&sb, "a.jpg");
    let inst = sb.open();
    purge(&inst, &id);
    assert_eq!(sidecar_count(&sb), 2, "the record of it is gone");
    assert_eq!(folder_snapshot(&sb.external()), before, "the file is not");
    let dump = inst.dump().unwrap();
    assert!(dump.contains("# purged (1)") && dump.contains("# asset (2)"), "{dump}");
    assert!(!dump.contains(&id));
}

#[test]
fn the_folder_is_exactly_as_it_was_after_trash_restore_and_purge() {
    let sb = library();
    let before = folder_snapshot(&sb.external());
    let (a, b) = (asset_named(&sb, "a.jpg"), asset_named(&sb, "b.jpg"));
    let inst = sb.open();
    let assets = vec![a.clone(), b.clone()];
    inst.submit("shared", Op::AssetTrash { assets: assets.clone() }, None, ACTOR)
        .unwrap();
    inst.submit("shared", Op::AssetRestore { assets: vec![b] }, None, ACTOR)
        .unwrap();
    purge(&inst, &a);
    let viewer = Viewer::beside(&inst).unwrap();
    assert_eq!(viewer.timeline("shared", false, None, 50).unwrap().items.len(), 2);
    assert_eq!(folder_snapshot(&sb.external()), before);
}

#[test]
fn a_purged_file_is_not_indexed_again_by_the_next_scan() {
    let sb = library();
    let id = asset_named(&sb, "a.jpg");
    let inst = sb.open();
    purge(&inst, &id);
    let dump = inst.dump().unwrap();
    for options in [
        ScanOptions::default(),
        ScanOptions {
            full: true,
            accept_empty: false,
            from_page: false,
        },
    ] {
        let again = inst.scan("shared", options).unwrap();
        assert_eq!((again.assets, again.missing, again.duplicates), (0, 0, 2), "{again:?}");
        let skipped: Vec<(&str, &str)> = again.skipped.iter().map(|s| (s.path.as_str(), s.reason.as_str())).collect();
        assert_eq!(skipped.len(), 1, "{skipped:?}");
        assert!(
            skipped[0].0.ends_with("a.jpg") && skipped[0].1 == "this content was purged",
            "{skipped:?}"
        );
        assert_eq!(inst.dump().unwrap(), dump);
    }
    assert_eq!(sidecar_count(&sb), 2);
    assert!(sb.external().join("a.jpg").is_file());
}

#[test]
fn a_purge_recorded_but_not_finished_is_finished_at_start_without_touching_the_file() {
    let sb = library();
    let before = folder_snapshot(&sb.external());
    let id = asset_named(&sb, "a.jpg");
    let db = sb.data().join("db/index.db");
    let key = sb.data().join(SHARED).join(format!("by-id/{id}.json"));
    let (index_before, sidecar_before) = {
        drop(sb.open()); // checkpoint the write-ahead log into the main file
        (fs::read(&db).unwrap(), fs::read(&key).unwrap())
    };
    purge(&sb.open(), &id);
    assert!(!key.exists());
    // As if the process had died right after the record reached the
    // journal: the sidecar is still there and the index knows nothing.
    fs::write(&key, sidecar_before).unwrap();
    for suffix in ["-wal", "-shm"] {
        let _ = fs::remove_file(format!("{}{suffix}", db.display()));
    }
    fs::write(&db, index_before).unwrap();

    let inst = sb.open();
    assert!(
        inst.recovery_notes().iter().any(|n| n.contains("journal record")),
        "{:?}",
        inst.recovery_notes()
    );
    assert!(!key.exists(), "the purge was finished");
    assert_eq!(sidecar_count(&sb), 2);
    assert_eq!(folder_snapshot(&sb.external()), before, "and the file was left alone");
    let dump = inst.dump().unwrap();
    assert!(dump.contains("# purged (1)") && dump.contains("# asset (2)"), "{dump}");
}

#[test]
fn rebuild_restores_an_external_library_with_its_folder_gone() {
    let sb = library();
    let mut inst = sb.open();
    let viewer = Viewer::beside(&inst).unwrap();
    let c = asset_named(&sb, "c.jpg");
    // One thumbnail is made while the folder is there.
    assert!(viewer.thumbnail(&c, ThumbSize::Tile).unwrap().is_some());
    drop(viewer);
    let dump = inst.dump().unwrap();
    let meta = list(&sb.data().join("meta"));

    fs::rename(sb.external(), sb.dir.path().join("unmounted")).unwrap();
    inst.rebuild_index().unwrap();
    assert_eq!(inst.dump().unwrap(), dump);
    assert_eq!(list(&sb.data().join("meta")), meta);
    drop(inst);
    // A fresh start without the folder, and without the index.
    fs::remove_file(sb.data().join("db/index.db")).unwrap();
    let inst = sb.open();
    assert_eq!(inst.dump().unwrap(), dump);

    let viewer = Viewer::beside(&inst).unwrap();
    assert_eq!(viewer.timeline("shared", false, None, 50).unwrap().items.len(), 3);
    assert!(
        viewer.thumbnail(&c, ThumbSize::Tile).unwrap().is_some(),
        "the cached thumbnail is still shown"
    );
    assert!(
        viewer.thumbnail(&c, ThumbSize::Preview).unwrap().is_none(),
        "one that was never made is absent, not an error"
    );
    assert!(!sb.external().exists(), "nothing put the folder back");
}

#[test]
fn the_rebuilt_index_equals_the_live_one_after_a_purge() {
    let sb = library();
    let id = asset_named(&sb, "b.jpg");
    let mut inst = sb.open();
    purge(&inst, &id);
    scan(&inst);
    let dump = inst.dump().unwrap();
    inst.rebuild_index().unwrap();
    assert_eq!(inst.dump().unwrap(), dump);
    let after = scan(&inst);
    assert_eq!((after.assets, after.skipped.len()), (0, 1), "{after:?}");
    assert_eq!(inst.dump().unwrap(), dump);
}

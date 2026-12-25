//! Positions in the changes feed (design doc §31): which ones an index can
//! still be asked to continue from after it was closed, rebuilt or replaced.

use crate::common;
use common::*;
use fotela_core::{Instance, MergePair};
use fotela_index::{Index, can_continue, changes_after, feed_head, newest_open};
use fotela_protocol::{LibraryId, Op};
use serde_json::json;
use std::path::PathBuf;

fn db(sb: &Sandbox) -> PathBuf {
    sb.data().join("db").join("index.db")
}

/// The index, read beside whoever has it open.
fn reader(sb: &Sandbox) -> Index {
    Index::open_read_only(&fotela_index::IndexFile::plain(db(sb)))
        .unwrap()
        .unwrap()
}

fn library(inst: &Instance, slug: &str) -> LibraryId {
    let status = inst.status().unwrap();
    let lib = status.libraries.iter().find(|l| l.slug == slug).unwrap();
    LibraryId::parse(&lib.library_id).unwrap()
}

fn family(inst: &Instance) -> LibraryId {
    library(inst, "family")
}

/// What a client would be given to continue from now.
fn position(sb: &Sandbox, inst: &Instance) -> (String, u64) {
    let (ix, lib) = (reader(sb), family(inst));
    (
        newest_open(ix.conn(), &lib).unwrap().expect("a writer has opened the index"),
        feed_head(ix.conn(), &lib).unwrap(),
    )
}

fn continuable(sb: &Sandbox, inst: &Instance, at: &(String, u64)) -> bool {
    can_continue(reader(sb).conn(), &family(inst), &at.0, at.1).unwrap()
}

fn rebuilt(inst: &Instance) -> bool {
    inst.recovery_notes().iter().any(|n| n.starts_with("rebuilding the index"))
}

fn favourite(inst: &Instance, asset: &str, value: bool) {
    let op = Op::parse("favorite.set", &json!({"assets": [asset], "value": value}))
        .unwrap()
        .unwrap();
    inst.submit("family", op, None, "user:test").unwrap();
}

fn with_photos(n: u32) -> Sandbox {
    let sb = Sandbox::new();
    for i in 1..=n {
        sb.write(&format!("{i}.jpg"), &photo(i));
    }
    sb.open().import("family", &sb.src()).unwrap();
    sb
}

#[test]
fn a_restart_keeps_positions() {
    let sb = with_photos(2);
    let asset = sb.asset_ids().remove(0);
    let inst = sb.open();
    let at = position(&sb, &inst);
    drop(inst);

    let inst = sb.open();
    assert!(!rebuilt(&inst));
    assert!(continuable(&sb, &inst, &at));
    favourite(&inst, &asset, true);
    drop(inst);
    let inst = sb.open();
    assert!(continuable(&sb, &inst, &at));
    let changes = changes_after(reader(&sb).conn(), &family(&inst), at.1, 100).unwrap();
    assert_eq!(changes.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(), [asset.as_str()]);
}

#[test]
fn a_new_library_has_a_position_at_once() {
    let sb = Sandbox::new();
    let mut inst = sb.open();
    let doc = inst.create_library("trips", None).unwrap();
    let ix = reader(&sb);
    let open = newest_open(ix.conn(), &doc.library_id).unwrap().expect("an open");
    assert!(can_continue(ix.conn(), &doc.library_id, &open, 0).unwrap());
}

#[test]
fn a_rebuild_refuses_old_positions() {
    let sb = with_photos(2);
    let mut inst = sb.open();
    let at = position(&sb, &inst);
    assert!(continuable(&sb, &inst, &at));
    inst.rebuild_index().unwrap();
    assert!(!continuable(&sb, &inst, &at), "in the same open");
    let after = position(&sb, &inst);
    assert!(continuable(&sb, &inst, &after));
    drop(inst);

    std::fs::remove_file(db(&sb)).unwrap();
    let inst = sb.open();
    assert!(rebuilt(&inst));
    assert!(!continuable(&sb, &inst, &after), "and when the next open rebuilds");
    assert!(continuable(&sb, &inst, &position(&sb, &inst)));
}

#[test]
fn a_merge_refuses_old_positions() {
    let sb = Sandbox::new();
    sb.write("a/picture.jpg", &photo(1));
    sb.write("b/clip.mov", &live_video(1));
    let mut inst = sb.open();
    inst.import("family", &sb.src()).unwrap();
    let at = position(&sb, &inst);
    let (pictures, videos) = sb.merge_candidates();
    let pair = MergePair {
        kept: pictures[0].clone(),
        absorbed: videos[0].clone(),
    };
    inst.merge("family", &[pair], true).unwrap();
    assert!(!continuable(&sb, &inst, &at));
}

#[test]
fn an_index_put_back_from_an_older_copy_refuses_newer_positions() {
    let sb = with_photos(1);
    let asset = sb.asset_ids().remove(0);
    let inst = sb.open();
    let old = position(&sb, &inst);
    drop(inst);
    let copy = std::fs::read(db(&sb)).unwrap();

    // Made after the copy: one in the open that follows it, one in the next.
    let inst = sb.open();
    favourite(&inst, &asset, true);
    let newer = position(&sb, &inst);
    drop(inst);

    // The index file alone: the epoch files still agree, so the next open
    // takes it for the current one and replays the journal.
    std::fs::write(db(&sb), &copy).unwrap();
    for side in ["index.db-wal", "index.db-shm"] {
        let _ = std::fs::remove_file(sb.data().join("db").join(side));
    }
    let inst = sb.open();
    assert!(!rebuilt(&inst), "{:?}", inst.recovery_notes());
    assert!(inst.recovery_notes().iter().any(|n| n.contains("applied 1 journal records")));
    for _ in 0..5 {
        favourite(&inst, &asset, false);
    }
    assert!(position(&sb, &inst).1 > newer.1, "the numbers have passed the position");
    assert!(!continuable(&sb, &inst, &newer));
    assert!(continuable(&sb, &inst, &old), "from before the copy nothing is missed");
}

#[test]
fn an_open_whose_last_stamps_were_lost_refuses_them() {
    let sb = with_photos(1);
    let asset = sb.asset_ids().remove(0);
    let inst = sb.open();
    let copy_at = position(&sb, &inst);
    // The same open goes on after the copy.
    let copy = {
        reader(&sb)
            .conn()
            .execute("VACUUM INTO ?1", [sb.dir.path().join("copy.db").to_str().unwrap()])
            .unwrap();
        std::fs::read(sb.dir.path().join("copy.db")).unwrap()
    };
    favourite(&inst, &asset, true);
    let lost = position(&sb, &inst);
    assert_eq!(lost.0, copy_at.0, "one open");
    drop(inst);
    std::fs::write(db(&sb), &copy).unwrap();
    for side in ["index.db-wal", "index.db-shm"] {
        let _ = std::fs::remove_file(sb.data().join("db").join(side));
    }
    let inst = sb.open();
    assert!(!rebuilt(&inst), "{:?}", inst.recovery_notes());
    assert!(!continuable(&sb, &inst, &lost));
    assert!(continuable(&sb, &inst, &copy_at));
}

#[test]
fn a_reader_opens_no_feed() {
    let sb = with_photos(1);
    let opens = |sb: &Sandbox| -> i64 {
        reader(sb)
            .conn()
            .query_row("SELECT count(*) FROM feed_open", [], |r| r.get(0))
            .unwrap()
    };
    let before = opens(&sb);
    drop(sb.open_read_only());
    assert_eq!(opens(&sb), before);
    drop(sb.open());
    assert_eq!(opens(&sb), before + 1);
}

#[test]
fn a_position_of_one_library_means_nothing_in_another() {
    let sb = with_photos(3);
    let mut inst = sb.open();
    let at = position(&sb, &inst);
    let other = inst.create_library("trips", None).unwrap().library_id;
    drop(inst);
    let inst = sb.open();
    inst.import("trips", &sb.src()).unwrap();
    let ix = reader(&sb);
    let ours = newest_open(ix.conn(), &family(&inst)).unwrap().unwrap();
    for open in [&at.0, &ours] {
        assert!(!can_continue(ix.conn(), &other, open, 0).unwrap());
    }
}

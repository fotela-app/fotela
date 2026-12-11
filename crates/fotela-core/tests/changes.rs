//! `Viewer::changes` (design doc §31): what changed after a position, as it is now.

use crate::common;
use common::*;
use fotela_core::{Changes, ChangesPage, Error, Instance, MergePair, Viewer, feed_view};
use fotela_protocol::Op;
use serde_json::{Value, json};
use std::collections::BTreeMap;

fn submit(inst: &Instance, slug: &str, name: &str, args: Value) {
    let op = Op::parse(name, &args).unwrap().unwrap();
    inst.submit(slug, op, None, "user:test").unwrap();
}

fn favourite(inst: &Instance, asset: &str, value: bool) {
    submit(inst, "family", "favorite.set", json!({"assets": [asset], "value": value}));
}

fn album(inst: &Instance, name: &str, args: Value) {
    submit(inst, "family", name, args);
}

fn purge(inst: &Instance, asset: &str) {
    let op = Op::AssetPurge {
        asset: asset.to_owned(),
        content_hashes: Vec::new(),
    };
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

fn page(answer: Changes) -> ChangesPage {
    match answer {
        Changes::Page(p) => p,
        Changes::StartOver => panic!("expected a page, was told to start over"),
    }
}

fn read(viewer: &Viewer, after: Option<&str>, limit: u32) -> ChangesPage {
    page(viewer.changes("family", after, limit, "v1").unwrap())
}

/// The entries as a client would see them, by id.
fn entries(p: &ChangesPage) -> BTreeMap<String, Value> {
    p.changes
        .iter()
        .map(|c| (c.id.clone(), serde_json::to_value(c).unwrap()))
        .collect()
}

/// What a client holds after applying `p`.
fn apply(state: &mut BTreeMap<String, Value>, p: &ChangesPage) {
    for (id, entry) in entries(p) {
        if entry.get("gone").is_some() {
            state.remove(&id);
        } else {
            state.insert(id, entry);
        }
    }
}

fn is_rejected(r: fotela_core::Result<Changes>) -> bool {
    matches!(r, Err(Error::Rejected(_)))
}

#[test]
fn a_first_read_lists_the_whole_library_and_skips_what_is_gone() {
    let sb = with_photos(4);
    let inst = sb.open();
    let all = sb.asset_ids();
    let (trashed, purged) = (all[0].clone(), all[1].clone());
    submit(&inst, "family", "asset.trash", json!({"assets": [trashed]}));
    album(&inst, "album.create", json!({"album_id": "A1", "title": "Beach"}));
    album(&inst, "album.add", json!({"album_id": "A1", "assets": [all[2]]}));
    album(&inst, "album.create", json!({"album_id": "A2", "title": "Gone"}));
    album(&inst, "album.delete", json!({"album_id": "A2"}));
    purge(&inst, &purged);
    // The sidecar of a purged asset is gone: what is left on disk is what is there.
    let remaining = sb.asset_ids();
    assert_eq!(remaining.len(), 3);

    let viewer = Viewer::beside(&inst).unwrap();
    let p = read(&viewer, None, 500);
    assert!(!p.more);
    let got = entries(&p);
    let mut expected: Vec<String> = remaining.clone();
    expected.push("A1".to_owned());
    expected.sort();
    assert_eq!(got.keys().cloned().collect::<Vec<_>>(), expected);
    assert!(got.values().all(|e| e.get("gone").is_none()));
    assert_eq!(got["A1"]["album"], json!({"id": "A1", "title": "Beach"}));
    assert_eq!(got["A1"]["kind"], "album");
    assert_eq!(got[&trashed]["kind"], "asset");
    assert_eq!(got[&trashed]["asset"]["id"], trashed.as_str());
    assert!(got[&trashed]["asset"]["trashed_at"].is_string(), "trashed ones are listed");
    assert!(!got.contains_key(&purged));
}

#[test]
fn what_changed_after_a_position_is_listed_as_it_is_now() {
    let sb = with_photos(3);
    let inst = sb.open();
    let before = sb.asset_ids();
    let (a, b, c) = (before[0].clone(), before[1].clone(), before[2].clone());
    album(&inst, "album.create", json!({"album_id": "A1", "title": "One"}));
    album(&inst, "album.add", json!({"album_id": "A1", "assets": [a]}));
    album(&inst, "album.create", json!({"album_id": "A2", "title": "Two"}));
    album(&inst, "album.add", json!({"album_id": "A2", "assets": [b]}));
    let viewer = Viewer::beside(&inst).unwrap();
    let start = read(&viewer, None, 500);

    sb.write("new.jpg", &photo(10));
    inst.import("family", &sb.src()).unwrap();
    let new: Vec<String> = sb.asset_ids().into_iter().filter(|id| !before.contains(id)).collect();
    assert_eq!(new.len(), 1);
    favourite(&inst, &a, true);
    album(&inst, "album.rename", json!({"album_id": "A1", "title": "Uno"}));
    purge(&inst, &c);
    album(&inst, "album.delete", json!({"album_id": "A2"}));

    let p = read(&viewer, Some(&start.position), 500);
    assert!(!p.more);
    let got = entries(&p);
    let mut ids: Vec<&str> = got.keys().map(String::as_str).collect();
    ids.sort();
    let mut expected = vec![a.as_str(), b.as_str(), c.as_str(), new[0].as_str(), "A1", "A2"];
    expected.sort();
    assert_eq!(ids, expected);
    assert_eq!(got[&new[0]]["asset"]["id"], new[0].as_str());
    assert_eq!(got[&a]["asset"]["favorite"], true);
    assert_eq!(got["A1"]["album"]["title"], "Uno");
    assert_eq!(got[&c], json!({"kind": "asset", "id": c, "gone": true}));
    assert_eq!(got["A2"], json!({"kind": "album", "id": "A2", "gone": true}));
    assert_eq!(
        got[&b]["asset"]["albums"],
        json!([]),
        "a member of the deleted album is listed"
    );
    assert!(got[&b].get("gone").is_none());
}

#[test]
fn nothing_new_is_an_empty_page_with_the_same_position() {
    let sb = with_photos(2);
    let inst = sb.open();
    let viewer = Viewer::beside(&inst).unwrap();
    let first = read(&viewer, None, 500);
    assert_eq!(first.changes.len(), 2);
    let again = read(&viewer, Some(&first.position), 500);
    assert!(again.changes.is_empty());
    assert!(!again.more);
    assert_eq!(again.position, first.position);
}

#[test]
fn pages_join_without_a_gap_while_things_change() {
    let sb = with_photos(5);
    let inst = sb.open();
    let viewer = Viewer::beside(&inst).unwrap();
    let mut state = BTreeMap::new();

    let first = read(&viewer, None, 2);
    assert!(first.more);
    assert_eq!(first.changes.len(), 2);
    apply(&mut state, &first);
    let sent: Vec<String> = first.changes.iter().map(|c| c.id.clone()).collect();
    let unsent: Vec<String> = sb.asset_ids().into_iter().filter(|id| !sent.contains(id)).collect();
    assert_eq!(unsent.len(), 3);
    // One already sent and one not yet sent change between the pages.
    favourite(&inst, &sent[0], true);
    favourite(&inst, &unsent[0], true);

    let mut position = first.position;
    let mut pages = 0;
    loop {
        let p = read(&viewer, Some(&position), 2);
        apply(&mut state, &p);
        position = p.position.clone();
        pages += 1;
        if pages == 1 {
            favourite(&inst, &sent[1], true);
            favourite(&inst, &unsent[2], true);
        }
        if !p.more {
            break;
        }
        assert!(pages < 20);
    }
    let mut full = BTreeMap::new();
    apply(&mut full, &read(&viewer, None, 500));
    assert_eq!(state, full);
    assert_eq!(full.len(), 5);
    for id in [&sent[0], &sent[1], &unsent[0], &unsent[2]] {
        assert_eq!(full[id]["asset"]["favorite"], true);
    }
}

#[test]
fn a_position_survives_a_reopen_and_not_a_rebuild() {
    let sb = with_photos(2);
    let inst = sb.open();
    let asset = sb.asset_ids().remove(0);
    let first = read(&Viewer::beside(&inst).unwrap(), None, 500);
    drop(inst);

    let inst = sb.open();
    favourite(&inst, &asset, true);
    let viewer = Viewer::beside(&inst).unwrap();
    let p = read(&viewer, Some(&first.position), 500);
    assert_eq!(p.changes.len(), 1);
    assert_eq!(p.changes[0].id, asset);
    drop(viewer);
    drop(inst);

    let mut inst = sb.open();
    let p2 = read(&Viewer::beside(&inst).unwrap(), Some(&first.position), 500);
    assert_eq!(p2.changes.len(), 1, "after a second reopen");
    inst.rebuild_index().unwrap();
    let viewer = Viewer::beside(&inst).unwrap();
    for old in [&first.position, &p.position, &p2.position] {
        assert_eq!(viewer.changes("family", Some(old), 500, "v1").unwrap(), Changes::StartOver);
    }
    let fresh = read(&viewer, None, 500);
    assert_eq!(read(&viewer, Some(&fresh.position), 500).changes.len(), 0);
}

#[test]
fn a_position_of_another_view_is_refused() {
    let sb = with_photos(1);
    let inst = sb.open();
    let viewer = Viewer::beside(&inst).unwrap();
    let p = read(&viewer, None, 500);
    assert!(p.position.ends_with(".v1"));
    assert_eq!(
        viewer.changes("family", Some(&p.position), 500, "v2").unwrap(),
        Changes::StartOver
    );
    assert!(matches!(
        viewer.changes("family", Some(&p.position), 500, "v1").unwrap(),
        Changes::Page(_)
    ));
    let view = feed_view();
    assert!(view.starts_with('t') && view.bytes().all(|b| b.is_ascii_alphanumeric()));
    let own = page(viewer.changes("family", None, 500, &view).unwrap());
    assert!(own.position.ends_with(&format!(".{view}")));
}

#[test]
fn text_that_is_not_a_position_is_rejected() {
    let sb = with_photos(1);
    let inst = sb.open();
    let viewer = Viewer::beside(&inst).unwrap();
    for bad in [
        "",
        "a",
        "a.b.c",
        "a.1",
        "a.-1.t",
        "a.+1.t",
        "a.99999999999999999999.t",
        "a.1.t.x",
        "a..t",
        ".1.t",
        "a.1.",
        "é.1.t",
        "a.1.é",
        "a.١.t",
        "a b.1.t",
    ] {
        assert!(is_rejected(viewer.changes("family", Some(bad), 10, "t")), "{bad:?}");
    }
    let long = "a".repeat(65);
    assert!(is_rejected(viewer.changes("family", Some(&format!("{long}.1.t")), 10, "t")));
    assert!(is_rejected(viewer.changes("nowhere", None, 10, "t")));
}

#[test]
fn a_position_of_one_library_is_refused_in_another() {
    let sb = with_photos(3);
    let mut inst = sb.open();
    inst.create_library("trips", None).unwrap();
    drop(inst);
    let inst = sb.open();
    inst.import("trips", &sb.src()).unwrap();
    let viewer = Viewer::beside(&inst).unwrap();
    let ours = page(viewer.changes("family", None, 500, "v1").unwrap());
    let theirs = page(viewer.changes("trips", None, 500, "v1").unwrap());
    assert_eq!(ours.changes.len(), 3);
    assert_eq!(theirs.changes.len(), 3);
    let open_of = |p: &ChangesPage| p.position.split('.').next().unwrap().to_owned();
    assert_ne!(open_of(&ours), open_of(&theirs));
    for (from, into) in [(&ours, "trips"), (&theirs, "family")] {
        let open = open_of(from);
        for rev in [0, 1, 2, 3, 4, 100, u64::MAX] {
            let after = format!("{open}.{rev}.v1");
            assert_eq!(
                viewer.changes(into, Some(&after), 500, "v1").unwrap(),
                Changes::StartOver,
                "{after}"
            );
        }
    }
}

#[test]
fn the_merged_away_id_is_never_listed_as_an_asset() {
    let sb = Sandbox::new();
    sb.write("a/picture.jpg", &photo(1));
    sb.write("b/clip.mov", &live_video(1));
    sb.write("c.jpg", &photo(2));
    let mut inst = sb.open();
    inst.import("family", &sb.src()).unwrap();
    let (pictures, videos) = sb.merge_candidates();
    let (kept, absorbed) = (pictures[0].clone(), videos[0].clone());
    let pair = MergePair {
        kept: kept.clone(),
        absorbed: absorbed.clone(),
    };
    inst.merge("family", &[pair], true).unwrap();

    let viewer = Viewer::beside(&inst).unwrap();
    let full = read(&viewer, None, 500);
    let got = entries(&full);
    assert_eq!(got.len(), 2);
    assert!(got.contains_key(&kept));
    assert!(!got.contains_key(&absorbed));
    assert_eq!(got[&kept]["asset"]["live_video"], true);

    // An operation on the old id lands on the kept asset; and from the very start of this
    // open the old id's stamp is only ever a gone entry.
    favourite(&inst, &absorbed, true);
    let p = read(&viewer, Some(&full.position), 500);
    let after = entries(&p);
    assert_eq!(after.keys().collect::<Vec<_>>(), [&kept]);
    assert_eq!(after[&kept]["asset"]["favorite"], true);
    let open = full.position.split('.').next().unwrap();
    let from_start = read(&viewer, Some(&format!("{open}.0.v1")), 500);
    for c in &from_start.changes {
        if c.id == absorbed {
            assert!(c.asset.is_none() && c.gone);
        }
    }
}

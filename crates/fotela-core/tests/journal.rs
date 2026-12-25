use crate::common;
use common::*;
use fotela_core::{GroupItem, Instance, VerifyOptions};
use fotela_media::testkit::{JpegSpec, photo_jpeg};
use fotela_protocol::Op;
use serde_json::json;
use std::fs;

const FULL: VerifyOptions = VerifyOptions { full: true };
const ACTOR: &str = "user:test";

fn op(name: &str, args: serde_json::Value) -> Op {
    Op::parse(name, &args).unwrap().unwrap()
}

/// A library with `n` dated photos; returns their asset ids.
fn library_with(sb: &Sandbox, n: u32) -> Vec<String> {
    for i in 0..n {
        sb.write(&format!("{i}.jpg"), &photo(i));
    }
    sb.open().import("family", &sb.src()).unwrap();
    sb.asset_ids()
}

fn journal_text(sb: &Sandbox) -> String {
    let dir = sb.data().join("meta/family/journal");
    list(&dir).iter().map(|f| fs::read_to_string(dir.join(f)).unwrap()).collect()
}

#[test]
fn operations_survive_losing_the_index() {
    let sb = Sandbox::new();
    let ids = library_with(&sb, 6);
    let inst = sb.open();
    let s = |o: Op| inst.submit("family", o, None, ACTOR).unwrap();
    s(op("tag.add", json!({"assets": [ids[0], ids[1], ids[2]], "tag": "Beach"})));
    s(op("tag.add", json!({"assets": [ids[3]], "tag": "beach"})));
    s(op("tag.remove", json!({"assets": [ids[1]], "tag": "BEACH"})));
    s(op("favorite.set", json!({"assets": [ids[0], ids[4]], "value": true})));
    s(op("favorite.set", json!({"assets": [ids[4]], "value": false})));
    s(op("album.create", json!({"album_id": "A1", "title": "Summer"})));
    s(op("album.add", json!({"album_id": "A1", "assets": [ids[0], ids[1], ids[5]]})));
    s(op("album.remove", json!({"album_id": "A1", "assets": [ids[1]]})));
    s(op("album.rename", json!({"album_id": "A1", "title": "Summer 2019"})));
    s(op("album.create", json!({"album_id": "A2", "title": "Gone"})));
    s(op("album.add", json!({"album_id": "A2", "assets": [ids[2]]})));
    s(op("album.delete", json!({"album_id": "A2"})));
    s(op(
        "field.set",
        json!({"asset": ids[0], "name": "title", "value": "First light"}),
    ));
    s(op(
        "field.set",
        json!({"asset": ids[1], "name": "captured", "value": {"local": "2001-01-01T00:00:00", "offset_min": -300}}),
    ));
    s(op(
        "field.set",
        json!({"asset": ids[2], "name": "gps", "value": {"lat": 1.5, "lon": -2.5}}),
    ));
    s(op("field.set", json!({"asset": ids[3], "name": "description", "value": "x"})));
    s(op("field.clear", json!({"asset": ids[3], "name": "description"})));
    s(op("asset.trash", json!({"assets": [ids[4], ids[5]]})));
    s(op("asset.restore", json!({"assets": [ids[5]]})));

    let dump = inst.dump().unwrap();
    // Spot-check that the dump says what the operations meant.
    assert!(
        dump.contains(&format!("[\"{}\",\"beach\",\"Beach\",2]", ids[0])),
        "first spelling of a tag is kept:\n{dump}"
    );
    assert!(dump.contains(&format!("[\"{}\",\"beach\",\"Beach\",2]", ids[3])));
    assert!(!dump.contains(&format!("[\"{}\",\"beach\"", ids[1])));
    // The album row: id, library, title, then whether it is shared, and when and by whom it last changed.
    assert!(dump.contains("[\"A1\",") && dump.contains("\"Summer 2019\",0,") && !dump.contains("\"A2\""));
    assert!(dump.contains("\"First light\""));
    assert!(
        dump.contains("\"2001-01-01T00:00:00\",-300,978325200000"),
        "user-corrected time drives sort_ts:\n{dump}"
    );
    assert!(dump.contains("# album_asset (2)"));
    assert!(inst.verify(None, FULL).unwrap().ok());
    drop(inst);

    // With 19 records and segments of 5, the journal was sealed three times.
    assert_eq!(list(&sb.data().join("meta/family/journal")).len(), 4);

    // Lose the index entirely; it comes back the same.
    fs::remove_file(sb.data().join("db/index.db")).unwrap();
    let inst = sb.open();
    assert!(inst.recovery_notes().iter().any(|n| n.contains("rebuilding the index")));
    assert_eq!(inst.dump().unwrap(), dump);
    drop(inst);

    // A damaged index file is treated the same way.
    fs::write(sb.data().join("db/index.db"), b"this is not a database").unwrap();
    for suffix in ["-wal", "-shm"] {
        let _ = fs::remove_file(sb.data().join(format!("db/index.db{suffix}")));
    }
    let mut inst = sb.open();
    assert_eq!(inst.dump().unwrap(), dump);
    // And an explicit rebuild is idempotent.
    inst.rebuild_index().unwrap();
    assert_eq!(inst.dump().unwrap(), dump);
    assert!(inst.verify(None, FULL).unwrap().ok());
}

#[test]
fn the_same_op_id_is_recorded_once() {
    let sb = Sandbox::new();
    let ids = library_with(&sb, 1);
    let inst = sb.open();
    let id = "01JDXM00000000000000000000";
    let tag = || op("tag.add", json!({"assets": [ids[0]], "tag": "x"}));
    let first = inst.submit("family", tag(), Some(id), ACTOR).unwrap();
    assert_eq!((first.seq, first.duplicate), (1, false));
    for _ in 0..2 {
        let again = inst.submit("family", tag(), Some(id), ACTOR).unwrap();
        assert_eq!((again.seq, again.duplicate), (1, true));
    }
    drop(inst);
    // Also across a restart, and across a rebuild.
    fs::remove_file(sb.data().join("db/index.db")).unwrap();
    let again = sb.open().submit("family", tag(), Some(id), ACTOR).unwrap();
    assert_eq!((again.seq, again.duplicate), (1, true));
    assert_eq!(journal_text(&sb).lines().count(), 2, "header plus one record");

    assert!(sb.open().submit("family", tag(), Some("not-a-ulid"), ACTOR).is_err());
}

#[test]
fn old_op_ids_are_forgotten_the_same_way_live_and_rebuilt() {
    let sb = Sandbox::new();
    let ids = library_with(&sb, 1);
    let inst = sb.open();
    // The test environment remembers 12 records.
    for n in 0..30 {
        inst.submit(
            "family",
            op("favorite.set", json!({"assets": [ids[0]], "value": n % 2 == 0})),
            None,
            ACTOR,
        )
        .unwrap();
    }
    let dump = inst.dump().unwrap();
    assert!(dump.contains("# applied_op (12)"), "{dump}");
    assert!(inst.verify(None, FULL).unwrap().ok());
}

#[test]
fn invalid_operations_are_refused_before_they_reach_the_journal() {
    let sb = Sandbox::new();
    let ids = library_with(&sb, 1);
    let inst = sb.open();
    let ghost = "01JDXK3M8Q4T7W2N5R9B6C0FHZ";
    for bad in [
        op("tag.add", json!({"assets": [ghost], "tag": "x"})),
        op("tag.add", json!({"assets": [ids[0]], "tag": "   "})),
        op("tag.add", json!({"assets": [], "tag": "x"})),
        op("album.add", json!({"album_id": "nope", "assets": [ids[0]]})),
        op("album.create", json!({"album_id": "bad id!", "title": "t"})),
        op("album.create", json!({"album_id": "A", "title": ""})),
        op("album.rename", json!({"album_id": "nope", "title": "t"})),
        op(
            "field.set",
            json!({"asset": ids[0], "name": "captured", "value": "yesterday"}),
        ),
        op(
            "field.set",
            json!({"asset": ids[0], "name": "gps", "value": {"lat": 91, "lon": 0}}),
        ),
        op("field.set", json!({"asset": ids[0], "name": "shoe_size", "value": 43})),
        op("field.set", json!({"asset": ids[0], "name": "rating", "value": 0})),
        op("field.set", json!({"asset": ids[0], "name": "rating", "value": 6})),
        op("field.set", json!({"asset": ids[0], "name": "rating", "value": 2.5})),
        op("field.set", json!({"asset": ids[0], "name": "rating", "value": "4"})),
        op("field.clear", json!({"asset": ids[0], "name": "shoe_size"})),
        op("asset.purge", json!({"asset": ghost})),
    ] {
        assert!(inst.submit("family", bad.clone(), None, ACTOR).is_err(), "{bad:?}");
    }
    inst.submit(
        "family",
        op("album.create", json!({"album_id": "A", "title": "t"})),
        None,
        ACTOR,
    )
    .unwrap();
    assert!(
        inst.submit(
            "family",
            op("album.create", json!({"album_id": "A", "title": "again"})),
            None,
            ACTOR
        )
        .is_err()
    );
    assert_eq!(
        journal_text(&sb).lines().count(),
        2,
        "only the one valid operation was written"
    );
    assert!(
        inst.submit("nope", op("asset.trash", json!({"assets": [ids[0]]})), None, ACTOR)
            .is_err()
    );
}

#[test]
fn purge_deletes_files_and_is_remembered() {
    let sb = Sandbox::new();
    sb.write("IMG_1.HEIC", &photo(1));
    sb.write("IMG_1.MOV", &live_video(1));
    sb.write("keep.jpg", &photo(2));
    sb.open().import("family", &sb.src()).unwrap();
    assert_eq!((sb.originals().len(), sb.sidecars().len()), (3, 2));
    let live = sb
        .sidecars()
        .iter()
        .position(|s| {
            fs::read_to_string(sb.data().join("meta/family/assets").join(s))
                .unwrap()
                .contains("live_video")
        })
        .unwrap();
    let ids = {
        let text = fs::read_to_string(sb.data().join("meta/family/assets").join(&sb.sidecars()[live])).unwrap();
        serde_json::from_str::<serde_json::Value>(&text).unwrap()["asset_id"]
            .as_str()
            .unwrap()
            .to_owned()
    };

    let inst = sb.open();
    inst.submit(
        "family",
        op("tag.add", json!({"assets": [ids], "tag": "Doomed"})),
        None,
        ACTOR,
    )
    .unwrap();
    inst.submit("family", op("asset.purge", json!({"asset": ids})), None, ACTOR)
        .unwrap();
    assert_eq!(
        (sb.originals().len(), sb.sidecars().len()),
        (1, 1),
        "both blobs and the sidecar are gone"
    );
    let journal = journal_text(&sb);
    assert_eq!(journal.matches("content_hashes").count(), 1);
    assert_eq!(journal.lines().last().unwrap().matches("\"content_hashes\":[\"").count(), 1);
    let dump = inst.dump().unwrap();
    assert!(
        dump.contains("# purged (2)") && dump.contains("# asset (1)") && dump.contains("# asset_tag (0)"),
        "{dump}"
    );
    assert!(inst.verify(None, FULL).unwrap().ok());
    drop(inst);

    // After a rebuild the purged asset is still gone and still remembered.
    fs::remove_file(sb.data().join("db/index.db")).unwrap();
    let inst = sb.open();
    assert_eq!(inst.dump().unwrap(), dump);

    // Operations that still name it are refused live...
    assert!(
        inst.submit("family", op("asset.trash", json!({"assets": [ids]})), None, ACTOR)
            .is_err()
    );
    drop(inst);

    // ...its content left lying around is not adopted back...
    let stray = sb.data().join("originals/family/2019/06/stray.jpg");
    fs::write(&stray, photo(1)).unwrap();
    let inst = sb.open();
    let adopt = inst.adopt_orphans(None).unwrap();
    assert!(
        adopt.adopted.is_empty() && adopt.left.len() == 1 && adopt.left[0].1.contains("purged"),
        "{adopt:?}"
    );
    fs::remove_file(&stray).unwrap();

    // ...but the user importing it again on purpose gets it back as a new asset.
    let again = inst.import("family", &sb.src()).unwrap();
    assert_eq!((again.assets, again.blobs, again.duplicates), (1, 2, 1));
    assert!(inst.verify(None, FULL).unwrap().ok());
}

#[test]
fn records_written_but_not_applied_are_replayed_at_start() {
    let sb = Sandbox::new();
    let ids = library_with(&sb, 2);
    let inst = sb.open();
    inst.submit(
        "family",
        op("favorite.set", json!({"assets": [ids[0]], "value": true})),
        None,
        ACTOR,
    )
    .unwrap();
    let expected = {
        // What the index should look like after one more operation.
        inst.submit(
            "family",
            op("tag.add", json!({"assets": [ids[1]], "tag": "late"})),
            None,
            ACTOR,
        )
        .unwrap();
        inst.dump().unwrap()
    };
    drop(inst);

    // Roll the index back to before that last operation by rebuilding it from
    // a journal that lacks the record, then put the record back: exactly the
    // state after a crash between "append" and "apply".
    let seg = sb.data().join("meta/family/journal/seg-000000000001.jsonl");
    let full = fs::read_to_string(&seg).unwrap();
    let without_last: String = full.lines().take(2).map(|l| format!("{l}\n")).collect();
    fs::write(&seg, &without_last).unwrap();
    fs::remove_file(sb.data().join("db/index.db")).unwrap();
    drop(sb.open());
    fs::write(&seg, &full).unwrap();

    let stale = sb.open_read_only().verify(None, VerifyOptions::default()).unwrap();
    assert!(
        stale.ok() && stale.warnings.iter().any(|w| w.kind == "index-behind"),
        "{stale:#?}"
    );
    let inst = sb.open();
    assert!(
        inst.recovery_notes().iter().any(|n| n.contains("applied 1 journal record")),
        "{:?}",
        inst.recovery_notes()
    );
    assert_eq!(inst.dump().unwrap(), expected);
    assert!(inst.verify(None, FULL).unwrap().ok());
}

#[test]
fn a_newer_journal_is_read_by_skipping_what_is_unknown() {
    let sb = Sandbox::new();
    let ids = library_with(&sb, 1);
    let inst = sb.open();
    inst.submit(
        "family",
        op("favorite.set", json!({"assets": [ids[0]], "value": true})),
        None,
        ACTOR,
    )
    .unwrap();
    drop(inst);
    let seg = sb.data().join("meta/family/journal/seg-000000000001.jsonl");
    let mut text = fs::read_to_string(&seg).unwrap();
    text.push_str("{\"v\":1,\"seq\":2,\"ts\":\"2030-01-01T00:00:00Z\",\"actor\":\"user:future\",\"op_id\":\"01JDXM00000000000000000009\",\"op\":\"person.name\",\"args\":{\"cluster\":7,\"name\":\"Ada\"},\"extra\":true}\n");
    text.push_str(&format!("{{\"v\":1,\"seq\":3,\"ts\":\"2030-01-01T00:00:01Z\",\"actor\":\"user:future\",\"op_id\":\"01JDXM0000000000000000000A\",\"op\":\"tag.add\",\"args\":{{\"assets\":[\"{}\"],\"tag\":\"kept\",\"colour\":\"red\"}}}}\n", ids[0]));
    fs::write(&seg, text).unwrap();

    let inst = sb.open();
    assert!(inst.recovery_notes().iter().any(|n| n.contains("applied 2 journal records")));
    let dump = inst.dump().unwrap();
    assert!(dump.contains("\"kept\""), "a known op with an unknown argument still applies");
    let report = inst.verify(None, FULL).unwrap();
    assert!(report.ok(), "{report:#?}");
    assert!(report.warnings.iter().any(|w| w.kind == "unknown-op"), "{report:#?}");
    // Writing continues after the foreign records.
    let next = inst
        .submit("family", op("asset.trash", json!({"assets": [ids[0]]})), None, ACTOR)
        .unwrap();
    assert_eq!(next.seq, 4);
}

#[test]
fn a_merge_stub_becomes_an_alias() {
    let sb = Sandbox::new();
    let ids = library_with(&sb, 1);
    let old = "01JDXK3M8Q4T7W2N5R9B6C0FHZ";
    let stub = format!(
        "{{\n  \"v\": 1,\n  \"asset_id\": \"{old}\",\n  \"merged_into\": \"{}\"\n}}\n",
        ids[0]
    );
    let dir = sb.data().join("meta/family/assets/2019/06");
    fs::write(dir.join("20190612-083100-00000000.mov.json"), stub).unwrap();

    let mut inst = sb.open();
    inst.rebuild_index().unwrap();
    // An operation recorded against the old id lands on the surviving asset.
    inst.submit(
        "family",
        op("favorite.set", json!({"assets": [old], "value": true})),
        None,
        ACTOR,
    )
    .unwrap();
    inst.submit(
        "family",
        op("tag.add", json!({"assets": [old], "tag": "merged"})),
        None,
        ACTOR,
    )
    .unwrap();
    let dump = inst.dump().unwrap();
    assert!(dump.contains("# asset_alias (1)") && dump.contains("# asset (1)"));
    assert!(dump.contains(&format!("[\"{}\",\"merged\",\"merged\",2]", ids[0])), "{dump}");
    let report = inst.verify(None, FULL).unwrap();
    assert!(report.ok(), "{report:#?}");
    inst.rebuild_index().unwrap();
    assert_eq!(inst.dump().unwrap(), dump);

    // Purging the survivor takes the stub with it.
    inst.submit("family", op("asset.purge", json!({"asset": old})), None, ACTOR)
        .unwrap();
    assert!(sb.sidecars().is_empty() && sb.originals().is_empty());
    assert!(inst.verify(None, FULL).unwrap().ok());
}

#[test]
fn replaying_a_purge_never_deletes_a_later_asset_at_the_same_place() {
    let sb = Sandbox::new();
    let first = library_with(&sb, 1).remove(0);
    let db = sb.data().join("db/index.db");
    let index_before_purge = {
        drop(sb.open()); // checkpoint the write-ahead log into the main file
        fs::read(&db).unwrap()
    };
    let inst = sb.open();
    inst.submit("family", op("asset.purge", json!({"asset": first})), None, ACTOR)
        .unwrap();
    assert!(sb.originals().is_empty());
    // The same file again: a new asset, at the very same path and sidecar key.
    inst.import("family", &sb.src()).unwrap();
    let second = sb.asset_ids().remove(0);
    assert_ne!(first, second);
    let (originals, sidecars) = (sb.originals(), sb.sidecars());
    drop(inst);

    // Now the index goes back in time, to before the purge. It still has a
    // row for the first asset, pointing at files that today belong to the
    // second one, and it has not applied the purge record.
    for suffix in ["-wal", "-shm"] {
        let _ = fs::remove_file(format!("{}{suffix}", db.display()));
    }
    fs::write(&db, index_before_purge).unwrap();

    let inst = sb.open();
    assert_eq!(sb.originals(), originals, "the second asset's original is untouched");
    assert_eq!(sb.sidecars(), sidecars);
    assert_eq!(sb.asset_ids(), std::slice::from_ref(&second));
    // The stale index is not silently accepted either: verify says so...
    let report = inst.verify(None, FULL).unwrap();
    assert!(report.errors.iter().any(|e| e.kind == "index-mismatch"), "{report:#?}");
    drop(inst);
    // ...and a rebuild puts everything right.
    let mut inst = sb.open();
    inst.rebuild_index().unwrap();
    let report = inst.verify(None, FULL).unwrap();
    assert!(report.ok(), "{report:#?}");
    assert!(inst.dump().unwrap().contains(&second));
}

fn item(o: Op, op_id: Option<&str>) -> GroupItem {
    GroupItem {
        op: o,
        op_id: op_id.map(str::to_owned),
        actor: ACTOR.into(),
    }
}

#[test]
fn a_group_is_one_append_and_its_records_are_what_single_submissions_would_write() {
    let ops = |ids: &[String]| -> Vec<Op> {
        (0..100)
            .map(|i| op("tag.add", json!({"assets": [ids[i % ids.len()]], "tag": format!("t{i}")})))
            .collect()
    };
    let grouped = Sandbox::new();
    let ids = library_with(&grouped, 3);
    let inst = grouped.open();
    let before = inst.journal_appends();
    let results = inst
        .submit_group("family", ops(&ids).into_iter().map(|o| item(o, None)).collect())
        .unwrap();
    // A segment holds 5 records in this test environment, and a group is
    // flushed once per segment it spans.
    assert_eq!(inst.journal_appends() - before, 20);
    let seqs: Vec<u64> = results.iter().map(|r| r.as_ref().unwrap().seq).collect();
    assert_eq!(seqs, (1..=100).collect::<Vec<u64>>());

    // The same operations one by one, in a library made the same way: the
    // same journal, byte for byte, and the same index.
    let single = Sandbox::new();
    let ids = library_with(&single, 3);
    let one = single.open();
    let before = one.journal_appends();
    for o in ops(&ids) {
        one.submit("family", o, None, ACTOR).unwrap();
    }
    assert_eq!(one.journal_appends() - before, 100);
    assert_eq!(journal_text(&grouped), journal_text(&single));
    assert_eq!(inst.dump().unwrap(), one.dump().unwrap());
    assert_eq!(
        list(&grouped.data().join("meta/family/journal")),
        list(&single.data().join("meta/family/journal"))
    );

    // With room in the segment, a hundred operations are one append.
    let roomy = Sandbox::new();
    let ids = library_with(&roomy, 3);
    let mut env = env(77);
    env.tuning.segment_max_records = 4096;
    let inst = fotela_core::Instance::open(&roomy.data(), env).unwrap();
    let before = inst.journal_appends();
    let items = ops(&ids).into_iter().map(|o| item(o, None)).collect();
    assert!(inst.submit_group("family", items).unwrap().iter().all(|r| r.is_ok()));
    assert_eq!(inst.journal_appends() - before, 1);
}

#[test]
fn the_same_op_id_twice_in_a_group_is_one_record() {
    let sb = Sandbox::new();
    let ids = library_with(&sb, 1);
    let inst = sb.open();
    let id = "01JDXM00000000000000000000";
    let tag = || op("tag.add", json!({"assets": [ids[0]], "tag": "x"}));
    let results = inst
        .submit_group("family", vec![item(tag(), Some(id)), item(tag(), Some(id))])
        .unwrap();
    let got: Vec<(u64, bool)> = results
        .iter()
        .map(|r| r.as_ref().map(|s| (s.seq, s.duplicate)).unwrap())
        .collect();
    assert_eq!(got, [(1, false), (1, true)]);
    assert_eq!(journal_text(&sb).lines().count(), 2, "header plus one record");
}

#[test]
fn an_item_of_a_group_sees_the_items_before_it() {
    let sb = Sandbox::new();
    let ids = library_with(&sb, 2);
    let inst = sb.open();
    let results = inst
        .submit_group(
            "family",
            vec![
                item(op("album.create", json!({"album_id": "A1", "title": "Summer"})), None),
                item(op("album.add", json!({"album_id": "A1", "assets": [ids[0]]})), None),
                // Purged, so the tag after it names an asset that is gone.
                item(op("asset.purge", json!({"asset": ids[1]})), None),
                item(op("tag.add", json!({"assets": [ids[1]], "tag": "late"})), None),
            ],
        )
        .unwrap();
    assert!(results[0].is_ok() && results[1].is_ok() && results[2].is_ok(), "{results:?}");
    assert!(results[3].as_ref().unwrap_err().contains("no asset"), "{results:?}");
    let live = inst.dump().unwrap();
    assert!(live.contains("Summer") && !live.contains("late"));
    drop(inst);
    let mut again = sb.open();
    again.rebuild_index().unwrap();
    assert_eq!(again.dump().unwrap(), live);
    assert!(again.verify(None, FULL).unwrap().ok());
}

#[test]
fn a_refused_item_takes_no_sequence_number_and_the_others_stand() {
    let sb = Sandbox::new();
    let ids = library_with(&sb, 1);
    let inst = sb.open();
    let ghost = "01JDXK3M8Q4T7W2N5R9B6C0FHZ";
    let tag = |asset: &str, t: &str| op("tag.add", json!({"assets": [asset], "tag": t}));
    let results = inst
        .submit_group(
            "family",
            vec![
                item(tag(&ids[0], "a"), None),
                item(tag(ghost, "b"), None),
                item(tag(&ids[0], "c"), Some("not-a-ulid")),
                item(tag(&ids[0], "d"), None),
            ],
        )
        .unwrap();
    assert_eq!(results[0].as_ref().unwrap().seq, 1);
    assert!(results[1].is_err() && results[2].is_err(), "{results:?}");
    assert_eq!(results[3].as_ref().unwrap().seq, 2);
    assert_eq!(journal_text(&sb).lines().count(), 3, "header plus two records");

    // Nothing accepted: nothing appended. An unknown library refuses the call.
    let before = inst.journal_appends();
    let none = inst.submit_group("family", vec![item(tag(ghost, "e"), None)]).unwrap();
    assert!(none[0].is_err());
    assert_eq!(inst.journal_appends(), before);
    assert!(matches!(
        inst.submit_group("nolib", vec![item(tag(&ids[0], "f"), None)]),
        Err(fotela_core::Error::Rejected(_))
    ));
}

#[test]
fn an_instance_can_be_handed_to_another_thread() {
    fn assert_send<T: Send>() {}
    assert_send::<fotela_core::Instance>();
}

#[test]
fn a_group_submitted_to_an_already_full_unsealed_segment_is_recorded_then_sealed() {
    let sb = Sandbox::new();
    let ids = library_with(&sb, 1);
    let mut roomy = env(78);
    roomy.tuning.segment_max_records = 4096;
    let inst = fotela_core::Instance::open(&sb.data(), roomy).unwrap();
    let tag = |t: &str| op("tag.add", json!({"assets": [ids[0]], "tag": t}));
    inst.submit("family", tag("a"), None, ACTOR).unwrap();
    drop(inst);
    // The same journal seen by a process whose segments hold one record.
    let mut tight = env(79);
    tight.tuning.segment_max_records = 1;
    let inst = fotela_core::Instance::open(&sb.data(), tight).unwrap();
    let results = inst
        .submit_group("family", vec![item(tag("b"), None), item(tag("c"), None)])
        .unwrap();
    let seqs: Vec<u64> = results.iter().map(|r| r.as_ref().unwrap().seq).collect();
    assert_eq!(seqs, [2, 3]);
    assert!(inst.verify(None, FULL).unwrap().ok());
}

/// Puts a folder where the original `rel` is, so that removing it fails
/// whoever runs the test; [`Blocked::unblock`] puts the original back.
struct Blocked {
    at: std::path::PathBuf,
    aside: std::path::PathBuf,
}

impl Blocked {
    fn new(sb: &Sandbox, rel: &str) -> Self {
        let at = sb.data().join("originals/family").join(rel);
        let aside = sb.dir.path().join("aside");
        fs::rename(&at, &aside).unwrap();
        fs::create_dir(&at).unwrap();
        fs::write(at.join("in the way"), b"x").unwrap();
        Self { at, aside }
    }
    fn unblock(&self) {
        fs::remove_dir_all(&self.at).unwrap();
        fs::rename(&self.aside, &self.at).unwrap();
    }
}

/// The asset of the first original, and that original's path.
fn first_asset(sb: &Sandbox) -> (String, String) {
    let sidecar = sb.sidecars().remove(0);
    let text = fs::read_to_string(sb.data().join("meta/family/assets").join(&sidecar)).unwrap();
    let id = serde_json::from_str::<serde_json::Value>(&text).unwrap()["asset_id"]
        .as_str()
        .unwrap()
        .to_owned();
    (id, sidecar.strip_suffix(".json").unwrap().to_owned())
}

#[test]
fn a_purge_whose_file_cannot_be_removed_is_recorded_and_the_instance_goes_on() {
    let sb = Sandbox::new();
    let ids = library_with(&sb, 2);
    let (gone, original) = first_asset(&sb);
    let other = ids.iter().find(|id| **id != gone).unwrap().clone();
    let blocked = Blocked::new(&sb, &original);
    let inst = sb.open();
    inst.submit("family", op("asset.purge", json!({"asset": gone})), None, ACTOR)
        .unwrap();
    inst.submit(
        "family",
        op("tag.add", json!({"assets": [other], "tag": "After"})),
        None,
        ACTOR,
    )
    .unwrap();
    assert_eq!(sb.asset_ids(), std::slice::from_ref(&other), "the sidecar went all the same");
    let dump = inst.dump().unwrap();
    assert!(!dump.contains(&gone) && dump.contains("# purged (1)"), "{dump}");
    drop(inst);

    let mut inst = sb.open();
    assert_eq!(inst.dump().unwrap(), dump, "it opens, and nothing came back");
    inst.rebuild_index().unwrap();
    assert_eq!(inst.dump().unwrap(), dump, "a rebuilt index is the same");
    drop(inst);

    // What is left can be removed again: verify sees it, and nobody adopts it.
    blocked.unblock();
    let inst = sb.open();
    let report = inst.verify(None, FULL).unwrap();
    assert_eq!(report.errors.len(), 1, "{report:#?}");
    assert_eq!(report.errors[0].kind, "orphan-original");
    let adopt = inst.adopt_orphans(None).unwrap();
    assert!(adopt.adopted.is_empty(), "{adopt:?}");
}

#[test]
fn what_is_left_of_a_purge_imported_again_survives_a_rebuild() {
    let sb = Sandbox::new();
    library_with(&sb, 2);
    let (gone, original) = first_asset(&sb);
    let blocked = Blocked::new(&sb, &original);
    let inst = sb.open();
    inst.submit("family", op("asset.purge", json!({"asset": gone})), None, ACTOR)
        .unwrap();
    blocked.unblock();
    inst.import("family", &sb.src()).unwrap();
    assert_eq!((sb.originals().len(), sb.sidecars().len()), (2, 2));
    assert!(!sb.asset_ids().contains(&gone), "a new asset, not the purged one");
    let dump = inst.dump().unwrap();
    drop(inst);
    let mut inst = sb.open();
    inst.rebuild_index().unwrap();
    assert_eq!(inst.dump().unwrap(), dump);
    assert_eq!((sb.originals().len(), sb.sidecars().len()), (2, 2));
    let report = inst.verify(None, FULL).unwrap();
    assert!(report.ok(), "{report:#?}");
}

#[test]
fn the_index_counts_how_often_a_content_was_purged_also_when_it_is_built_again() {
    let sb = Sandbox::new();
    library_with(&sb, 2);
    let mut inst = sb.open();
    let (first, original) = first_asset(&sb);
    let hash = blake3::hash(&fs::read(sb.data().join("originals/family").join(original)).unwrap()).to_hex();
    let times = |inst: &Instance| -> Option<u32> {
        let dump = inst.dump().unwrap();
        let purged = dump.split("# purged").nth(1).unwrap().split("# ").next().unwrap();
        let row = purged.lines().find(|l| l.contains(hash.as_str()))?;
        serde_json::from_str::<(String, String, u32)>(row)
            .ok()
            .map(|(_, _, times)| times)
    };
    assert_eq!(times(&inst), None);
    let mut asset = first;
    for n in 1..=2 {
        inst.submit("family", op("asset.purge", json!({"asset": asset})), None, ACTOR)
            .unwrap();
        assert_eq!(times(&inst), Some(n));
        let before = sb.asset_ids();
        inst.import("family", &sb.src()).unwrap();
        asset = sb.asset_ids().into_iter().find(|id| !before.contains(id)).unwrap();
        assert_eq!(times(&inst), Some(n), "an import does not count");
    }
    let dump = inst.dump().unwrap();
    inst.rebuild_index().unwrap();
    assert_eq!((times(&inst), inst.dump().unwrap()), (Some(2), dump));
}

#[test]
fn an_open_that_cannot_finish_a_purge_opens_and_puts_what_is_left_on_record() {
    let sb = Sandbox::new();
    library_with(&sb, 2);
    let (gone, original) = first_asset(&sb);
    let db = sb.data().join("db/index.db");
    drop(sb.open());
    let index_before = fs::read(&db).unwrap();
    // A purge that was recorded, whose files are all still there: what a
    // crash right after the append leaves.
    let sidecar = sb.data().join(format!("meta/family/assets/{original}.json"));
    let blob = sb.data().join("originals/family").join(&original);
    let kept = [
        (sidecar.clone(), fs::read(&sidecar).unwrap()),
        (blob.clone(), fs::read(&blob).unwrap()),
    ];
    let inst = sb.open();
    inst.submit("family", op("asset.purge", json!({"asset": gone})), None, ACTOR)
        .unwrap();
    drop(inst);
    for (path, bytes) in kept {
        fs::write(path, bytes).unwrap();
    }
    for suffix in ["-wal", "-shm"] {
        let _ = fs::remove_file(format!("{}{suffix}", db.display()));
    }
    fs::write(&db, index_before).unwrap();
    let _blocked = Blocked::new(&sb, &original);

    let inst = sb.open();
    assert!(!sb.asset_ids().contains(&gone));
    let notes = inst.recovery_notes().join("\n");
    assert!(notes.contains("could not be removed"), "{notes}");
    let runs = list(&sb.data().join("meta/family/trash"));
    assert_eq!(runs.len(), 1);
    let run = fs::read(sb.data().join("meta/family/trash").join(&runs[0])).unwrap();
    let run = fotela_protocol::TrashRun::parse(&run).unwrap();
    let left = run.outcome.unwrap().leftovers;
    assert_eq!((left.len(), left[0].asset_id.as_str()), (1, gone.as_str()));
    drop(inst);
    let inst = sb.open();
    assert!(inst.recovery_notes().is_empty(), "said once");
    assert_eq!(list(&sb.data().join("meta/family/trash")), runs);
}

#[test]
fn a_purge_removes_the_thumbnails_of_every_size_and_only_its_own() {
    use fotela_core::{ThumbSize, Viewer};
    let sb = Sandbox::new();
    for n in 0..2 {
        let payload = format!("picture {n}");
        let spec = JpegSpec {
            payload: payload.as_bytes(),
            ..Default::default()
        };
        sb.write(&format!("{n}.jpg"), &photo_jpeg(&spec, 64, 48));
    }
    sb.open().import("family", &sb.src()).unwrap();
    let ids = sb.asset_ids();
    let thumbs = || list(&sb.data().join("derived/family"));
    {
        let viewer = Viewer::open(&sb.data(), env(700)).unwrap();
        for id in &ids {
            for edge in [256, 1440] {
                let size = ThumbSize::from_edge(edge).unwrap();
                assert!(viewer.thumbnail(id, size).unwrap().is_some());
            }
        }
    }
    assert_eq!(thumbs().len(), 4);
    let inst = sb.open();
    inst.submit("family", op("asset.purge", json!({"asset": ids[0]})), None, ACTOR)
        .unwrap();
    let left = thumbs();
    assert_eq!(left.len(), 2, "{left:?}");
    let hash = |t: &String| t.rsplit('/').next().unwrap().to_owned();
    assert_eq!(hash(&left[0]), hash(&left[1]), "both of the other asset");
}

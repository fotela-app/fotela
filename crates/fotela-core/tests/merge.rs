//! Merging a video into a picture (design doc §5.3): two sidecars are
//! rewritten, nothing else moves, and what a person decided about either
//! half ends up on the asset that is kept.

use crate::common;
use common::*;
use fotela_core::{Error, Instance, MergePair, VerifyOptions};
use fotela_protocol::Op;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::fs;

const ACTOR: &str = "user:test";
const FULL: VerifyOptions = VerifyOptions { full: true };

fn op(name: &str, args: Value) -> Op {
    Op::parse(name, &args).unwrap().unwrap()
}

fn pair(kept: &str, absorbed: &str) -> Vec<MergePair> {
    vec![MergePair {
        kept: kept.to_owned(),
        absorbed: absorbed.to_owned(),
    }]
}

/// The asset whose only file was imported under `name`: its id and its
/// sidecar's place under `meta/family/assets`.
fn asset_named(sb: &Sandbox, name: &str) -> (String, String) {
    for rel in sb.sidecars() {
        let v = sidecar(sb, &rel);
        if v["blobs"][0]["original_name"] == name {
            return (v["asset_id"].as_str().unwrap().to_owned(), rel);
        }
    }
    panic!("no asset was imported as {name}");
}

fn sidecar(sb: &Sandbox, rel: &str) -> Value {
    serde_json::from_slice(&fs::read(sb.data().join("meta/family/assets").join(rel)).unwrap()).unwrap()
}

/// A picture and a short video imported apart, plus a bystander.
struct Apart {
    sb: Sandbox,
    picture: String,
    picture_rel: String,
    video: String,
    video_rel: String,
}

/// `n` picks the picture's date: with 1 its sidecar sorts before the
/// video's, with 20 after it, and a rebuild reads sidecars in that order.
fn apart(n: u32) -> Apart {
    let sb = Sandbox::new();
    sb.write("a/picture.jpg", &photo(n));
    sb.write("b/clip.mov", &live_video(n));
    sb.write("other.jpg", &photo(n + 1));
    sb.open().import("family", &sb.src()).unwrap();
    let (picture, picture_rel) = asset_named(&sb, "picture.jpg");
    let (video, video_rel) = asset_named(&sb, "clip.mov");
    assert_eq!(picture_rel < video_rel, n == 1, "{picture_rel} / {video_rel}");
    Apart {
        sb,
        picture,
        picture_rel,
        video,
        video_rel,
    }
}

/// Every file under `meta/family` and `originals/family`, with its bytes.
fn truth(sb: &Sandbox) -> BTreeMap<String, Vec<u8>> {
    let mut out = BTreeMap::new();
    for top in ["meta/family", "originals/family"] {
        let root = sb.data().join(top);
        for rel in list(&root) {
            out.insert(format!("{top}/{rel}"), fs::read(root.join(&rel)).unwrap());
        }
    }
    out
}

fn journal(sb: &Sandbox) -> BTreeMap<String, Vec<u8>> {
    truth(sb).into_iter().filter(|(k, _)| k.contains("/journal/")).collect()
}

/// The rows of one table of a dump.
fn rows(dump: &str, table: &str) -> Vec<Vec<Value>> {
    let header = format!("# {table} (");
    dump.lines()
        .skip_while(|l| !l.starts_with(&header))
        .skip(1)
        .take_while(|l| !l.starts_with("# "))
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

fn asset_row(dump: &str, id: &str) -> Vec<Value> {
    rows(dump, "asset")
        .into_iter()
        .find(|r| r[0] == id)
        .unwrap_or_else(|| panic!("no asset {id} in\n{dump}"))
}

const TITLE: usize = 15;
const FAVORITE: usize = 17;

fn marker_path(sb: &Sandbox) -> std::path::PathBuf {
    sb.data().join("meta/family/.merging")
}

#[test]
fn merging_leaves_one_asset_with_both_files_where_they_were() {
    for n in [1, 20] {
        let a = apart(n);
        let before = truth(&a.sb);
        let video_blob = sidecar(&a.sb, &a.video_rel)["blobs"][0].clone();
        let picture_before = sidecar(&a.sb, &a.picture_rel);

        let mut inst = a.sb.open();
        let report = inst.merge("family", &pair(&a.picture, &a.video), true).unwrap();
        assert!(report.applied);
        assert_eq!(report.merged.len(), 1);
        assert_eq!(
            (
                &report.merged[0].kept,
                &report.merged[0].absorbed,
                report.merged[0].role.as_str()
            ),
            (&a.picture, &a.video, "live_video")
        );
        assert_eq!(report.merged[0].content_hash, video_blob["content_hash"].as_str().unwrap());

        // The kept sidecar: everything as it was, plus the video's entry
        // under another role.
        let kept = sidecar(&a.sb, &a.picture_rel);
        let mut expected = picture_before.clone();
        let mut entry = video_blob.clone();
        entry["role"] = json!("live_video");
        expected["blobs"].as_array_mut().unwrap().push(entry);
        assert_eq!(kept, expected);
        // The stub, byte for byte.
        let stub = fs::read_to_string(a.sb.data().join("meta/family/assets").join(&a.video_rel)).unwrap();
        assert_eq!(
            stub,
            format!(
                "{{\n  \"v\": 1,\n  \"asset_id\": \"{}\",\n  \"merged_into\": \"{}\"\n}}\n",
                a.video, a.picture
            )
        );

        // Nothing else changed: no original, no journal file, no other sidecar.
        let after = truth(&a.sb);
        assert_eq!(after.keys().collect::<Vec<_>>(), before.keys().collect::<Vec<_>>());
        for (path, bytes) in &before {
            let rewritten = path.ends_with(&a.picture_rel) || path.ends_with(&a.video_rel);
            assert_eq!(&after[path] != bytes, rewritten, "{path}");
        }
        assert!(!marker_path(&a.sb).exists());

        let dump = inst.dump().unwrap();
        assert_eq!(rows(&dump, "asset").len(), 2, "{dump}");
        assert_eq!(
            rows(&dump, "asset_alias"),
            [vec![
                json!(a.video),
                rows(&dump, "library")[0][0].clone(),
                json!(a.picture),
                json!(a.video_rel)
            ]]
        );
        assert!(rows(&dump, "blob").iter().all(|r| r[2] != a.video.as_str()), "{dump}");
        let report = inst.verify(None, FULL).unwrap();
        assert!(report.ok() && report.warnings.is_empty(), "{report:#?}");
        inst.rebuild_index().unwrap();
        assert_eq!(inst.dump().unwrap(), dump, "the live index equals the rebuilt one");
    }
}

#[test]
fn what_was_decided_about_the_absorbed_half_is_on_the_kept_asset() {
    for n in [1, 20] {
        let a = apart(n);
        let mut inst = a.sb.open();
        let v = [&a.video];
        for (name, args) in [
            ("tag.add", json!({"assets": v, "tag": "Beach"})),
            ("favorite.set", json!({"assets": v, "value": true})),
            ("album.create", json!({"album_id": "A1", "title": "Trip"})),
            ("album.add", json!({"album_id": "A1", "assets": v})),
            ("field.set", json!({"asset": a.video, "name": "title", "value": "Waves"})),
        ] {
            inst.submit("family", op(name, args), None, ACTOR).unwrap();
        }
        let journal_before = journal(&a.sb);
        inst.merge("family", &pair(&a.picture, &a.video), true).unwrap();
        assert_eq!(journal(&a.sb), journal_before, "a merge writes no journal record");

        let dump = inst.dump().unwrap();
        assert_eq!(
            rows(&dump, "asset_tag"),
            [vec![json!(a.picture), json!("beach"), json!("Beach"), json!(2)]]
        );
        assert_eq!(rows(&dump, "album_asset"), [vec![json!("A1"), json!(a.picture)]]);
        let row = asset_row(&dump, &a.picture);
        assert_eq!((&row[TITLE], &row[FAVORITE]), (&json!("Waves"), &json!(1)), "{row:?}");
        inst.rebuild_index().unwrap();
        assert_eq!(inst.dump().unwrap(), dump);
    }
}

#[test]
fn where_both_halves_were_changed_the_later_record_wins() {
    let a = apart(1);
    let mut inst = a.sb.open();
    let set = |asset: &str, title: &str| op("field.set", json!({"asset": asset, "name": "title", "value": title}));
    // The kept asset first, the absorbed one later: the absorbed one's stays.
    inst.submit("family", set(&a.picture, "earlier"), None, ACTOR).unwrap();
    inst.submit("family", set(&a.video, "later"), None, ACTOR).unwrap();
    // A tag put on the picture and taken off the video afterwards is gone;
    // one taken off the picture and put on the video afterwards is there.
    for (name, asset, tag) in [
        ("tag.add", &a.picture, "gone"),
        ("tag.add", &a.video, "gone"),
        ("tag.remove", &a.video, "gone"),
        ("tag.add", &a.picture, "stays"),
        ("tag.remove", &a.picture, "stays"),
        ("tag.add", &a.video, "stays"),
    ] {
        inst.submit("family", op(name, json!({"assets": [asset], "tag": tag})), None, ACTOR)
            .unwrap();
    }
    inst.submit(
        "family",
        op("favorite.set", json!({"assets": [a.video], "value": true})),
        None,
        ACTOR,
    )
    .unwrap();
    inst.submit(
        "family",
        op("favorite.set", json!({"assets": [a.picture], "value": false})),
        None,
        ACTOR,
    )
    .unwrap();

    inst.merge("family", &pair(&a.picture, &a.video), true).unwrap();
    let dump = inst.dump().unwrap();
    let row = asset_row(&dump, &a.picture);
    assert_eq!((&row[TITLE], &row[FAVORITE]), (&json!("later"), &json!(0)), "{row:?}");
    assert_eq!(
        rows(&dump, "asset_tag"),
        [vec![json!(a.picture), json!("stays"), json!("stays"), json!(2)]]
    );
}

#[test]
fn an_operation_naming_the_absorbed_asset_lands_on_the_kept_one() {
    let a = apart(20);
    let mut inst = a.sb.open();
    inst.merge("family", &pair(&a.picture, &a.video), true).unwrap();
    inst.submit(
        "family",
        op("tag.add", json!({"assets": [a.video], "tag": "after"})),
        None,
        ACTOR,
    )
    .unwrap();
    inst.submit(
        "family",
        op(
            "field.set",
            json!({"asset": a.video, "name": "title", "value": "By its old id"}),
        ),
        None,
        ACTOR,
    )
    .unwrap();
    let dump = inst.dump().unwrap();
    assert_eq!(
        rows(&dump, "asset_tag"),
        [vec![json!(a.picture), json!("after"), json!("after"), json!(2)]]
    );
    assert_eq!(asset_row(&dump, &a.picture)[TITLE], "By its old id");
    assert!(inst.verify(None, FULL).unwrap().ok());
    // And still after a new process and a lost index.
    drop(inst);
    fs::remove_file(a.sb.data().join("db/index.db")).unwrap();
    assert_eq!(a.sb.open().dump().unwrap(), dump);
}

#[test]
fn purging_the_kept_asset_removes_both_files_and_the_stub() {
    let a = apart(1);
    let mut inst = a.sb.open();
    inst.merge("family", &pair(&a.picture, &a.video), true).unwrap();
    assert_eq!(a.sb.originals().len(), 3);
    // By the absorbed asset's id, which is the kept asset now.
    inst.submit("family", op("asset.purge", json!({"asset": a.video})), None, ACTOR)
        .unwrap();
    assert_eq!(a.sb.originals().len(), 1);
    assert_eq!(a.sb.sidecars().len(), 1);
    let report = inst.verify(None, FULL).unwrap();
    assert!(report.ok() && report.warnings.is_empty(), "{report:#?}");
}

#[test]
fn a_dry_run_reports_the_merge_and_writes_nothing() {
    let a = apart(1);
    let mut inst = a.sb.open();
    let before = (truth(&a.sb), inst.dump().unwrap());
    let report = inst.merge("family", &pair(&a.picture, &a.video), false).unwrap();
    assert!(!report.applied);
    assert_eq!(report.merged.len(), 1);
    assert_eq!((&report.merged[0].kept, &report.merged[0].absorbed), (&a.picture, &a.video));
    assert_eq!((truth(&a.sb), inst.dump().unwrap()), before);
    assert!(!marker_path(&a.sb).exists());
}

#[test]
fn anything_but_a_picture_and_its_video_is_refused_and_nothing_changes() {
    let a = apart(1);
    // A Live Photo made by the import itself, and a second lone video.
    a.sb.write("IMG_7.HEIC", &photo(7));
    a.sb.write("IMG_7.MOV", &live_video(7));
    a.sb.write("c/second.mov", &live_video(8));
    a.sb.write("d/third.mov", &live_video(9));
    let mut inst = a.sb.open();
    inst.import("family", &a.sb.src()).unwrap();
    let (other, _) = asset_named(&a.sb, "other.jpg");
    let (live, _) = asset_named(&a.sb, "IMG_7.HEIC");
    let (second, _) = asset_named(&a.sb, "second.mov");
    let (third, _) = asset_named(&a.sb, "third.mov");
    inst.submit("family", op("asset.trash", json!({"assets": [second]})), None, ACTOR)
        .unwrap();

    let before = (truth(&a.sb), inst.dump().unwrap());
    let unknown = "01JDXK3M8Q4T7W2N5R9B6C0FHZ";
    let both = |x: (&str, &str), y: (&str, &str)| {
        vec![
            MergePair {
                kept: x.0.into(),
                absorbed: x.1.into(),
            },
            MergePair {
                kept: y.0.into(),
                absorbed: y.1.into(),
            },
        ]
    };
    let refused: Vec<(&str, Vec<MergePair>, &str)> = vec![
        ("two pictures", pair(&a.picture, &other), "is not a video"),
        ("two videos", pair(&a.video, &third), "is not a picture"),
        ("the wrong way round", pair(&a.video, &a.picture), "is not a picture"),
        ("into itself", pair(&a.picture, &a.picture), "into itself"),
        ("a picture that has a video", pair(&live, &a.video), "already has a video"),
        ("a Live Photo as the video", pair(&a.picture, &live), "more than one file"),
        ("an unknown picture", pair(unknown, &a.video), "no asset"),
        ("an unknown video", pair(&a.picture, unknown), "no asset"),
        ("a video in the trash", pair(&a.picture, &second), "in the trash"),
        (
            "one video for two pictures",
            both((&a.picture, &a.video), (&other, &a.video)),
            "more than once",
        ),
        // The first pair is fine; the second refuses both.
        (
            "a good pair next to a bad one",
            both((&a.picture, &a.video), (&other, &live)),
            "more than one file",
        ),
    ];
    for (what, pairs, why) in refused {
        for apply in [false, true] {
            match inst.merge("family", &pairs, apply) {
                Err(Error::Rejected(message)) => assert!(message.contains(why), "{what}: {message}"),
                other => panic!("{what}: {other:?}"),
            }
            assert!(!marker_path(&a.sb).exists(), "{what}");
        }
    }
    assert!(matches!(
        inst.merge("nowhere", &pair(&a.picture, &a.video), true),
        Err(Error::Rejected(_))
    ));
    assert_eq!((truth(&a.sb), inst.dump().unwrap()), before);
}

#[test]
fn an_asset_that_was_merged_away_cannot_be_merged_again() {
    let a = apart(1);
    let mut inst = a.sb.open();
    let (other, _) = asset_named(&a.sb, "other.jpg");
    inst.merge("family", &pair(&a.picture, &a.video), true).unwrap();
    let before = truth(&a.sb);
    for pairs in [pair(&other, &a.video), pair(&a.video, &other), pair(&a.picture, &a.video)] {
        match inst.merge("family", &pairs, true) {
            Err(Error::Rejected(message)) => {
                assert!(
                    message.contains(&format!("{} was already merged into {}", a.video, a.picture)),
                    "{message}"
                )
            }
            other => panic!("{other:?}"),
        }
    }
    assert_eq!(truth(&a.sb), before);
}

#[test]
fn several_pairs_are_merged_in_one_go() {
    let sb = Sandbox::new();
    for n in 1..=3 {
        sb.write(&format!("a/picture{n}.jpg"), &photo(n));
        sb.write(&format!("b/clip{n}.mov"), &live_video(n));
    }
    let mut inst = sb.open();
    inst.import("family", &sb.src()).unwrap();
    let pairs: Vec<MergePair> = (1..=3)
        .map(|n| MergePair {
            kept: asset_named(&sb, &format!("picture{n}.jpg")).0,
            absorbed: asset_named(&sb, &format!("clip{n}.mov")).0,
        })
        .collect();
    let report = inst.merge("family", &pairs, true).unwrap();
    assert_eq!(report.merged.len(), 3);
    let dump = inst.dump().unwrap();
    assert_eq!((rows(&dump, "asset").len(), rows(&dump, "asset_alias").len()), (3, 3));
    let report = inst.verify(None, FULL).unwrap();
    assert!(report.ok() && report.warnings.is_empty(), "{report:#?}");
    // Nothing to merge is not an error and leaves no marker.
    assert_eq!(inst.merge("family", &[], true).unwrap().merged, []);
}

/// What a merge killed at each point leaves behind, built by hand: the next
/// writer finishes it, and until then `verify` says so.
#[test]
fn an_interrupted_merge_is_reported_and_finished_by_the_next_writer() {
    for n in [1, 20] {
        let a = apart(n);
        let assets = a.sb.data().join("meta/family/assets");
        let (picture_path, video_path) = (assets.join(&a.picture_rel), assets.join(&a.video_rel));
        let before = (fs::read(&picture_path).unwrap(), fs::read(&video_path).unwrap());
        let index_before = {
            let mut inst = a.sb.open();
            inst.submit(
                "family",
                op("tag.add", json!({"assets": [a.video], "tag": "kept"})),
                None,
                ACTOR,
            )
            .unwrap();
            inst.rebuild_index().unwrap(); // also folds the write-ahead log into the file
            drop(inst);
            fs::read(a.sb.data().join("db/index.db")).unwrap()
        };
        // The real thing, for what the end state must be.
        let mut inst = a.sb.open();
        inst.merge("family", &pair(&a.picture, &a.video), true).unwrap();
        let merged_dump = inst.dump().unwrap();
        drop(inst);
        let after = (fs::read(&picture_path).unwrap(), fs::read(&video_path).unwrap());
        let merged_truth = truth(&a.sb);
        let marker = json!({"v": 1, "pairs": [{
            "kept": a.picture, "kept_key": a.picture_rel, "absorbed": a.video, "absorbed_key": a.video_rel,
        }]})
        .to_string();

        // (the kept sidecar, the absorbed one, whether the index is still the old one)
        let states = [
            ("marked", &before.0, &before.1, true),
            ("kept written", &after.0, &before.1, true),
            ("stub written", &after.0, &after.1, true),
            ("rebuilt", &after.0, &after.1, false),
        ];
        for lost_index in [false, true] {
            for (state, picture, video, old_index) in states {
                let context = format!("n {n}, {state}, index lost: {lost_index}");
                fs::write(&picture_path, picture).unwrap();
                fs::write(&video_path, video).unwrap();
                if old_index {
                    fs::write(a.sb.data().join("db/index.db"), &index_before).unwrap();
                } else {
                    a.sb.open().rebuild_index().unwrap();
                }
                fs::write(marker_path(&a.sb), &marker).unwrap();
                if lost_index {
                    fs::remove_file(a.sb.data().join("db/index.db")).unwrap();
                }

                let report = a.sb.open_read_only().verify(None, FULL).unwrap();
                assert!(
                    report.warnings.iter().any(|w| w.kind == "interrupted-merge"),
                    "{context}: {report:#?}"
                );
                // Only the kept sidecar written: the video is listed twice.
                let expected: &[&str] = if state == "kept written" {
                    &["duplicate-content"]
                } else {
                    &[]
                };
                let errors: Vec<&str> = report.errors.iter().map(|e| e.kind).collect();
                assert_eq!(errors, expected, "{context}: {report:#?}");

                let inst = a.sb.open();
                assert!(
                    inst.recovery_notes()
                        .iter()
                        .any(|n| n == "library family: a merge was interrupted; finished 1"),
                    "{context}: {:?}",
                    inst.recovery_notes()
                );
                assert!(!marker_path(&a.sb).exists(), "{context}");
                assert_eq!(truth(&a.sb), merged_truth, "{context}");
                assert_eq!(inst.dump().unwrap(), merged_dump, "{context}");
                let report = inst.verify(None, FULL).unwrap();
                assert!(report.ok() && report.warnings.is_empty(), "{context}: {report:#?}");
                drop(inst);
                assert!(a.sb.open().recovery_notes().is_empty(), "{context}: nothing left to do");
            }
        }
    }
}

#[test]
fn a_record_of_a_merge_that_cannot_be_used_stops_the_writer_and_stays() {
    let a = apart(1);
    let good = json!({"v": 1, "pairs": [{
        "kept": a.picture, "kept_key": a.picture_rel, "absorbed": a.video, "absorbed_key": a.video_rel,
    }]});
    let mut newer = good.clone();
    newer["v"] = json!(2);
    let mut elsewhere = good.clone();
    elsewhere["pairs"][0]["absorbed_key"] = json!("2019/06/nothing-here.mov.json");
    // The absorbed key holds some other asset.
    let mut wrong = good.clone();
    wrong["pairs"][0]["absorbed_key"] = json!(asset_named(&a.sb, "other.jpg").1);
    let before = truth(&a.sb);
    for marker in [
        "not json".to_owned(),
        newer.to_string(),
        elsewhere.to_string(),
        wrong.to_string(),
    ] {
        fs::write(marker_path(&a.sb), &marker).unwrap();
        match Instance::open(&a.sb.data(), env(77)) {
            Err(Error::Damaged(message)) => assert!(message.contains(".merging"), "{message}"),
            Err(other) => panic!("{marker}: {other}"),
            Ok(_) => panic!("{marker}: opened"),
        }
        assert_eq!(fs::read_to_string(marker_path(&a.sb)).unwrap(), marker);
        assert_eq!(truth(&a.sb), before);
    }
}

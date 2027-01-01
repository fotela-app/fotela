//! Settling groups of similar photos: what is recorded, what the kept photo gains, and what is
//! refused.

use crate::common;
use common::*;
use fotela_core::{AssetDetail, Instance, Viewer};
use fotela_media::testkit::{JpegSpec, jpeg};
use fotela_protocol::Op;
use serde_json::{Value, json};

const ACTOR: &str = "user:test";
const UNKNOWN: &str = "01JDXV0000000000000000ZZZZ";

fn op(name: &str, args: Value) -> Op {
    Op::parse(name, &args).unwrap().unwrap()
}

fn op_id(n: u32) -> String {
    format!("01JDXN{n:020}")
}

/// A library of `count` photos that say nothing of when or where, by the order they came in.
fn library(sb: &Sandbox, inst: &Instance, count: u32) -> Vec<String> {
    let mut ids: Vec<String> = Vec::new();
    for n in 0..count {
        for entry in std::fs::read_dir(sb.src()).unwrap() {
            std::fs::remove_file(entry.unwrap().path()).unwrap();
        }
        let payload = format!("photo {n}");
        let spec = JpegSpec {
            payload: payload.as_bytes(),
            ..Default::default()
        };
        sb.write(&format!("{n}.jpg"), &jpeg(&spec));
        inst.import("family", &sb.src()).unwrap();
        let new: Vec<String> = sb.asset_ids().into_iter().filter(|id| !ids.contains(id)).collect();
        assert_eq!(new.len(), 1);
        ids.extend(new);
    }
    ids
}

fn submit(inst: &Instance, name: &str, args: Value) {
    inst.submit("family", op(name, args), None, ACTOR).unwrap();
}

fn set(inst: &Instance, asset: &str, name: &str, value: Value) {
    submit(inst, "field.set", json!({ "asset": asset, "name": name, "value": value }));
}

fn group(n: u32, keep: &[&String], trash: &[&String], merge: bool, decided: u64) -> Value {
    json!({ "op_id": op_id(n), "keep": keep, "trash": trash, "merge": merge, "decided": decided })
}

fn settle(inst: &Instance, groups: Vec<Value>) -> Vec<Value> {
    let groups = serde_json::from_value(json!(groups)).unwrap();
    let kept = inst.similar_keep("family", groups, ACTOR).unwrap();
    serde_json::from_value(serde_json::to_value(kept).unwrap()).unwrap()
}

#[track_caller]
fn settled(inst: &Instance, group: Value) -> Value {
    let answer = settle(inst, vec![group]).remove(0);
    assert_eq!(answer["kept"], true, "{answer}");
    answer
}

#[track_caller]
fn refused(answer: &Value, why: &str) {
    assert_eq!(answer["kept"], false, "{answer}");
    assert!(answer["why"].as_str().unwrap().contains(why), "{answer}");
}

fn asset(inst: &Instance, id: &str) -> AssetDetail {
    Viewer::beside(inst).unwrap().asset(id).unwrap().unwrap()
}

fn trashed(inst: &Instance, id: &str) -> bool {
    asset(inst, id).trashed_at.is_some()
}

/// The journal's records, each as its operation.
fn records(sb: &Sandbox) -> Vec<Value> {
    sb.journal_of("family")
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter(|line| line.get("op").is_some())
        .collect()
}

#[test]
fn the_kept_photo_gains_the_albums_tags_and_favourite() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let ids = library(&sb, &inst, 3);
    let [k, a, b] = [&ids[0], &ids[1], &ids[2]];
    for (album, members) in [("one", vec![k, a]), ("two", vec![b])] {
        submit(&inst, "album.create", json!({ "album_id": album, "title": album }));
        submit(&inst, "album.add", json!({ "album_id": album, "assets": members }));
    }
    submit(&inst, "tag.add", json!({ "assets": [k], "tag": "own" }));
    submit(&inst, "tag.add", json!({ "assets": [a, b], "tag": "sea" }));
    submit(&inst, "favorite.set", json!({ "assets": [b], "value": true }));

    settled(&inst, group(1, &[k], &[a, b], true, 0));
    let kept = asset(&inst, k);
    assert_eq!(kept.albums, ["one", "two"]);
    assert_eq!(kept.tags, ["own", "sea"]);
    assert!(kept.favorite);
    assert!(trashed(&inst, a) && trashed(&inst, b));
    let last: Vec<Value> = records(&sb).split_off(records(&sb).len() - 4);
    let ops: Vec<&str> = last.iter().map(|r| r["op"].as_str().unwrap()).collect();
    assert_eq!(ops, ["album.add", "tag.add", "favorite.set", "asset.trash"]);
}

#[test]
fn details_are_filled_only_where_they_are_missing_and_agree() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let ids = library(&sb, &inst, 3);
    let [k, a, b] = [&ids[0], &ids[1], &ids[2]];
    set(&inst, k, "title", json!("mine"));
    set(&inst, k, "rating", json!(2));
    set(&inst, a, "title", json!("theirs"));
    set(&inst, a, "rating", json!(3));
    set(&inst, b, "rating", json!(4));
    set(&inst, a, "description", json!("at the sea"));
    set(&inst, b, "description", json!("at the sea"));
    let captured = json!({ "local": "2019-06-14T08:00:00", "offset_min": 480 });
    set(&inst, a, "captured", captured);
    set(&inst, a, "gps", json!({ "lat": 1.0, "lon": 2.0 }));
    set(&inst, b, "gps", json!({ "lat": 1.0, "lon": 3.0 }));

    settled(&inst, group(1, &[k], &[a, b], true, 0));
    let kept = asset(&inst, k);
    assert_eq!(kept.title.as_deref(), Some("mine"));
    assert_eq!(kept.rating, Some(4));
    assert_eq!(kept.description.as_deref(), Some("at the sea"));
    // One of the two has a time, and so those that have one agree.
    assert_eq!(kept.captured.as_deref(), Some("2019-06-14T08:00:00"));
    assert_eq!(kept.captured_offset_min, Some(480));
    assert_eq!(kept.gps, None, "the two positions differ");
}

#[test]
fn nothing_is_carried_when_two_are_kept() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let ids = library(&sb, &inst, 3);
    submit(&inst, "favorite.set", json!({ "assets": [ids[2]], "value": true }));
    let answer = settled(&inst, group(1, &[&ids[0], &ids[1]], &[&ids[2]], true, 0));
    assert!(answer["distinct_id"].is_string(), "{answer}");
    assert!(!asset(&inst, &ids[0]).favorite && !asset(&inst, &ids[1]).favorite);
    assert!(trashed(&inst, &ids[2]));
}

#[test]
fn nothing_is_carried_without_merging() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let ids = library(&sb, &inst, 2);
    submit(&inst, "favorite.set", json!({ "assets": [ids[1]], "value": true }));
    settled(&inst, group(1, &[&ids[0]], &[&ids[1]], false, 0));
    assert!(!asset(&inst, &ids[0]).favorite);
    assert_eq!(records(&sb).len(), 2, "the favourite and the trashing");
}

#[test]
fn a_photo_in_neither_list_is_left_alone() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let ids = library(&sb, &inst, 3);
    submit(&inst, "favorite.set", json!({ "assets": [ids[2]], "value": true }));
    settled(&inst, group(1, &[&ids[0]], &[&ids[1]], true, 0));
    assert!(!asset(&inst, &ids[0]).favorite);
    assert!(!trashed(&inst, &ids[2]));
    let after = records(&sb);
    assert!(!after[1..].iter().any(|r| r.to_string().contains(&ids[2])), "{after:?}");
}

#[test]
fn one_refused_group_does_not_stop_the_others() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let ids = library(&sb, &inst, 5);
    let unknown = UNKNOWN.to_owned();
    let answers = settle(
        &inst,
        vec![
            group(1, &[&ids[0]], &[&unknown], true, 0),
            group(2, &[&ids[1]], &[&ids[2]], true, 0),
            group(3, &[&ids[3]], &[&ids[2]], true, 0),
            group(4, &[&ids[3]], &[&ids[3]], true, 0),
            group(2, &[&ids[3]], &[&ids[4]], true, 0),
            group(5, &[&ids[3]], &[&ids[4]], true, 0),
        ],
    );
    let named: Vec<&str> = answers.iter().map(|a| a["op_id"].as_str().unwrap()).collect();
    assert_eq!(named, [1, 2, 3, 4, 2, 5].map(op_id));
    refused(&answers[0], "not in this library");
    refused(&answers[2], "an earlier group of this request trashes");
    refused(&answers[3], "named twice");
    refused(&answers[4], "the same op_id");
    assert_eq!(answers[1]["kept"], true);
    assert_eq!(answers[5]["kept"], true);
    assert!(trashed(&inst, &ids[2]) && trashed(&inst, &ids[4]));
    assert!(!trashed(&inst, &ids[0]));
}

#[test]
fn keeping_all_trashes_nothing() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let ids = library(&sb, &inst, 2);
    let answer = settled(&inst, group(1, &[&ids[0], &ids[1]], &[], true, 0));
    let recorded = records(&sb);
    assert_eq!(recorded.len(), 1);
    assert_eq!(recorded[0]["op"], "asset.distinct");
    assert_eq!(recorded[0]["op_id"], op_id(1));
    assert_eq!(recorded[0]["args"]["distinct_id"], answer["distinct_id"]);
    assert!(!trashed(&inst, &ids[0]) && !trashed(&inst, &ids[1]));
}

#[test]
fn keeping_none_is_refused() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let ids = library(&sb, &inst, 2);
    let answer = settle(&inst, vec![group(1, &[], &[&ids[0], &ids[1]], true, 0)]).remove(0);
    refused(&answer, "at least one");
    assert_eq!(records(&sb), Vec::<Value>::new());
}

#[test]
fn a_group_that_changed_is_refused_whole() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let ids = library(&sb, &inst, 3);
    submit(&inst, "favorite.set", json!({ "assets": [ids[1]], "value": true }));
    submit(&inst, "asset.trash", json!({ "assets": [ids[2]] }));
    let before = records(&sb);
    let answer = settle(&inst, vec![group(1, &[&ids[0]], &[&ids[1], &ids[2]], true, 0)]).remove(0);
    refused(&answer, "in the trash");
    assert_eq!(records(&sb), before, "nothing of the group, its gains neither");
}

#[test]
fn a_group_somebody_kept_meanwhile_is_refused() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let ids = library(&sb, &inst, 3);
    settled(&inst, group(1, &[&ids[0], &ids[1]], &[], true, 0));
    let before = records(&sb);
    // As shown before that decision was made.
    let answer = settle(&inst, vec![group(2, &[&ids[0]], &[&ids[1], &ids[2]], true, 0)]).remove(0);
    refused(&answer, "decided");
    assert_eq!(records(&sb), before);
}

#[test]
fn the_same_photos_kept_again_record_nothing() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let ids = library(&sb, &inst, 2);
    settled(&inst, group(1, &[&ids[0], &ids[1]], &[], true, 0));
    let before = records(&sb);
    let decided = before[0]["seq"].as_u64().unwrap();
    let answer = settled(&inst, group(2, &[&ids[1], &ids[0]], &[], true, decided));
    assert!(answer.get("distinct_id").is_none(), "{answer}");
    assert_eq!(records(&sb), before);
}

#[test]
fn a_repeated_request_records_nothing_twice() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let ids = library(&sb, &inst, 5);
    submit(&inst, "favorite.set", json!({ "assets": [ids[3]], "value": true }));
    let groups = vec![
        group(1, &[&ids[0], &ids[1]], &[&ids[2]], true, 0),
        group(2, &[&ids[4]], &[&ids[3]], true, 0),
    ];
    let first = settle(&inst, groups.clone());
    assert!(first[0]["distinct_id"].is_string(), "{first:?}");
    let before = records(&sb);
    assert_eq!(settle(&inst, groups), first);
    assert_eq!(records(&sb), before);
}

#[test]
fn gains_are_recorded_before_the_trashing() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let ids = library(&sb, &inst, 2);
    submit(&inst, "tag.add", json!({ "assets": [ids[1]], "tag": "sea" }));
    submit(&inst, "favorite.set", json!({ "assets": [ids[1]], "value": true }));
    set(&inst, &ids[1], "title", json!("theirs"));
    drop(inst);

    // Segments so short that the group cannot go in one append.
    let mut tight = env(91);
    tight.tuning.segment_max_records = 2;
    let inst = Instance::open(&sb.data(), tight).unwrap();
    let appends = inst.journal_appends();
    settled(&inst, group(1, &[&ids[0]], &[&ids[1]], true, 0));
    assert!(inst.journal_appends() >= appends + 2, "the group spans two appends");
    let recorded = records(&sb);
    let ops: Vec<&str> = recorded[3..].iter().map(|r| r["op"].as_str().unwrap()).collect();
    assert_eq!(ops, ["tag.add", "favorite.set", "field.set", "asset.trash"]);
    assert_eq!(recorded.last().unwrap()["op_id"], op_id(1));
}

// Instance::submit_batch: one list operation on up to 1,000 assets, what is
// gone left out and named, recorded once per op_id (web-organise D1, D2).
use crate::common;
use common::*;
use fotela_core::{Batched, Error, MAX_BATCH, VerifyOptions};
use fotela_protocol::Op;
use serde_json::json;

const FULL: VerifyOptions = VerifyOptions { full: true };
const ACTOR: &str = "user:test";
const GONE: &str = "01JDXM0000000000000000ZZZZ";

fn op(name: &str, args: serde_json::Value) -> Op {
    Op::parse(name, &args).unwrap().unwrap()
}

fn op_id(n: u32) -> String {
    format!("01JDXM{n:020}")
}

fn library_with(sb: &Sandbox, n: u32) -> Vec<String> {
    for i in 0..n {
        sb.write(&format!("{i}.jpg"), &photo(i));
    }
    sb.open().import("family", &sb.src()).unwrap();
    sb.asset_ids()
}

fn journal_seq(sb: &Sandbox) -> u64 {
    let inst = sb.open_read_only();
    inst.status().unwrap().libraries[0].journal_seq
}

#[test]
fn a_batch_with_a_missing_asset_records_the_rest_as_one_record_and_names_the_missing_one() {
    let sb = Sandbox::new();
    let ids = library_with(&sb, 3);
    let inst = sb.open();
    let before = inst.dump().unwrap();
    let given = json!({"assets": [ids[0], GONE, ids[1], ids[2], ids[0]], "value": true});
    let answer = inst
        .submit_batch("family", op("favorite.set", given), &op_id(1), ACTOR)
        .unwrap();
    assert_eq!(answer.left_out, vec![GONE.to_owned()]);
    assert!(!answer.duplicate);
    let seq = answer.seq.expect("recorded");
    assert_ne!(inst.dump().unwrap(), before);
    drop(inst);
    assert_eq!(journal_seq(&sb), seq);
    let journal = journal_text(&sb);
    assert_eq!(records(&journal), 1, "one record:\n{journal}");
    assert!(!journal.contains(GONE), "the missing asset is not recorded:\n{journal}");
    let record = journal.lines().find(|l| l.contains("favorite.set")).unwrap();
    for id in &ids {
        assert_eq!(record.matches(id.as_str()).count(), 1, "each present asset once:\n{record}");
    }
}

#[test]
fn a_batch_sent_twice_records_once_and_the_second_answer_is_a_duplicate() {
    let sb = Sandbox::new();
    let ids = library_with(&sb, 2);
    let inst = sb.open();
    let send = || {
        inst.submit_batch(
            "family",
            op("tag.add", json!({"assets": [ids[0], ids[1], GONE], "tag": "Beach"})),
            &op_id(2),
            ACTOR,
        )
        .unwrap()
    };
    let first = send();
    let second = send();
    assert_eq!(
        second,
        Batched {
            op_id: op_id(2),
            seq: first.seq,
            duplicate: true,
            left_out: vec![GONE.to_owned()],
        }
    );
    drop(inst);
    assert_eq!(records(&journal_text(&sb)), 1);
}

#[test]
fn a_batch_whose_assets_are_all_gone_records_nothing() {
    let sb = Sandbox::new();
    library_with(&sb, 1);
    let inst = sb.open();
    let other = "01JDXM0000000000000000YYYY";
    let answer = inst
        .submit_batch(
            "family",
            op("asset.trash", json!({"assets": [GONE, other]})),
            &op_id(3),
            ACTOR,
        )
        .unwrap();
    assert_eq!(
        answer,
        Batched {
            op_id: op_id(3),
            seq: None,
            duplicate: false,
            left_out: vec![GONE.to_owned(), other.to_owned()],
        }
    );
    let text = serde_json::to_string(&answer).unwrap();
    assert!(!text.contains("seq"), "{text}");
    drop(inst);
    assert_eq!(journal_text(&sb), "");
}

#[test]
fn a_batch_that_is_not_a_list_operation_or_has_no_asset_or_too_many_is_rejected_and_records_nothing() {
    let sb = Sandbox::new();
    let ids = library_with(&sb, 1);
    let inst = sb.open();
    let too_many: Vec<String> = (0..=MAX_BATCH).map(|n| format!("01JDXM{n:020}")).collect();
    let cases = [
        (op("album.create", json!({"album_id": "A1", "title": "x"})), op_id(4)),
        (
            op("field.set", json!({"asset": ids[0], "name": "title", "value": "x"})),
            op_id(5),
        ),
        (op("tag.add", json!({"assets": [], "tag": "x"})), op_id(6)),
        (op("tag.add", json!({"assets": too_many, "tag": "x"})), op_id(7)),
        (op("tag.add", json!({"assets": [ids[0]], "tag": "x"})), "x".to_owned()),
        (op("tag.add", json!({"assets": [ids[0]], "tag": ""})), op_id(8)),
        (op("album.add", json!({"album_id": "nope", "assets": [ids[0]]})), op_id(9)),
    ];
    for (o, id) in cases {
        let name = o.name();
        match inst.submit_batch("family", o, &id, ACTOR) {
            Err(Error::Rejected(_)) => {}
            other => panic!("{name} with {id}: {other:?}"),
        }
    }
    assert!(matches!(
        inst.submit_batch("nobody", op("asset.trash", json!({"assets": [ids[0]]})), &op_id(10), ACTOR),
        Err(Error::Rejected(_))
    ));
    drop(inst);
    assert_eq!(journal_text(&sb), "");
}

#[test]
fn a_thousand_asset_record_verifies_and_rebuilds_to_the_same_index() {
    let sb = Sandbox::new();
    let ids = library_with(&sb, MAX_BATCH as u32);
    assert_eq!(ids.len(), MAX_BATCH);
    let mut inst = sb.open();
    let answer = inst
        .submit_batch(
            "family",
            op("tag.add", json!({"assets": ids, "tag": "all of them"})),
            &op_id(11),
            ACTOR,
        )
        .unwrap();
    assert!(answer.seq.is_some() && answer.left_out.is_empty());
    let dump = inst.dump().unwrap();
    assert!(inst.verify(None, FULL).unwrap().ok());
    inst.rebuild_index().unwrap();
    assert_eq!(inst.dump().unwrap(), dump);
    assert!(inst.verify(None, FULL).unwrap().ok());
    drop(inst);
    let journal = journal_text(&sb);
    assert_eq!(records(&journal), 1);
    assert!(journal.len() > 26 * MAX_BATCH, "the record names every asset");
}

/// The records of a journal's text: every line but the segment headers.
fn records(journal: &str) -> usize {
    journal.lines().filter(|l| l.contains("\"op_id\"")).count()
}

fn journal_text(sb: &Sandbox) -> String {
    let dir = sb.data().join("meta/family/journal");
    list(&dir)
        .iter()
        .map(|f| std::fs::read_to_string(dir.join(f)).unwrap())
        .collect()
}

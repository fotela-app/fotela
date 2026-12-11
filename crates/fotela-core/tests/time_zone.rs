use crate::common;
use common::*;
use fotela_core::time_zone::{self, TimeZoneReport};
use fotela_core::{Error, Instance};
use fotela_media::testkit::{JpegSpec, jpeg};
use fotela_protocol::Op;
use serde_json::{Value, json};
use std::fs;

const ACTOR: &str = "user:test";
const UTC_FLAG: &str = "time zone unknown";

/// A library of undated photos, one per entry of `times`, each flagged and
/// given that UTC capture time the way the takeout command does. Returns the
/// asset ids in the order of `times`.
fn flagged(sb: &Sandbox, times: &[&str]) -> Vec<String> {
    for i in 0..times.len() {
        let payload = format!("undated {i}");
        let bytes = jpeg(&JpegSpec {
            date_time_original: None,
            payload: payload.as_bytes(),
            ..Default::default()
        });
        sb.write(&format!("{i}.jpg"), &bytes);
    }
    sb.open().import("family", &sb.src()).unwrap();
    let ids = sb.asset_ids();
    assert_eq!(ids.len(), times.len());
    // Asset ids are ordered by import, which follows the file names.
    let inst = sb.open();
    for (id, t) in ids.iter().zip(times) {
        set_captured(&inst, id, t, 0);
        inst.submit(
            "family",
            Op::TagAdd {
                assets: vec![id.clone()],
                tag: UTC_FLAG.into(),
            },
            None,
            ACTOR,
        )
        .unwrap();
    }
    ids
}

fn set_captured(inst: &Instance, id: &str, local: &str, offset_min: i64) {
    inst.submit(
        "family",
        Op::FieldSet {
            asset: id.into(),
            name: "captured".into(),
            value: json!({"local": local, "offset_min": offset_min}),
        },
        None,
        ACTOR,
    )
    .unwrap();
}

fn journal_text(sb: &Sandbox) -> String {
    let dir = sb.data().join("meta/family/journal");
    list(&dir).iter().map(|f| fs::read_to_string(dir.join(f)).unwrap()).collect()
}

fn records(sb: &Sandbox) -> Vec<Value> {
    journal_text(sb)
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter(|v| v.get("op").is_some())
        .collect()
}

/// The capture time last set for the asset, and whether it still carries the flag.
fn state(sb: &Sandbox, id: &str) -> (String, i64, bool) {
    let (mut local, mut offset, mut tagged) = (String::new(), i64::MIN, false);
    for r in records(sb) {
        let args = &r["args"];
        match r["op"].as_str().unwrap() {
            "field.set" if args["asset"] == id && args["name"] == "captured" => {
                local = args["value"]["local"].as_str().unwrap().to_owned();
                offset = args["value"]["offset_min"].as_i64().unwrap();
            }
            "tag.add" if args["tag"] == UTC_FLAG && args["assets"].as_array().unwrap().iter().any(|a| a == id) => tagged = true,
            "tag.remove" if args["tag"] == UTC_FLAG && args["assets"].as_array().unwrap().iter().any(|a| a == id) => {
                tagged = false
            }
            _ => {}
        }
    }
    (local, offset, tagged)
}

fn go(sb: &Sandbox, zone: &str, from: Option<&str>, to: Option<&str>, apply: bool) -> TimeZoneReport {
    time_zone::run(&sb.open(), "family", zone, from, to, apply).unwrap()
}

#[test]
fn summer_and_winter_in_new_york_get_their_own_offsets() {
    let sb = Sandbox::new();
    let ids = flagged(&sb, &["2015-07-04T19:00:00", "2015-01-10T19:00:00"]);
    let report = go(&sb, "America/New_York", None, None, true);
    assert_eq!(report.converted, 2);
    assert!(report.applied);
    assert_eq!(state(&sb, &ids[0]), ("2015-07-04T15:00:00".into(), -240, false));
    assert_eq!(state(&sb, &ids[1]), ("2015-01-10T14:00:00".into(), -300, false));
}

#[test]
fn only_the_dates_in_range_are_converted() {
    let sb = Sandbox::new();
    let ids = flagged(&sb, &["2015-06-15T12:00:00", "2015-08-31T23:00:00", "2015-09-02T12:00:00"]);
    let report = go(&sb, "America/New_York", Some("2015-06-01"), Some("2015-08-31"), true);
    assert_eq!((report.converted, report.outside_range), (2, 1));
    assert_eq!(state(&sb, &ids[0]), ("2015-06-15T08:00:00".into(), -240, false));
    assert_eq!(state(&sb, &ids[1]), ("2015-08-31T19:00:00".into(), -240, false));
    assert_eq!(state(&sb, &ids[2]), ("2015-09-02T12:00:00".into(), 0, true));
}

#[test]
fn a_time_a_person_changed_is_left_alone() {
    let sb = Sandbox::new();
    let ids = flagged(&sb, &["2015-07-04T19:00:00"]);
    set_captured(&sb.open(), &ids[0], "2015-07-04T20:00:00", 60);
    let report = go(&sb, "America/New_York", None, None, true);
    assert_eq!((report.converted, report.changed_since), (0, 1));
    assert_eq!(state(&sb, &ids[0]), ("2015-07-04T20:00:00".into(), 60, true));
}

#[test]
fn an_unknown_zone_is_refused_before_anything_is_done() {
    let sb = Sandbox::new();
    flagged(&sb, &["2015-07-04T19:00:00"]);
    let before = journal_text(&sb);
    let inst = sb.open();
    let bad = [
        ("America/NewYork", None, None),
        ("America/New_York", Some("2015-13-01"), None),
        ("America/New_York", None, Some("nonsense")),
        ("America/New_York", Some("2015-09-01"), Some("2015-08-01")),
    ];
    for (zone, from, to) in bad {
        match time_zone::run(&inst, "family", zone, from, to, true) {
            Err(Error::Rejected(msg)) => {
                if zone == "America/NewYork" {
                    assert!(msg.contains("America/NewYork"), "{msg}");
                }
                if from == Some("2015-13-01") {
                    assert!(msg.contains("2015-13-01"), "{msg}");
                }
            }
            other => panic!("expected Rejected, got {other:?}"),
        }
    }
    drop(inst);
    assert_eq!(journal_text(&sb), before);
}

#[test]
fn a_dry_run_converts_nothing() {
    let sb = Sandbox::new();
    let ids = flagged(&sb, &["2015-07-04T19:00:00"]);
    let before = journal_text(&sb);
    let report = go(&sb, "America/New_York", None, None, false);
    assert_eq!(report.converted, 1);
    assert!(!report.applied);
    assert_eq!(journal_text(&sb), before);
    assert_eq!(state(&sb, &ids[0]), ("2015-07-04T19:00:00".into(), 0, true));
}

#[test]
fn running_again_converts_nothing() {
    let sb = Sandbox::new();
    flagged(&sb, &["2015-07-04T19:00:00", "2015-01-10T19:00:00"]);
    assert_eq!(go(&sb, "America/New_York", None, None, true).converted, 2);
    let after_first = journal_text(&sb);
    let second = go(&sb, "America/New_York", None, None, true);
    assert_eq!(second.converted, 0);
    assert_eq!(journal_text(&sb), after_first);
}

#[test]
fn a_conversion_interrupted_before_the_tag_was_removed_is_finished() {
    let sb = Sandbox::new();
    let ids = flagged(&sb, &["2015-07-04T19:00:00"]);
    set_captured(&sb.open(), &ids[0], "2015-07-04T15:00:00", -240);

    let other = go(&sb, "Asia/Shanghai", None, None, true);
    assert_eq!((other.converted, other.changed_since), (0, 1));
    assert_eq!(state(&sb, &ids[0]), ("2015-07-04T15:00:00".into(), -240, true));

    let report = go(&sb, "America/New_York", None, None, true);
    assert_eq!((report.converted, report.changed_since), (1, 0));
    assert_eq!(state(&sb, &ids[0]), ("2015-07-04T15:00:00".into(), -240, false));
}

#[test]
fn the_report_names_the_zone_and_where_its_data_came_from() {
    let sb = Sandbox::new();
    flagged(&sb, &["2015-07-04T19:00:00"]);
    let report = go(&sb, "america/new_york", None, None, false);
    assert_eq!(report.zone, "America/New_York");
    assert_eq!(
        report.zone_data,
        "the IANA time-zone database compiled into fotela (jiff-tzdb)"
    );
}

#[test]
fn a_thousand_assets_are_converted_in_a_handful_of_flushes() {
    let sb = Sandbox::new();
    let times: Vec<String> = (0..1000)
        .map(|i| format!("2015-07-{:02}T{:02}:{:02}:00", 1 + i % 28, i / 60 % 24, i % 60))
        .collect();
    let times: Vec<&str> = times.iter().map(String::as_str).collect();
    flagged(&sb, &times);
    let mut e = env(77);
    e.tuning.segment_max_records = 100_000;
    let inst = Instance::open(&sb.data(), e).unwrap();
    let seq = |i: &Instance| i.status().unwrap().libraries[0].journal_seq;
    let (appends, before) = (inst.journal_appends(), seq(&inst));
    let report = time_zone::run(&inst, "family", "America/New_York", None, None, true).unwrap();
    let flushes = inst.journal_appends() - appends;
    assert_eq!(report.converted, 1000);
    assert!((1..=10).contains(&flushes), "{flushes} flushes");
    assert_eq!(seq(&inst) - before, 2000);
}

#[test]
fn grouping_changes_no_record() {
    let times = ["2015-07-04T19:00:00", "2015-01-10T19:00:00", "2015-03-01T00:00:00"];
    let sb = Sandbox::new();
    let ids = flagged(&sb, &times);
    assert_eq!(go(&sb, "America/New_York", None, None, true).converted, 3);
    let all = records(&sb);
    let tail = &all[all.len() - 6..];
    let ops: Vec<&str> = tail.iter().map(|r| r["op"].as_str().unwrap()).collect();
    assert_eq!(
        ops,
        [
            "field.set",
            "tag.remove",
            "field.set",
            "tag.remove",
            "field.set",
            "tag.remove"
        ]
    );
    assert!(tail.iter().all(|r| r["actor"] == "time-zone"), "{tail:?}");
    for pair in tail.chunks(2) {
        assert_eq!(pair[1]["args"]["assets"], json!([pair[0]["args"]["asset"]]));
    }
    assert_eq!(state(&sb, &ids[0]), ("2015-07-04T15:00:00".into(), -240, false));
    assert_eq!(state(&sb, &ids[1]), ("2015-01-10T14:00:00".into(), -300, false));
    assert_eq!(state(&sb, &ids[2]), ("2015-02-28T19:00:00".into(), -300, false));
}

#[test]
fn the_months_of_flagged_assets_are_listed_oldest_first_with_counts() {
    let sb = Sandbox::new();
    let ids = flagged(
        &sb,
        &[
            "2015-01-10T19:00:00",
            "2014-06-15T12:00:00",
            "2014-06-02T08:00:00",
            "2014-07-01T00:00:00",
        ],
    );
    let inst = sb.open();
    inst.submit(
        "family",
        Op::FieldClear {
            asset: ids[3].clone(),
            name: "captured".into(),
        },
        None,
        ACTOR,
    )
    .unwrap();
    let viewer = fotela_core::Viewer::beside(&inst).unwrap();
    let got = time_zone::flagged(&viewer, "family").unwrap();
    let month = |m: &str, count| time_zone::MonthCount { month: m.into(), count };
    assert_eq!(got.months, [month("2014-06", 2), month("2015-01", 1)]);
    assert_eq!(got.other, 1);
    assert!(matches!(time_zone::flagged(&viewer, "nope"), Err(Error::Rejected(_))));
}

#[test]
fn a_library_with_nothing_flagged_has_no_months() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let viewer = fotela_core::Viewer::beside(&inst).unwrap();
    let got = time_zone::flagged(&viewer, "family").unwrap();
    assert!(got.months.is_empty());
    assert_eq!(got.other, 0);
}

#[test]
fn the_zone_names_include_the_ones_people_use() {
    let names = time_zone::zones();
    for zone in ["America/New_York", "Asia/Shanghai", "Europe/London"] {
        assert!(names.iter().any(|n| n == zone), "{zone}");
    }
    assert!(names.windows(2).all(|w| w[0] < w[1]));
    let sb = Sandbox::new();
    let inst = sb.open();
    for name in &names {
        time_zone::run(&inst, "family", name, None, None, false).unwrap_or_else(|e| panic!("{name}: {e:?}"));
    }
}

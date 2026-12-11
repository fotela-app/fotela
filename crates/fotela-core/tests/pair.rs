//! `pair_live_photos`: pictures and videos imported apart that carry the same
//! Apple content identifier become one asset; every other group is left alone.

use crate::common;
use common::*;
use fotela_core::{Instance, PairReport, VerifyOptions};
use fotela_media::testkit::{JpegSpec, MovSpec, jpeg, mov};
use fotela_protocol::Op;
use serde_json::json;
use std::collections::BTreeMap;
use std::fs;

const ACTOR: &str = "user:test";
const ONE: &str = "5A1B2C3D-0000-4000-8000-000000000001";
const TWO: &str = "5A1B2C3D-0000-4000-8000-000000000002";
const FULL: VerifyOptions = VerifyOptions { full: true };

fn picture(identifier: &str, payload: &str) -> Vec<u8> {
    jpeg(&JpegSpec {
        date_time_original: Some("2019:06:12 08:31:00"),
        offset_time_original: Some("+08:00"),
        content_identifier: Some(identifier),
        payload: payload.as_bytes(),
        ..Default::default()
    })
}

fn video(identifier: &str, payload: &str) -> Vec<u8> {
    mov(&MovSpec {
        creationdate: Some("2019-06-12T08:31:00+0800"),
        content_identifier: Some(identifier),
        duration_ms: 2_500,
        payload: payload.as_bytes(),
        ..Default::default()
    })
}

/// Import one file, alone, from a folder of its own.
fn import_one(sb: &Sandbox, folder: &str, name: &str, bytes: &[u8]) -> String {
    sb.write(&format!("{folder}/{name}"), bytes);
    sb.open().import("family", &sb.src().join(folder)).unwrap();
    asset_named(sb, name)
}

fn asset_named(sb: &Sandbox, name: &str) -> String {
    for rel in sb.sidecars() {
        let text = fs::read_to_string(sb.data().join("meta/family/assets").join(rel)).unwrap();
        let v: serde_json::Value = serde_json::from_str(&text).unwrap();
        if v["blobs"][0]["original_name"] == name {
            return v["asset_id"].as_str().unwrap().to_owned();
        }
    }
    panic!("no asset was imported as {name}");
}

fn sidecars(sb: &Sandbox) -> BTreeMap<String, Vec<u8>> {
    sb.sidecars()
        .into_iter()
        .map(|rel| {
            let bytes = fs::read(sb.data().join("meta/family/assets").join(&rel)).unwrap();
            (rel, bytes)
        })
        .collect()
}

/// A picture and a video with `id`, different stems, imported apart.
fn apart(sb: &Sandbox, id: &str, n: u32) -> (String, String) {
    let p = import_one(
        sb,
        &format!("p{n}"),
        &format!("IMG_{n}.JPG"),
        &picture(id, &format!("pic {n}")),
    );
    let v = import_one(
        sb,
        &format!("v{n}"),
        &format!("clip_{n}.MOV"),
        &video(id, &format!("vid {n}")),
    );
    (p, v)
}

fn skipped_reasons(report: &PairReport) -> Vec<&str> {
    report.skipped.iter().map(|s| s.reason.as_str()).collect()
}

#[test]
fn a_picture_and_a_video_with_the_same_identifier_become_one_asset() {
    let sb = Sandbox::new();
    let (p, v) = apart(&sb, ONE, 1);
    assert_eq!(sb.asset_ids().len(), 2);

    let mut inst = sb.open();
    let report = inst.pair_live_photos(Some("family"), true).unwrap();
    assert!(report.applied && report.skipped.is_empty(), "{report:?}");
    assert_eq!(report.paired.len(), 1);
    assert_eq!((&report.paired[0].kept, &report.paired[0].absorbed), (&p, &v));
    assert_eq!(report.paired[0].role, "live_video");

    let sidecar: serde_json::Value = {
        let all = sidecars(&sb);
        let kept = all
            .values()
            .find(|b| String::from_utf8_lossy(b).contains(&format!("\"asset_id\": \"{p}\"")))
            .unwrap();
        serde_json::from_slice(kept).unwrap()
    };
    assert_eq!(sidecar["blobs"].as_array().unwrap().len(), 2);
    let report = inst.verify(None, FULL).unwrap();
    assert!(report.ok(), "{report:#?}");
}

#[test]
fn the_same_stem_with_different_identifiers_is_not_paired() {
    let sb = Sandbox::new();
    import_one(&sb, "a", "IMG_7.JPG", &picture(ONE, "pic"));
    import_one(&sb, "b", "IMG_7.MOV", &video(TWO, "vid"));
    let before = sidecars(&sb);

    let report = sb.open().pair_live_photos(None, true).unwrap();
    assert_eq!(
        report,
        PairReport {
            applied: true,
            ..Default::default()
        }
    );
    assert_eq!(sidecars(&sb), before);
}

#[test]
fn three_assets_sharing_an_identifier_are_listed_and_left_alone() {
    let sb = Sandbox::new();
    let (p, v) = apart(&sb, ONE, 1);
    let second = import_one(&sb, "v2", "second.MOV", &video(ONE, "vid 2"));
    let before = sidecars(&sb);

    let report = sb.open().pair_live_photos(None, true).unwrap();
    assert!(report.paired.is_empty(), "{report:?}");
    assert_eq!(skipped_reasons(&report), ["more than two assets carry this identifier"]);
    assert_eq!(report.skipped[0].content_identifier, ONE);
    let mut expected = vec![p, v, second];
    expected.sort();
    assert_eq!(report.skipped[0].assets, expected);
    assert_eq!(sidecars(&sb), before);
}

#[test]
fn two_pictures_and_two_videos_are_left_alone_with_their_reasons() {
    let sb = Sandbox::new();
    import_one(&sb, "a", "one.JPG", &picture(ONE, "pic 1"));
    import_one(&sb, "b", "two.JPG", &picture(ONE, "pic 2"));
    import_one(&sb, "c", "one.MOV", &video(TWO, "vid 1"));
    import_one(&sb, "d", "two.MOV", &video(TWO, "vid 2"));

    let report = sb.open().pair_live_photos(None, true).unwrap();
    assert!(report.paired.is_empty(), "{report:?}");
    assert_eq!(skipped_reasons(&report), ["both are pictures", "both are videos"]);
}

#[test]
fn a_picture_that_already_has_a_video_is_left_alone() {
    let sb = Sandbox::new();
    sb.write("IMG_7.JPG", &picture(ONE, "pic"));
    sb.write("IMG_7.MOV", &video(ONE, "vid"));
    sb.open().import("family", &sb.src()).unwrap();
    assert_eq!(sb.asset_ids().len(), 1, "the import paired them itself");
    import_one(&sb, "other", "extra.MOV", &video(ONE, "another video"));
    let before = sidecars(&sb);

    let report = sb.open().pair_live_photos(None, true).unwrap();
    assert!(report.paired.is_empty(), "{report:?}");
    assert_eq!(skipped_reasons(&report), ["the picture already has a video"]);
    assert_eq!(sidecars(&sb), before);
}

#[test]
fn an_asset_in_the_trash_is_not_paired() {
    let sb = Sandbox::new();
    let (_, v) = apart(&sb, ONE, 1);
    let mut inst = sb.open();
    let trash = Op::parse("asset.trash", &json!({"assets": [v]})).unwrap().unwrap();
    inst.submit("family", trash, None, ACTOR).unwrap();
    let before = sidecars(&sb);

    let report = inst.pair_live_photos(None, true).unwrap();
    assert!(report.paired.is_empty() && report.skipped.is_empty(), "{report:?}");
    assert_eq!(sidecars(&sb), before);
}

#[test]
fn identifiers_differing_only_in_case_are_the_same() {
    let sb = Sandbox::new();
    let (p, v) = (
        import_one(&sb, "a", "IMG_1.JPG", &picture(ONE, "pic")),
        import_one(&sb, "b", "clip.MOV", &video(&ONE.to_lowercase(), "vid")),
    );
    let report = sb.open().pair_live_photos(None, true).unwrap();
    assert_eq!(report.paired.len(), 1, "{report:?}");
    assert_eq!((&report.paired[0].kept, &report.paired[0].absorbed), (&p, &v));
}

#[test]
fn a_dry_run_reports_the_pair_and_writes_nothing() {
    let sb = Sandbox::new();
    let (p, v) = apart(&sb, ONE, 1);
    let before = sidecars(&sb);
    let mut inst = sb.open();
    let dump = inst.dump().unwrap();

    let report = inst.pair_live_photos(None, false).unwrap();
    assert!(!report.applied && report.skipped.is_empty(), "{report:?}");
    assert_eq!(report.paired.len(), 1);
    assert_eq!((&report.paired[0].kept, &report.paired[0].absorbed), (&p, &v));
    assert_eq!(sidecars(&sb), before);
    assert_eq!(inst.dump().unwrap(), dump);
}

#[test]
fn pairing_twice_finds_nothing_the_second_time() {
    let sb = Sandbox::new();
    apart(&sb, ONE, 1);
    apart(&sb, TWO, 2);
    let mut inst = sb.open();
    assert_eq!(inst.pair_live_photos(None, true).unwrap().paired.len(), 2);
    let after = sidecars(&sb);

    let again = inst.pair_live_photos(None, true).unwrap();
    assert_eq!(
        again,
        PairReport {
            applied: true,
            ..Default::default()
        }
    );
    assert_eq!(sidecars(&sb), after);
}

#[test]
fn after_pairing_the_live_index_equals_a_rebuilt_one() {
    let sb = Sandbox::new();
    apart(&sb, ONE, 1);
    apart(&sb, TWO, 2);
    let mut inst: Instance = sb.open();
    inst.pair_live_photos(None, true).unwrap();
    let live = inst.dump().unwrap();
    inst.rebuild_index().unwrap();
    assert_eq!(inst.dump().unwrap(), live);
}

//! One asset with everything the index holds about it (`Viewer::asset`).

use crate::common;
use common::*;
use fotela_core::{MergePair, Viewer};
use fotela_media::testkit::{JpegSpec, photo_jpeg};
use fotela_protocol::Op;
use serde_json::{Value, json};
use std::fs;

const ACTOR: &str = "user:test";

fn viewer(sb: &Sandbox) -> Viewer {
    Viewer::open(&sb.data(), env(700)).unwrap()
}

fn op(name: &str, args: Value) -> Op {
    Op::parse(name, &args).unwrap().unwrap()
}

fn sidecar_of(sb: &Sandbox, rel: &str) -> Value {
    serde_json::from_slice(&fs::read(sb.data().join("meta/family/assets").join(rel)).unwrap()).unwrap()
}

/// The asset imported under `name`: its id and its sidecar's path below `meta/family/assets`.
fn asset_named(sb: &Sandbox, name: &str) -> (String, String) {
    for rel in sb.sidecars() {
        let v = sidecar_of(sb, &rel);
        if v["blobs"][0]["original_name"] == name {
            return (v["asset_id"].as_str().unwrap().to_owned(), rel);
        }
    }
    panic!("no asset was imported as {name}");
}

fn no_nulls(v: &Value) {
    match v {
        Value::Null => panic!("a null"),
        Value::Array(a) => a.iter().for_each(no_nulls),
        Value::Object(o) => o.values().for_each(no_nulls),
        _ => {}
    }
}

#[test]
fn an_asset_answers_everything_the_index_holds() {
    let sb = Sandbox::new();
    // Stored 400 x 200 and turned; taken at 08:00:03 in UTC+8, at 3.99 mm (28 mm in 35 mm terms),
    // f/1.8, 1/120 s, ISO 25 and -2/3 EV.
    let spec = JpegSpec {
        date_time_original: Some("2019:06:04 08:00:03"),
        offset_time_original: Some("+08:00"),
        orientation: Some(6),
        make: Some("Apple"),
        model: Some("iPhone 8"),
        lens_model: Some("iPhone 8 back camera 3.99mm f/1.8"),
        focal_length: Some((399, 100)),
        focal_length_35mm: Some(28),
        f_number: Some((9, 5)),
        exposure_time: Some((1, 120)),
        iso: Some(25),
        exposure_bias: Some((-2, 3)),
        ..Default::default()
    };
    sb.write("beach.jpg", &photo_jpeg(&spec, 400, 200));
    sb.open().import("family", &sb.src()).unwrap();
    let (id, rel) = asset_named(&sb, "beach.jpg");
    let side = sidecar_of(&sb, &rel);
    let inst = sb.open();
    for (name, args) in [
        ("tag.add", json!({"assets": [id], "tag": "Beach"})),
        ("tag.add", json!({"assets": [id], "tag": "alpha"})),
        ("album.create", json!({"album_id": "A2", "title": "Two"})),
        ("album.create", json!({"album_id": "A1", "title": "One"})),
        ("album.add", json!({"album_id": "A2", "assets": [id]})),
        ("album.add", json!({"album_id": "A1", "assets": [id]})),
        ("favorite.set", json!({"assets": [id], "value": true})),
        ("field.set", json!({"asset": id, "name": "title", "value": "Waves"})),
        ("field.set", json!({"asset": id, "name": "description", "value": "A day"})),
        (
            "field.set",
            json!({"asset": id, "name": "gps", "value": {"lat": 12.5, "lon": -45.25}}),
        ),
        ("field.set", json!({"asset": id, "name": "rating", "value": 4})),
    ] {
        inst.submit("family", op(name, args), None, ACTOR).unwrap();
    }
    drop(inst);

    let got = viewer(&sb).asset(&id).unwrap().expect("found");
    let timeline = viewer(&sb).timeline("family", false, None, 10).unwrap();
    let item = &timeline.items[0];
    let blob = &side["blobs"][0];
    let expected = json!({
        "id": id,
        "captured": "2019-06-04T08:00:03",
        "captured_offset_min": 480,
        "sort_ts": 1_559_606_403_000_i64,
        "width": 400,
        "height": 200,
        "imported_at": side["imported_at"],
        "mime": "image/jpeg",
        "name": "beach.jpg",
        "orientation": 6,
        "gps": {"lat": 12.5, "lon": -45.25},
        "camera_make": "Apple",
        "camera_model": "iPhone 8",
        "lens_model": "iPhone 8 back camera 3.99mm f/1.8",
        "focal_length_mm": 3.99,
        "focal_length_35mm": 28,
        "f_number": 1.8,
        "exposure_time": "1/120",
        "iso": 25,
        "exposure_bias_ev": -0.67,
        "title": "Waves",
        "description": "A day",
        "rating": 4,
        "favorite": true,
        "tags": ["alpha", "Beach"],
        "albums": ["A1", "A2"],
        "files": [{
            "role": "primary",
            "mime": "image/jpeg",
            "size": blob["size"],
            "content_hash": blob["content_hash"],
            "name": "beach.jpg",
        }],
        "thumb": item.thumb,
        // 400 × 200 turned a quarter by orientation 6.
        "aspect": 0.5,
        "version": item.version,
    });
    let actual = serde_json::to_value(&got).unwrap();
    assert_eq!(actual, expected);
    assert_eq!(got.captured_offset_min, Some(480));
}

#[test]
fn what_is_not_known_is_left_out() {
    let sb = Sandbox::new();
    sb.write("shot.png", &screenshot(1));
    sb.open().import("family", &sb.src()).unwrap();
    let id = sb.asset_ids().remove(0);
    let got = viewer(&sb).asset(&id).unwrap().unwrap();
    let v = serde_json::to_value(&got).unwrap();
    no_nulls(&v);
    let o = v.as_object().unwrap();
    for k in [
        "captured",
        "captured_offset_min",
        "gps",
        "title",
        "description",
        "rating",
        "camera_make",
        "trashed_at",
        "live_video",
        "duration_ms",
    ] {
        assert!(!o.contains_key(k), "{k} should be absent: {v}");
    }
    assert_eq!(o["favorite"], false);
    assert_eq!(o["tags"], json!([]));
    assert_eq!(o["albums"], json!([]));
}

#[test]
fn a_rating_is_answered_until_it_is_cleared_and_survives_losing_the_index() {
    let sb = Sandbox::new();
    sb.write("a.jpg", &photo(1));
    sb.write("b.jpg", &photo(2));
    sb.open().import("family", &sb.src()).unwrap();
    let (a, b) = (asset_named(&sb, "a.jpg").0, asset_named(&sb, "b.jpg").0);
    let rate = |id: &str, value: u8| op("field.set", json!({"asset": id, "name": "rating", "value": value}));
    let ratings = || {
        let v = viewer(&sb);
        (v.asset(&a).unwrap().unwrap().rating, v.asset(&b).unwrap().unwrap().rating)
    };
    let inst = sb.open();
    inst.submit("family", rate(&a, 4), None, ACTOR).unwrap();
    inst.submit("family", rate(&b, 1), None, ACTOR).unwrap();
    drop(inst);
    assert_eq!(ratings(), (Some(4), Some(1)));

    fs::remove_file(sb.data().join("db/index.db")).unwrap();
    drop(sb.open());
    assert_eq!(ratings(), (Some(4), Some(1)), "rebuilt from the journal");

    sb.open()
        .submit(
            "family",
            op("field.clear", json!({"asset": a, "name": "rating"})),
            None,
            ACTOR,
        )
        .unwrap();
    assert_eq!(ratings(), (None, Some(1)));
    let cleared = serde_json::to_value(viewer(&sb).asset(&a).unwrap().unwrap()).unwrap();
    assert!(!cleared.as_object().unwrap().contains_key("rating"), "{cleared}");

    fs::remove_file(sb.data().join("db/index.db")).unwrap();
    drop(sb.open());
    assert_eq!(ratings(), (None, Some(1)), "a cleared rating stays cleared after a rebuild");
}

#[test]
fn a_trashed_asset_says_when() {
    let sb = Sandbox::new();
    sb.write("a.jpg", &photo(1));
    sb.open().import("family", &sb.src()).unwrap();
    let id = sb.asset_ids().remove(0);
    assert_eq!(viewer(&sb).asset(&id).unwrap().unwrap().trashed_at, None);
    sb.open()
        .submit("family", op("asset.trash", json!({"assets": [id]})), None, ACTOR)
        .unwrap();
    let got = viewer(&sb).asset(&id).unwrap().expect("a trashed asset is answered");
    let at = got.trashed_at.clone().expect("trashed_at");
    assert!(!at.is_empty());
    assert_eq!(serde_json::to_value(&got).unwrap()["trashed_at"], json!(at));
}

#[test]
fn a_merged_id_answers_the_kept_asset() {
    let sb = Sandbox::new();
    sb.write("a/picture.jpg", &photo(1));
    sb.write("b/clip.mov", &live_video(1));
    sb.open().import("family", &sb.src()).unwrap();
    let (picture, _) = asset_named(&sb, "picture.jpg");
    let (video, _) = asset_named(&sb, "clip.mov");
    let alone = viewer(&sb).asset(&picture).unwrap().unwrap();
    assert!(!alone.live_video && alone.files.len() == 1);
    sb.open()
        .merge(
            "family",
            &[MergePair {
                kept: picture.clone(),
                absorbed: video.clone(),
            }],
            true,
        )
        .unwrap();
    let v = viewer(&sb);
    let by_old = v.asset(&video).unwrap().expect("the alias answers");
    assert_eq!(by_old, v.asset(&picture).unwrap().unwrap());
    assert_eq!(by_old.id, picture);
    assert!(by_old.live_video);
    assert_eq!(by_old.files.len(), 2);
    assert_eq!(by_old.files[0].role, "primary");
    assert_eq!(by_old.files[1].role, "live_video");
    assert_eq!(serde_json::to_value(&by_old).unwrap()["live_video"], json!(true));
}

#[test]
fn an_asset_without_a_primary_file_is_not_found() {
    let sb = Sandbox::new();
    sb.write("a.jpg", &photo(1));
    sb.open().import("family", &sb.src()).unwrap();
    let id = sb.asset_ids().remove(0);
    assert!(viewer(&sb).asset(&id).unwrap().is_some());
    {
        let ix = fotela_index::Index::open(&fotela_index::IndexFile::plain(sb.data().join("db/index.db")), false)
            .unwrap()
            .unwrap();
        let n = ix
            .conn()
            .execute("DELETE FROM blob WHERE asset_id = ?1 AND role = 'primary'", [&id])
            .unwrap();
        assert_eq!(n, 1);
    }
    assert_eq!(viewer(&sb).asset(&id).unwrap(), None);
}

#[test]
fn the_fields_shared_with_the_timeline_are_the_same() {
    let sb = Sandbox::new();
    sb.write("a.jpg", &photo(1));
    sb.write("b.jpg", &photo(2));
    sb.write("IMG_7.HEIC", &photo(100));
    sb.write("IMG_7.MOV", &live_video(100));
    sb.write("clip.mov", &long_video(1));
    sb.write("shot.png", &screenshot(1));
    sb.open().import("family", &sb.src()).unwrap();
    let v = viewer(&sb);
    let mut seen = 0;
    for undated in [false, true] {
        for item in v.timeline("family", undated, None, 100).unwrap().items {
            let d = v.asset(&item.id).unwrap().expect("every listed asset has a detail");
            assert_eq!(d.id, item.id);
            assert_eq!(d.captured, item.captured, "{}", item.id);
            assert_eq!(d.mime, item.mime);
            assert_eq!(d.duration_ms, item.duration_ms);
            assert_eq!(d.name, item.name);
            assert_eq!(d.live_video, item.live_video);
            assert_eq!(d.thumb, item.thumb);
            assert_eq!(d.version, item.version);
            seen += 1;
        }
    }
    assert!(seen >= 5, "{seen}");
    assert!(
        v.timeline("family", false, None, 100)
            .unwrap()
            .items
            .iter()
            .any(|i| i.live_video)
    );
}

#[test]
fn no_answer_names_a_locator() {
    let sb = Sandbox::new();
    sb.write("a/picture.jpg", &photo(1));
    sb.write("b/clip.mov", &live_video(1));
    sb.write("c.png", &screenshot(1));
    sb.open().import("family", &sb.src()).unwrap();
    let (picture, _) = asset_named(&sb, "picture.jpg");
    let (video, _) = asset_named(&sb, "clip.mov");
    sb.open()
        .merge(
            "family",
            &[MergePair {
                kept: picture,
                absorbed: video,
            }],
            true,
        )
        .unwrap();
    let v = viewer(&sb);
    let mut checked = 0;
    for rel in sb.sidecars() {
        let side = sidecar_of(&sb, &rel);
        let Some(id) = side["asset_id"].as_str() else { continue };
        let Some(d) = v.asset(id).unwrap() else { continue };
        let text = serde_json::to_string(&d).unwrap();
        assert!(!text.contains(&rel), "{text} names {rel}");
        for b in side["blobs"].as_array().into_iter().flatten() {
            let loc = b["locator"].as_str().unwrap();
            assert!(!loc.is_empty() && !text.contains(loc), "{text} names {loc}");
            checked += 1;
        }
    }
    assert_eq!(checked, 3);
}

#[test]
fn an_id_that_is_not_one_is_not_found() {
    let sb = Sandbox::new();
    sb.write("a.jpg", &photo(1));
    sb.open().import("family", &sb.src()).unwrap();
    let v = viewer(&sb);
    for id in ["", &"x".repeat(5000), "../x", "a'b", "%", "01ARZ3NDEKTSV4RRFFQ69G5FAV"] {
        assert_eq!(v.asset(id).unwrap(), None, "{id:?}");
    }
}

#[test]
fn the_query_reads_exactly_the_id_given_and_only_in_the_library_given() {
    let sb = Sandbox::new();
    sb.write("a/picture.jpg", &photo(1));
    sb.write("b/clip.mov", &live_video(1));
    let mut inst = sb.open();
    inst.import("family", &sb.src()).unwrap();
    let other = inst.create_library("trips", None).unwrap().library_id;
    let (kept, _) = asset_named(&sb, "picture.jpg");
    let (absorbed, _) = asset_named(&sb, "clip.mov");
    let pair = MergePair {
        kept: kept.clone(),
        absorbed: absorbed.clone(),
    };
    inst.merge("family", &[pair], true).unwrap();
    let ix = fotela_index::Index::open_read_only(&fotela_index::IndexFile::plain(sb.data().join("db/index.db")))
        .unwrap()
        .unwrap();
    let family = fotela_index::asset_library(ix.conn(), &kept).unwrap().unwrap();
    let found = |lib, id: &str| fotela_index::asset_detail(ix.conn(), lib, id).unwrap().is_some();
    assert!(found(&family, &kept));
    assert!(!found(&family, &absorbed), "no alias is followed");
    assert!(!found(&other, &kept), "another library's asset");
}

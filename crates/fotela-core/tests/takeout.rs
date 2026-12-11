//! Reading a Takeout folder into a library: what is recorded, what is kept,
//! and that nothing is written without being asked.

use crate::common;
use common::*;
use fotela_core::Viewer;
use fotela_core::takeout::{self, TIME_ZONE_UNKNOWN, TakeoutReport};
use fotela_index::AssetValues;
use fotela_media::testkit::{JpegSpec, jpeg};
use fotela_protocol::Op;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

fn photo(date: Option<&str>, payload: &[u8]) -> Vec<u8> {
    jpeg(&JpegSpec {
        date_time_original: date,
        payload,
        ..Default::default()
    })
}

/// A sidecar the way Google writes it. A zero `lat` and `lon` is "no place".
fn sidecar(title: &str, description: &str, taken: i64, created: i64, place: (f64, f64), favorited: bool) -> String {
    format!(
        r#"{{"title":"{title}","description":"{description}","favorited":{favorited},"creationTime":{{"timestamp":"{created}"}},"photoTakenTime":{{"timestamp":"{taken}"}},"geoData":{{"latitude":{},"longitude":{}}}}}"#,
        place.0, place.1
    )
}

fn plain(title: &str, taken: i64) -> String {
    sidecar(title, "", taken, 1_500_000_000, (0.0, 0.0), false)
}

fn takeout_dir(sb: &Sandbox) -> PathBuf {
    sb.dir.path().join("takeout")
}

fn put(sb: &Sandbox, rel: &str, bytes: &[u8]) {
    let path = takeout_dir(sb).join(rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, bytes).unwrap();
}

fn import(sb: &Sandbox) {
    sb.open().import("family", &sb.src()).unwrap();
}

fn go(sb: &Sandbox, apply: bool) -> TakeoutReport {
    let inst = sb.open();
    takeout::run(&inst, "family", &takeout_dir(sb), apply).unwrap()
}

fn db(sb: &Sandbox) -> rusqlite::Connection {
    rusqlite::Connection::open_with_flags(sb.data().join("db/index.db"), rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap()
}

fn asset_id(sb: &Sandbox, name: &str) -> String {
    db(sb)
        .query_row("SELECT DISTINCT asset_id FROM blob WHERE original_name = ?1", [name], |r| {
            r.get(0)
        })
        .unwrap()
}

fn values(sb: &Sandbox, name: &str) -> AssetValues {
    let id = asset_id(sb, name);
    fotela_index::asset_values(&db(sb), &id).unwrap().unwrap()
}

fn journal(sb: &Sandbox) -> BTreeMap<String, Vec<u8>> {
    let dir = sb.data().join("meta/family/journal");
    list(&dir)
        .into_iter()
        .map(|f| {
            let bytes = std::fs::read(dir.join(&f)).unwrap();
            (f, bytes)
        })
        .collect()
}

fn records(sb: &Sandbox) -> usize {
    journal(sb).values().map(|b| b.iter().filter(|c| **c == b'\n').count()).sum()
}

fn timeline(sb: &Sandbox, undated: bool) -> String {
    let viewer = Viewer::open(&sb.data(), env(500)).unwrap();
    serde_json::to_string(&viewer.timeline("family", undated, None, 100).unwrap()).unwrap()
}

fn tree(root: &Path) -> BTreeMap<String, Vec<u8>> {
    walkdir::WalkDir::new(root)
        .into_iter()
        .map(Result::unwrap)
        .filter(|e| e.file_type().is_file())
        .map(|e| {
            let rel = e.path().strip_prefix(root).unwrap().to_string_lossy().into_owned();
            (rel, std::fs::read(e.path()).unwrap())
        })
        .collect()
}

#[test]
fn a_dry_run_records_nothing() {
    let sb = Sandbox::new();
    for (i, name) in ["a.jpg", "b.jpg", "c.jpg"].iter().enumerate() {
        let bytes = photo(None, name.as_bytes());
        sb.write(name, &bytes);
        put(&sb, name, &bytes);
        put(
            &sb,
            &format!("{name}.json"),
            plain(name, 1_436_036_400 + i as i64 * 100).as_bytes(),
        );
    }
    import(&sb);
    let before = (journal(&sb), timeline(&sb, true), timeline(&sb, false));
    let report = go(&sb, false);
    assert!(!report.applied);
    assert_eq!(report.captured.recorded, 3);
    assert_eq!((journal(&sb), timeline(&sb, true), timeline(&sb, false)), before);
}

#[test]
fn an_undated_asset_gets_google_s_time_as_utc_and_the_flag() {
    let sb = Sandbox::new();
    let bytes = photo(None, b"u");
    sb.write("a.jpg", &bytes);
    put(&sb, "a.jpg", &bytes);
    put(&sb, "a.jpg.json", plain("a.jpg", 1_436_036_400).as_bytes());
    import(&sb);
    assert!(values(&sb, "a.jpg").captured_local.is_none());

    let report = go(&sb, true);
    assert!(report.applied);
    let v = values(&sb, "a.jpg");
    assert_eq!(v.captured_local.as_deref(), Some("2015-07-04T19:00:00"));
    assert_eq!(v.captured_offset, Some(0));
    assert!(v.tags.contains(&TIME_ZONE_UNKNOWN.to_owned()));
    assert!(timeline(&sb, false).contains("2015-07-04T19:00:00"));
    assert!(!timeline(&sb, true).contains("a.jpg"));
}

#[test]
fn google_s_upload_time_is_not_a_capture_time() {
    let sb = Sandbox::new();
    let bytes = photo(None, b"u");
    sb.write("a.jpg", &bytes);
    put(&sb, "a.jpg", &bytes);
    put(
        &sb,
        "a.jpg.json",
        sidecar("a.jpg", "", 1_500_000_000, 1_500_000_000, (0.0, 0.0), false).as_bytes(),
    );
    import(&sb);
    let report = go(&sb, true);
    assert_eq!(report.captured.upload_time, 1);
    assert_eq!(report.captured.recorded, 0);
    assert!(values(&sb, "a.jpg").captured_local.is_none());
    assert!(timeline(&sb, true).contains("a.jpg"));
}

#[test]
fn a_taken_time_within_a_day_of_the_upload_is_recorded_and_marked() {
    let sb = Sandbox::new();
    let near = photo(None, b"near");
    let far = photo(None, b"far");
    for (name, bytes) in [("near.jpg", &near), ("far.jpg", &far)] {
        sb.write(name, bytes);
        put(&sb, name, bytes);
    }
    // An hour before the upload, as in a scanning session; and a year before.
    put(
        &sb,
        "near.jpg.json",
        sidecar("near.jpg", "", 1_500_000_000 - 3_600, 1_500_000_000, (0.0, 0.0), false).as_bytes(),
    );
    put(
        &sb,
        "far.jpg.json",
        sidecar("far.jpg", "", 1_500_000_000 - 365 * 86_400, 1_500_000_000, (0.0, 0.0), false).as_bytes(),
    );
    import(&sb);
    let report = go(&sb, true);
    assert_eq!((report.captured.recorded, report.captured.near_upload), (2, 1));
    let near = values(&sb, "near.jpg");
    assert!(near.captured_local.is_some());
    assert_eq!(near.tags, vec!["date near upload".to_owned(), "time zone unknown".to_owned()]);
    let far = values(&sb, "far.jpg");
    assert!(far.captured_local.is_some());
    assert_eq!(far.tags, vec!["time zone unknown".to_owned()]);
}

#[test]
fn what_the_camera_recorded_is_kept() {
    let sb = Sandbox::new();
    let bytes = jpeg(&JpegSpec {
        date_time_original: Some("2015:07:04 12:00:00"),
        gps: Some((10.0, 20.0)),
        payload: b"cam",
        ..Default::default()
    });
    sb.write("a.jpg", &bytes);
    put(&sb, "a.jpg", &bytes);
    put(
        &sb,
        "a.jpg.json",
        sidecar("a.jpg", "", 1_300_000_000, 1_500_000_000, (40.0, -74.0), false).as_bytes(),
    );
    import(&sb);
    let report = go(&sb, true);
    assert_eq!(report.captured.already_had, 1);
    assert_eq!(report.captured.recorded, 0);
    assert_eq!(report.place.already_had, 1);
    let v = values(&sb, "a.jpg");
    assert_eq!(v.captured_local.as_deref(), Some("2015-07-04T12:00:00"));
    assert!(!v.tags.contains(&TIME_ZONE_UNKNOWN.to_owned()));
}

#[test]
fn same_name_other_content_is_not_matched() {
    let sb = Sandbox::new();
    sb.write("a.jpg", &photo(None, b"aaaa"));
    put(&sb, "a.jpg", &photo(None, b"bbbb"));
    put(&sb, "a.jpg.json", plain("a.jpg", 1_436_036_400).as_bytes());
    import(&sb);
    let before = journal(&sb);
    let report = go(&sb, true);
    assert_eq!(report.different_content, 1);
    assert_eq!(report.matched, 0);
    assert_eq!(report.captured.recorded, 0);
    assert_eq!(journal(&sb), before);
}

#[test]
fn a_file_not_in_the_library_is_not_hashed() {
    let sb = Sandbox::new();
    sb.write("a.jpg", &photo(None, b"aaaa"));
    put(&sb, "other.jpg", &photo(None, b"aaaa"));
    put(&sb, "other.jpg.json", plain("other.jpg", 1_436_036_400).as_bytes());
    import(&sb);
    let report = go(&sb, true);
    assert_eq!(report.media_files, 1);
    assert_eq!(report.not_in_library, 1);
    assert_eq!(report.matched, 0);
}

#[test]
fn each_naming_convention_finds_its_sidecar_end_to_end() {
    let sb = Sandbox::new();
    let files = [
        ("a.jpg", "a.jpg.json", "desc a"),
        ("b(1).jpg", "b.jpg(1).json", "desc b"),
        ("c.jpg", "c.jpg.json", "desc c"),
        ("d.jpg", "d.jpg.supplemental-metadata.json", "desc d"),
    ];
    for (media, side, description) in files {
        let bytes = photo(Some("2015:07:04 12:00:00"), media.as_bytes());
        sb.write(media, &bytes);
        put(&sb, media, &bytes);
        let title = media.to_owned();
        put(
            &sb,
            side,
            sidecar(&title, description, 1_436_036_400, 1_500_000_000, (0.0, 0.0), false).as_bytes(),
        );
    }
    let edited = photo(Some("2015:07:04 12:00:00"), b"c-edited");
    sb.write("c-edited.jpg", &edited);
    put(&sb, "c-edited.jpg", &edited);
    import(&sb);
    let report = go(&sb, true);
    assert_eq!(report.no_sidecar, 0);
    assert_eq!(report.description.recorded, 5);
    for (media, _, description) in files {
        assert_eq!(values(&sb, media).description.as_deref(), Some(description), "{media}");
    }
    assert_eq!(values(&sb, "c-edited.jpg").description.as_deref(), Some("desc c"));
}

#[test]
fn description_place_and_favourite_fill_only_what_is_missing() {
    let sb = Sandbox::new();
    for name in ["full.jpg", "fav.jpg", "desc.jpg", "zero.jpg"] {
        let bytes = photo(Some("2015:07:04 12:00:00"), name.as_bytes());
        sb.write(name, &bytes);
        put(&sb, name, &bytes);
    }
    put(
        &sb,
        "full.jpg.json",
        sidecar("full.jpg", "the beach", 1_436_036_400, 1, (40.5, -74.5), true).as_bytes(),
    );
    put(&sb, "fav.jpg.json", plain("fav.jpg", 1_436_036_400).as_bytes());
    put(
        &sb,
        "desc.jpg.json",
        sidecar("desc.jpg", "from google", 1_436_036_400, 1, (0.0, 0.0), false).as_bytes(),
    );
    put(&sb, "zero.jpg.json", plain("zero.jpg", 1_436_036_400).as_bytes());
    import(&sb);
    {
        let inst = sb.open();
        let fav = Op::FavoriteSet {
            assets: vec![asset_id(&sb, "fav.jpg")],
            value: true,
        };
        inst.submit("family", fav, None, "user:test").unwrap();
        let desc = Op::FieldSet {
            asset: asset_id(&sb, "desc.jpg"),
            name: "description".into(),
            value: serde_json::json!("mine"),
        };
        inst.submit("family", desc, None, "user:test").unwrap();
    }
    go(&sb, true);

    let full = values(&sb, "full.jpg");
    assert_eq!(full.description.as_deref(), Some("the beach"));
    assert!(full.has_place);
    assert!(full.favorite);
    assert!(values(&sb, "fav.jpg").favorite);
    assert_eq!(values(&sb, "desc.jpg").description.as_deref(), Some("mine"));
    let zero = values(&sb, "zero.jpg");
    assert!(!zero.has_place);
    assert!(!zero.favorite);
}

#[test]
fn an_asset_is_decided_once_by_the_first_copy_in_path_order() {
    let sb = Sandbox::new();
    let bytes = photo(Some("2015:07:04 12:00:00"), b"x");
    sb.write("x.jpg", &bytes);
    for (dir, description) in [("Photos from 2015", "year"), ("Album", "album")] {
        put(&sb, &format!("{dir}/x.jpg"), &bytes);
        put(
            &sb,
            &format!("{dir}/x.jpg.json"),
            sidecar("x.jpg", description, 1_436_036_400, 1, (0.0, 0.0), false).as_bytes(),
        );
    }
    import(&sb);
    let report = go(&sb, true);
    assert_eq!(report.already_decided, 1);
    assert_eq!(report.matched, 2);
    assert_eq!(values(&sb, "x.jpg").description.as_deref(), Some("album"));
}

#[test]
fn running_again_records_nothing() {
    let sb = Sandbox::new();
    let bytes = photo(None, b"u");
    sb.write("a.jpg", &bytes);
    put(&sb, "a.jpg", &bytes);
    put(
        &sb,
        "a.jpg.json",
        sidecar("a.jpg", "hello", 1_436_036_400, 1, (40.0, 10.0), true).as_bytes(),
    );
    import(&sb);
    let first = go(&sb, true);
    assert_eq!(first.captured.recorded, 1);
    let before = journal(&sb);
    let count = records(&sb);
    let second = go(&sb, true);
    for counts in [&second.captured, &second.description, &second.place, &second.favorite] {
        assert_eq!(counts.recorded, 0);
    }
    assert_eq!(journal(&sb), before);
    assert_eq!(records(&sb), count);
}

#[test]
fn an_interrupted_run_is_completed_by_the_next() {
    let sb = Sandbox::new();
    let bytes = photo(None, b"u");
    sb.write("a.jpg", &bytes);
    put(&sb, "a.jpg", &bytes);
    put(&sb, "a.jpg.json", plain("a.jpg", 1_436_036_400).as_bytes());
    import(&sb);
    {
        let inst = sb.open();
        let tag = Op::TagAdd {
            assets: vec![asset_id(&sb, "a.jpg")],
            tag: TIME_ZONE_UNKNOWN.into(),
        };
        inst.submit("family", tag, None, "takeout").unwrap();
    }
    assert!(values(&sb, "a.jpg").captured_local.is_none());
    let report = go(&sb, true);
    assert_eq!(report.captured.recorded, 1);
    let v = values(&sb, "a.jpg");
    assert_eq!(v.captured_local.as_deref(), Some("2015-07-04T19:00:00"));
    assert_eq!(v.tags.iter().filter(|t| *t == TIME_ZONE_UNKNOWN).count(), 1);
}

#[test]
fn the_takeout_folder_is_left_as_it_was() {
    let sb = Sandbox::new();
    let bytes = photo(None, b"u");
    sb.write("a.jpg", &bytes);
    put(&sb, "Photos/a.jpg", &bytes);
    put(&sb, "Photos/a.jpg.json", plain("a.jpg", 1_436_036_400).as_bytes());
    import(&sb);
    let before = tree(&takeout_dir(&sb));
    go(&sb, true);
    assert_eq!(tree(&takeout_dir(&sb)), before);
}

#[test]
fn the_report_suggests_each_month_s_offset() {
    let sb = Sandbox::new();
    let files: [(&str, Option<&str>, i64); 6] = [
        ("j1.jpg", Some("2015:07:04 08:00:00"), 1_436_011_200),
        ("j2.jpg", Some("2015:07:10 09:00:00"), 1_436_533_200),
        ("w1.jpg", Some("2015:01:10 09:00:00"), 1_420_898_400),
        ("u1.jpg", None, 1_436_036_400),
        ("u2.jpg", None, 1_436_540_400),
        ("u3.jpg", None, 1_426_420_800),
    ];
    for (name, date, taken) in files {
        let bytes = photo(date, name.as_bytes());
        sb.write(name, &bytes);
        put(&sb, name, &bytes);
        put(&sb, &format!("{name}.json"), plain(name, taken).as_bytes());
    }
    import(&sb);
    let report = go(&sb, false);
    let hints: Vec<_> = report
        .months
        .iter()
        .map(|m| (m.month.as_str(), m.tagged, m.offset_min, m.based_on, m.from_month.as_deref()))
        .collect();
    assert_eq!(
        hints,
        vec![
            ("2015-03", 1, Some(-300), 1, Some("2015-01")),
            ("2015-07", 2, Some(-240), 2, None),
        ]
    );
}

//! Looking a position up in a border file (`Borders`), and the names beside a photo's position.

use crate::common;
use common::*;
use fotela_core::{Borders, Changes, Instance, Landmarks, Looked, PlaceName, Placed, Viewer};
use fotela_media::testkit::{JpegSpec, photo_jpeg};
use rusqlite::{Connection, params};
use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/places").join(name)
}

fn small(n: u32) -> Borders {
    Borders::open(&fixture(&format!("small.{n}.db"))).unwrap()
}

/// The town's area, the region and the country found for a position in `small.1.db`.
fn found(lat: f64, lon: f64) -> (Option<i64>, Option<i64>, Option<i64>) {
    let p = small(1).find(lat, lon).unwrap();
    (p.town, p.region, p.country)
}

/// A line of a points file: the position and what is found there.
fn point(columns: &[&str]) -> (f64, f64, [Option<i64>; 3]) {
    let id = |s: &str| (s != "-").then(|| s.parse().unwrap());
    let lat = columns[0].parse().unwrap();
    let lon = columns[1].parse().unwrap();
    (lat, lon, [id(columns[2]), id(columns[3]), id(columns[4])])
}

fn label(borders: &Borders, placed: &Placed) -> String {
    let Some(place) = borders.place(placed).unwrap() else {
        return "-".to_owned();
    };
    let parts = [place.town, place.region, place.country];
    let called: Vec<String> = parts.into_iter().flatten().map(|p| p.en.unwrap_or(p.name)).collect();
    called.join(", ")
}

#[test]
fn every_point_of_the_small_file_is_found_as_the_script_finds_it() {
    let borders = small(1);
    assert_eq!((borders.id(), borders.release()), ("small.1", "none"));
    let points = fs::read_to_string(fixture("small.tsv")).unwrap();
    assert!(points.lines().count() > 20);
    for line in points.lines() {
        let columns: Vec<&str> = line.split('\t').collect();
        let (lat, lon, ids) = point(&columns);
        let placed = borders.find(lat, lon).unwrap();
        assert_eq!(placed.file, "small.1");
        assert_eq!([placed.town, placed.region, placed.country], ids, "{line}");
        assert_eq!(label(&borders, &placed), columns[5], "{line}");
    }
}

#[test]
fn a_point_in_a_hole_is_not_in_the_area() {
    assert_eq!(found(50.67, 10.2), (None, Some(1), Some(1)));
}

#[test]
fn a_point_on_the_shore_takes_a_town_and_not_the_nearer_region() {
    assert_eq!(found(51.0018, 10.55), (Some(6), Some(1), Some(1)));
}

#[test]
fn a_point_in_a_region_but_no_town_takes_a_town_within_500_metres() {
    assert_eq!(found(50.8, 10.3041), (Some(3), Some(1), Some(1)));
}

#[test]
fn town_region_and_country_are_never_of_two_countries() {
    assert_eq!(found(50.62, 10.998), (Some(11), Some(2), Some(2)));
}

#[test]
fn a_point_at_sea_has_no_name() {
    assert_eq!(found(0.0, 0.0), (None, None, None));
    let borders = small(1);
    assert_eq!(borders.place(&borders.find(0.0, 0.0).unwrap()).unwrap(), None);
    for (lat, lon) in [(f64::NAN, 10.2), (50.62, f64::INFINITY), (90.5, 10.2), (50.62, -180.5)] {
        assert_eq!(found(lat, lon), (None, None, None), "{lat} {lon}");
    }
}

#[test]
fn an_area_across_the_date_line_holds_its_points() {
    assert_eq!(found(-16.95, 179.95), (Some(14), None, Some(1)));
    assert_eq!(found(-16.95, -179.95), (Some(14), None, Some(1)));
}

/// A copy of `small.1.db` in `dir`, changed by `sql`.
fn changed(dir: &Path, sql: &str, blob: Option<&[u8]>) -> PathBuf {
    let path = dir.join("changed.db");
    fs::copy(fixture("small.1.db"), &path).unwrap();
    let db = Connection::open(&path).unwrap();
    match blob {
        Some(blob) => db.execute(sql, params![blob]).unwrap(),
        None => db.execute(sql, []).unwrap(),
    };
    path
}

#[test]
fn a_file_that_is_damaged_is_refused_with_a_reason() {
    let dir = tempfile::tempdir().unwrap();
    let whole = fs::read(fixture("small.1.db")).unwrap();
    let random: Vec<u8> = (0..4096u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8).collect();
    let refused = |path: &Path| {
        let why = Borders::open(path).expect_err("a damaged file was opened");
        assert!(!why.is_empty());
        assert!(!why.contains(dir.path().to_str().unwrap()), "{why}");
        why
    };
    for (name, bytes) in [("random", &random[..]), ("empty", &[]), ("half", &whole[..whole.len() / 2])] {
        let path = dir.path().join(name);
        fs::write(&path, bytes).unwrap();
        refused(&path);
    }
    refused(&dir.path().join("absent"));
    let path = changed(dir.path(), "PRAGMA user_version = 2", None);
    assert_eq!(refused(&path), "it is of another format");
    let path = changed(dir.path(), "DELETE FROM about WHERE key = 'release'", None);
    refused(&path);
    let path = changed(dir.path(), "DROP TABLE region", None);
    refused(&path);
}

/// The number as an outline holds it.
fn packed(mut n: u64) -> Vec<u8> {
    let mut out = Vec::new();
    while n > 127 {
        out.push((n & 127) as u8 | 128);
        n >>= 7;
    }
    out.push(n as u8);
    out
}

#[test]
fn an_outline_that_is_damaged_is_an_error_and_no_panic() {
    let dir = tempfile::tempdir().unwrap();
    let set = "UPDATE area SET outline = ?1 WHERE id = 3";
    let lookup = |blob: &[u8]| {
        let path = changed(dir.path(), set, Some(blob));
        Borders::open(&path).unwrap().find(50.62, 10.2)
    };
    let past_63_bits = [[0xff; 10].as_slice(), &[1]].concat();
    // One point, whose first step has a bit past the 63rd.
    let bits_past_63 = [[1].as_slice(), &[0x80; 9], &[2, 0]].concat();
    for (what, blob) in [
        ("ends in a count", vec![0x80]),
        ("ends in a point", vec![1, 2, 0x80]),
        ("more points than bytes", vec![0x7f]),
        ("more points than memory", packed(u64::MAX)),
        ("a number too long", past_63_bits),
        ("bits that do not fit", bits_past_63),
    ] {
        assert!(lookup(&blob).is_err(), "{what}");
    }
    // Steps that leave the range of a whole number wrap round.
    let far = packed(u64::MAX - 1);
    let wraps = [packed(2), far.clone(), far.clone(), far.clone(), far].concat();
    assert!(lookup(&wraps).is_ok());
}

/// A library with `harbour.jpg`, taken in Harbour, and `nowhere.jpg`, which says no position.
fn with_photos() -> Sandbox {
    let sb = Sandbox::new();
    let there = JpegSpec {
        gps: Some((50.62, 10.2)),
        ..Default::default()
    };
    sb.write("harbour.jpg", &photo_jpeg(&there, 40, 20));
    sb.write("nowhere.jpg", &photo_jpeg(&JpegSpec::default(), 42, 20));
    sb.open().import("family", &sb.src()).unwrap();
    sb
}

/// Looks up in the viewer's file what was not looked up in it yet, and stores it.
fn look_up(inst: &Instance, viewer: &Viewer) {
    let borders = viewer.places().unwrap();
    let positions = viewer
        .reader()
        .unwrap()
        .positions_to_look(Looked::Places, borders.id(), "", 100)
        .unwrap();
    let found: Vec<_> = positions
        .into_iter()
        .map(|at| {
            let placed = borders.find(at.lat, at.lon).unwrap();
            (at, placed)
        })
        .collect();
    assert_eq!(found.len(), 1);
    inst.places_put(&found).unwrap();
}

/// The photo with a position and the one without, by id.
fn ids(sb: &Sandbox, viewer: &Viewer) -> (String, String) {
    let (mut with, mut without): (Vec<_>, Vec<_>) = sb
        .sidecars()
        .iter()
        .map(|rel| {
            let v: Value = serde_json::from_slice(sb.sidecar(rel).as_bytes()).unwrap();
            v["asset_id"].as_str().unwrap().to_owned()
        })
        .partition(|id| viewer.asset(id).unwrap().unwrap().gps.is_some());
    (with.remove(0), without.remove(0))
}

fn detail(viewer: &Viewer, id: &str) -> Value {
    serde_json::to_value(viewer.asset(id).unwrap().unwrap()).unwrap()
}

#[test]
fn a_photo_with_a_position_has_its_place_beside_it() {
    let sb = with_photos();
    let inst = sb.open();
    let viewer = Viewer::beside(&inst).unwrap();
    let (with, without) = ids(&sb, &viewer);
    assert!(viewer.places().is_none());
    assert!(viewer.replace_places(Some(small(1))));
    let reader = viewer.reader().unwrap();
    assert_eq!(reader.positions_to_look_count(Looked::Places, "small.1").unwrap(), 1);
    assert!(!reader.has_looked(Looked::Places).unwrap());
    assert!(detail(&viewer, &with).get("place").is_none(), "not looked up yet");

    look_up(&inst, &viewer);
    assert!(reader.has_looked(Looked::Places).unwrap());
    assert_eq!(reader.positions_to_look_count(Looked::Places, "small.1").unwrap(), 0);
    assert_eq!(
        detail(&viewer, &with)["place"],
        json!({
            "town": {"name": "Hafen", "en": "Harbour", "zh": "港城"},
            "region": {"name": "Upper Westland", "zh": "上西区"},
            "country": {"name": "Westland", "zh": "西国"},
        })
    );
    assert!(detail(&viewer, &without).get("place").is_none());

    assert!(viewer.replace_places(None));
    assert!(detail(&viewer, &with).get("place").is_none());
    assert!(detail(&viewer, &with).get("gps").is_some());
}

/// Reads the feed to its end: the assets that came, by id, and moves `position` on.
fn follow(viewer: &Viewer, position: &mut Option<String>) -> Vec<(String, Value)> {
    let mut came = Vec::new();
    loop {
        let Changes::Page(page) = viewer.changes("family", position.as_deref(), 1, "v1").unwrap() else {
            panic!("told to start over");
        };
        for change in page.changes {
            let entry = serde_json::to_value(&change).unwrap();
            came.push((change.id, entry["asset"].clone()));
        }
        *position = Some(page.position);
        if !page.more {
            return came;
        }
    }
}

#[test]
fn following_the_feed_gives_the_names_the_detail_has() {
    let sb = with_photos();
    let inst = sb.open();
    let viewer = Viewer::beside(&inst).unwrap();
    let (with, _) = ids(&sb, &viewer);
    let mut position = None;
    assert_eq!(follow(&viewer, &mut position).len(), 2);

    for (n, called) in [(1, "Harbour"), (2, "New Harbour")] {
        assert!(viewer.replace_places(Some(small(n))));
        look_up(&inst, &viewer);
        let came = follow(&viewer, &mut position);
        assert_eq!(came.len(), 1);
        assert_eq!(came[0].0, with);
        assert_eq!(came[0].1["place"]["town"]["en"], called);
        assert_eq!(came[0].1["place"], detail(&viewer, &with)["place"]);
    }

    assert!(viewer.replace_places(None));
    assert_eq!(inst.looked_clear(Looked::Places, 100).unwrap(), 1);
    let came = follow(&viewer, &mut position);
    assert_eq!(came.len(), 1);
    assert_eq!(came[0].0, with);
    assert_eq!(came[0].1["id"], with.as_str());
    assert!(came[0].1.get("place").is_none());
}

#[test]
fn names_of_another_file_are_not_shown() {
    let sb = with_photos();
    let inst = sb.open();
    let viewer = Viewer::beside(&inst).unwrap();
    let (with, _) = ids(&sb, &viewer);
    viewer.replace_places(Some(small(1)));
    look_up(&inst, &viewer);
    assert!(detail(&viewer, &with).get("place").is_some());

    viewer.replace_places(Some(small(2)));
    assert!(detail(&viewer, &with).get("place").is_none());
    look_up(&inst, &viewer);
    assert_eq!(detail(&viewer, &with)["place"]["town"]["en"], "New Harbour");
}

#[test]
fn the_published_file_is_read_as_the_script_reads_it() {
    let (file, points) = (
        std::env::var_os("FOTELA_PLACES_FILE"),
        std::env::var_os("FOTELA_PLACES_POINTS"),
    );
    let (Some(file), Some(points)) = (file, points) else {
        eprintln!("NOT TESTED: the published border file (set FOTELA_PLACES_FILE and FOTELA_PLACES_POINTS)");
        return;
    };
    let borders = Borders::open(Path::new(&file)).unwrap();
    let points = fs::read_to_string(points).unwrap();
    let mut other = Vec::new();
    for (n, line) in points.lines().enumerate() {
        let columns: Vec<&str> = line.split('\t').collect();
        let (lat, lon, ids) = point(&columns);
        let placed = borders.find(lat, lon).unwrap();
        borders.place(&placed).unwrap();
        if [placed.town, placed.region, placed.country] != ids {
            other.push(n + 1);
        }
    }
    let count = points.lines().count();
    eprintln!("{count} points looked up in {}", borders.id());
    assert!(count > 0);
    assert!(
        other.is_empty(),
        "{} points differ, first at lines {:?}",
        other.len(),
        &other[..other.len().min(20)]
    );
}

fn marks(n: u32) -> Landmarks {
    Landmarks::open(&fixture(&format!("landmarks.{n}.db"))).unwrap()
}

/// The English names of the landmark and the sight of a position in `landmarks.1.db`, or the local ones.
fn marked(lat: f64, lon: f64) -> (Option<String>, Option<String>) {
    let file = marks(1);
    let (landmark, sight) = file.names(&file.find(lat, lon).unwrap()).unwrap();
    let called = |n: Option<PlaceName>| n.map(|n| n.en.unwrap_or(n.name));
    (called(landmark), called(sight))
}

fn name(called: &str) -> Option<String> {
    Some(called.to_owned())
}

#[test]
fn every_point_of_the_small_landmark_file_is_found_as_the_script_finds_it() {
    let file = marks(1);
    assert_eq!((file.id(), file.release()), ("landmarks.1", "none"));
    let points = fs::read_to_string(fixture("landmarks.tsv")).unwrap();
    assert!(points.lines().count() > 20);
    for line in points.lines() {
        let columns: Vec<&str> = line.split('\t').collect();
        let id = |s: &str| (s != "-").then(|| s.parse::<i64>().unwrap());
        let found = file.find(columns[0].parse().unwrap(), columns[1].parse().unwrap()).unwrap();
        assert_eq!([found.landmark, found.sight], [id(columns[2]), id(columns[3])], "{line}");
    }
    for (lat, lon) in [(f64::NAN, 10.2), (50.62, f64::INFINITY), (90.5, 10.2), (50.62, -180.5)] {
        assert_eq!(marked(lat, lon), (None, None), "{lat} {lon}");
    }
}

#[test]
fn the_best_known_landmark_that_holds_a_point_is_taken() {
    assert_eq!(
        marked(50.625, 10.205).0,
        name("Tower"),
        "a smaller and better known one inside the park"
    );
    assert_eq!(
        marked(50.625, 10.225).0,
        name("King's Park"),
        "a smaller and less known one inside it"
    );
}

#[test]
fn without_a_known_one_the_smallest_named_area_is_taken() {
    assert_eq!(marked(50.25, 10.55).0, name("Moor"));
    assert_eq!(marked(50.23, 10.53).0, name("Birkenmoor"));
}

#[test]
fn a_well_known_point_or_line_is_taken_within_50_metres() {
    assert_eq!(marked(50.4002, 10.4).0, name("Summit"));
    assert_eq!(marked(50.4006, 10.4).0, None);
    assert_eq!(marked(50.4502, 10.405).0, name("Bridge"));
}

#[test]
fn a_sight_farther_than_30_metres_is_not_named() {
    assert_eq!(marked(50.70004, 10.2).1, name("Fountain"), "the nearer of two");
    assert_eq!(marked(50.7005, 10.2).1, None);
}

/// Looks up in the viewer's landmark file what was not looked up in it yet, and stores it.
fn look_up_landmarks(inst: &Instance, viewer: &Viewer) {
    let file = viewer.landmarks().unwrap();
    let reader = viewer.reader().unwrap();
    let found: Vec<_> = reader
        .positions_to_look(Looked::Landmarks, file.id(), "", 100)
        .unwrap()
        .into_iter()
        .map(|at| {
            let marked = file.find(at.lat, at.lon).unwrap();
            (at, marked)
        })
        .collect();
    inst.landmarks_put(&found).unwrap();
}

/// A library with one photo taken at a position, its server's view with both files in use and
/// looked up, and the photo's id.
fn taken_at(lat: f64, lon: f64) -> (Sandbox, Instance, Viewer, String) {
    let sb = Sandbox::new();
    let there = JpegSpec {
        gps: Some((lat, lon)),
        ..Default::default()
    };
    sb.write("there.jpg", &photo_jpeg(&there, 40, 20));
    sb.write("nowhere.jpg", &photo_jpeg(&JpegSpec::default(), 42, 20));
    sb.open().import("family", &sb.src()).unwrap();
    let inst = sb.open();
    let viewer = Viewer::beside(&inst).unwrap();
    let (with, _) = ids(&sb, &viewer);
    viewer.replace_places(Some(small(1)));
    viewer.replace_landmarks(Some(marks(1)));
    look_up(&inst, &viewer);
    look_up_landmarks(&inst, &viewer);
    (sb, inst, viewer, with)
}

#[test]
fn a_landmark_and_a_sight_stand_before_the_town() {
    let (_sb, _inst, viewer, photo) = taken_at(50.625, 10.225);
    assert_eq!(
        detail(&viewer, &photo)["place"],
        json!({
            "landmark": {"name": "Königspark", "en": "King's Park", "zh": "国王公园"},
            "town": {"name": "Hafen", "en": "Harbour", "zh": "港城"},
            "region": {"name": "Upper Westland", "zh": "上西区"},
            "country": {"name": "Westland", "zh": "西国"},
        })
    );
    viewer.replace_landmarks(None);
    let place = &detail(&viewer, &photo)["place"];
    assert!(place.get("landmark").is_none() && place["town"].is_object(), "{place}");
    viewer.replace_landmarks(Some(marks(1)));
    viewer.replace_places(None);
    assert!(
        detail(&viewer, &photo).get("place").is_none(),
        "no landmark without place names"
    );
}

#[test]
fn a_sight_called_as_the_landmark_is_left_out() {
    let (_sb, _inst, viewer, photo) = taken_at(50.6252, 10.2052);
    assert!(viewer.landmarks().unwrap().find(50.6252, 10.2052).unwrap().sight.is_some());
    let place = &detail(&viewer, &photo)["place"];
    assert_eq!(
        (&place["landmark"]["en"], place.get("near")),
        (&json!("Tower"), None),
        "{place}"
    );
}

#[test]
fn a_landmark_called_as_the_town_is_left_out_and_the_town_stays() {
    let (_sb, _inst, viewer, photo) = taken_at(50.795, 10.295);
    assert!(viewer.landmarks().unwrap().find(50.795, 10.295).unwrap().landmark.is_some());
    let place = &detail(&viewer, &photo)["place"];
    assert_eq!(
        (&place["town"]["en"], place.get("landmark")),
        (&json!("Harbour"), None),
        "{place}"
    );
}

#[test]
fn the_feed_gives_a_photo_again_when_its_landmark_comes_changes_or_goes() {
    let sb = with_photos();
    let inst = sb.open();
    let viewer = Viewer::beside(&inst).unwrap();
    let (with, _) = ids(&sb, &viewer);
    viewer.replace_places(Some(small(1)));
    look_up(&inst, &viewer);
    let mut position = None;
    follow(&viewer, &mut position);
    for (n, called) in [(1, "King's Park"), (2, "Queen's Park")] {
        viewer.replace_landmarks(Some(marks(n)));
        look_up_landmarks(&inst, &viewer);
        let reader = viewer.reader().unwrap();
        let towns = reader.positions_to_look_count(Looked::Places, "small.1").unwrap();
        assert_eq!(towns, 0, "the towns are not looked up again");
        let came = follow(&viewer, &mut position);
        assert_eq!(came.len(), 1);
        assert_eq!(
            (came[0].0.as_str(), &came[0].1["place"]["landmark"]["en"]),
            (with.as_str(), &json!(called))
        );
    }
    viewer.replace_landmarks(None);
    assert_eq!(inst.looked_clear(Looked::Landmarks, 100).unwrap(), 1);
    let came = follow(&viewer, &mut position);
    assert_eq!(came.len(), 1);
    assert!(came[0].1["place"].get("landmark").is_none());
    assert_eq!(came[0].1["place"]["town"]["en"], "Harbour");
}

#[test]
fn a_landmark_file_that_is_damaged_is_refused_with_a_reason() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("x.db");
    let whole = fs::read(fixture("landmarks.1.db")).unwrap();
    for bytes in [&whole[..whole.len() / 2], b"not a database", &[]] {
        fs::write(&path, bytes).unwrap();
        let why = Landmarks::open(&path).expect_err("a damaged file was opened");
        assert!(!why.contains(dir.path().to_str().unwrap()), "{why}");
    }
    assert_eq!(
        Landmarks::open(&fixture("small.1.db")).unwrap_err(),
        "it is of another format",
        "a border file"
    );
    fs::write(&path, &whole).unwrap();
    let db = Connection::open(&path).unwrap();
    db.execute("UPDATE landmark SET outline = x'80'", []).unwrap();
    drop(db);
    assert!(Landmarks::open(&path).unwrap().find(50.62, 10.2).is_err(), "no panic");
}

#[test]
fn the_published_landmark_file_is_read_as_the_script_reads_it() {
    let (file, points) = (
        std::env::var_os("FOTELA_LANDMARKS_FILE"),
        std::env::var_os("FOTELA_LANDMARKS_POINTS"),
    );
    let (Some(file), Some(points)) = (file, points) else {
        eprintln!("NOT TESTED: the published landmark file (set FOTELA_LANDMARKS_FILE and FOTELA_LANDMARKS_POINTS)");
        return;
    };
    let file = Landmarks::open(Path::new(&file)).unwrap();
    let points = fs::read_to_string(points).unwrap();
    let id = |s: &str| (s != "-").then(|| s.parse::<i64>().unwrap());
    let other: Vec<usize> = points
        .lines()
        .enumerate()
        .filter(|(_, line)| {
            let columns: Vec<&str> = line.split('\t').collect();
            let found = file.find(columns[0].parse().unwrap(), columns[1].parse().unwrap()).unwrap();
            file.names(&found).unwrap();
            [found.landmark, found.sight] != [id(columns[2]), id(columns[3])]
        })
        .map(|(n, _)| n + 1)
        .collect();
    eprintln!("{} points looked up in {}", points.lines().count(), file.id());
    assert!(points.lines().count() > 0);
    assert!(
        other.is_empty(),
        "{} points differ, first at lines {:?}",
        other.len(),
        &other[..other.len().min(20)]
    );
}

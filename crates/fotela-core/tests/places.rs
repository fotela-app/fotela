//! Looking a position up in a border file (`Borders`), and the names beside a photo's position.

use crate::common;
use common::*;
use fotela_core::{Borders, Changes, Instance, Placed, Viewer};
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
    let positions = viewer.reader().unwrap().positions_to_place(borders.id(), "", 100).unwrap();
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
    assert_eq!(reader.positions_to_place_count("small.1").unwrap(), 1);
    assert!(!reader.has_places().unwrap());
    assert!(detail(&viewer, &with).get("place").is_none(), "not looked up yet");

    look_up(&inst, &viewer);
    assert!(reader.has_places().unwrap());
    assert_eq!(reader.positions_to_place_count("small.1").unwrap(), 0);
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
    assert_eq!(inst.places_clear(100).unwrap(), 1);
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

//! The time-zone routes of `fotela serve`: the same conversion as `fotela time-zone`, through the
//! real binary.

use crate::common;
use common::*;
use fotela_media::testkit::{JpegSpec, jpeg};

const ZONE: &str = "/api/libraries/family/time-zone";

/// Taken 2015-07-04 19:00:00 UTC.
const SIDECAR: &str = r#"{"title":"t1.jpg","description":"","creationTime":{"timestamp":"1500000000"},"photoTakenTime":{"timestamp":"1436036400"},"geoData":{"latitude":0.0,"longitude":0.0}}"#;

/// Taken 2015-08-04 UTC.
const SECOND_SIDECAR: &str = r#"{"title":"t2.jpg","description":"","creationTime":{"timestamp":"1500000000"},"photoTakenTime":{"timestamp":"1438700000"},"geoData":{"latitude":0.0,"longitude":0.0}}"#;

/// A library holding one undated photo that Takeout has dated (2015-07-04 19:00:00 UTC, tagged
/// `time zone unknown`).
fn undated() -> Cli {
    let cli = Cli::new();
    let bytes = jpeg(&JpegSpec {
        date_time_original: None,
        payload: b"undated one",
        ..Default::default()
    });
    cli.write("t1.jpg", &bytes);
    cli.import().ok();
    let takeout = cli.dir.path().join("takeout");
    std::fs::create_dir_all(&takeout).unwrap();
    std::fs::write(takeout.join("t1.jpg"), &bytes).unwrap();
    std::fs::write(takeout.join("t1.jpg.json"), SIDECAR).unwrap();
    cli.run(&["takeout", takeout.to_str().unwrap(), "--library", "family", "--apply"])
        .ok();
    cli
}

/// Like [`undated`], with a second flagged photo taken in August.
fn two_months() -> Cli {
    let cli = Cli::new();
    let takeout = cli.dir.path().join("takeout");
    std::fs::create_dir_all(&takeout).unwrap();
    for (name, payload, sidecar) in [("t1.jpg", "undated one", SIDECAR), ("t2.jpg", "undated two", SECOND_SIDECAR)] {
        let bytes = jpeg(&JpegSpec {
            date_time_original: None,
            payload: payload.as_bytes(),
            ..Default::default()
        });
        cli.write(name, &bytes);
        std::fs::write(takeout.join(name), &bytes).unwrap();
        std::fs::write(takeout.join(format!("{name}.json")), sidecar).unwrap();
    }
    cli.import().ok();
    cli.run(&["takeout", takeout.to_str().unwrap(), "--library", "family", "--apply"])
        .ok();
    cli
}

fn journal_seq(cli: &Cli) -> u64 {
    cli.run(&["status", "--json"]).ok().json()["libraries"][0]["journal_seq"]
        .as_u64()
        .unwrap()
}

/// `(asset_id, content hash of its first blob)` of every sidecar: the hash names the same photo
/// in two libraries, where the asset ids (made up at import) differ.
fn asset_hashes(cli: &Cli) -> Vec<(String, String)> {
    let root = cli.data().join("meta/family/assets");
    cli.files("meta/family/assets")
        .iter()
        .map(|rel| {
            let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(root.join(rel)).unwrap()).unwrap();
            (
                v["asset_id"].as_str().unwrap().to_owned(),
                v["blobs"][0]["content_hash"].as_str().unwrap().to_owned(),
            )
        })
        .collect()
}

/// Every operation line of the journal, with `ts` and `op_id` blanked and each asset id replaced
/// by `asset:<content hash>`, so that a record naming the wrong photo does not compare equal.
fn operations(cli: &Cli) -> Vec<serde_json::Value> {
    let journal = cli.data().join("meta/family/journal");
    let assets = asset_hashes(cli);
    let mut out = Vec::new();
    for file in cli.files("meta/family/journal") {
        for line in std::fs::read_to_string(journal.join(file)).unwrap().lines() {
            let line = assets.iter().fold(line.to_owned(), |l, (id, hash)| {
                l.replace(id.as_str(), &format!("asset:{hash}"))
            });
            let Ok(mut value) = serde_json::from_str::<serde_json::Value>(&line) else {
                continue;
            };
            if let Some(object) = value.as_object_mut()
                && object.contains_key("op")
            {
                object.insert("ts".into(), "".into());
                object.insert("op_id".into(), "".into());
                out.push(value);
            }
        }
    }
    out
}

#[test]
fn the_page_can_ask_which_months_have_flagged_assets() {
    let cli = undated();
    let server = Server::start(&cli);
    let reply = server.get(ZONE);
    assert_eq!(reply.status, 200, "{}", String::from_utf8_lossy(&reply.body));
    assert_eq!(reply.header("cache-control"), Some("no-store"));
    let answer = reply.json();
    // The month of `photoTakenTime` in SIDECAR: 1436036400 is 2015-07-04 UTC.
    assert_eq!(answer["months"], serde_json::json!([{ "month": "2015-07", "count": 1 }]));
    assert_eq!(answer["other"], 0);
    assert_eq!(server.get("/api/libraries/nowhere/time-zone").status, 400);
}

#[test]
fn a_preview_counts_and_records_nothing() {
    let cli = undated();
    let before = journal_seq(&cli);
    let journal = operations(&cli);
    {
        let server = Server::start(&cli);
        let reply = server.post(
            ZONE,
            r#"{"zone":"America/New_York","from":null,"to":null,"apply":false}"#,
            &[],
        );
        assert_eq!(reply.status, 200, "{}", String::from_utf8_lossy(&reply.body));
        assert_eq!(reply.header("cache-control"), Some("no-store"));
        let report = reply.json();
        assert_eq!(report["converted"], 1);
        assert_eq!(report["applied"], false);
        // Leaving everything but the zone out is a preview too.
        assert_eq!(
            server.post(ZONE, r#"{"zone":"America/New_York"}"#, &[]).json()["applied"],
            false
        );
    }
    assert_eq!(journal_seq(&cli), before);
    assert_eq!(operations(&cli), journal);
}

#[test]
fn applying_a_zone_converts_the_month_and_leaves_other_months_alone() {
    let cli = two_months();
    {
        let server = Server::start(&cli);
        let reply = server.post(
            ZONE,
            r#"{"zone":"America/New_York","from":"2015-07-01","to":"2015-07-31","apply":true}"#,
            &[],
        );
        assert_eq!(reply.status, 200, "{}", String::from_utf8_lossy(&reply.body));
        let report = reply.json();
        assert_eq!(report["converted"], 1);
        assert_eq!(report["outside_range"], 1);
        assert_eq!(report["applied"], true);
        assert_eq!(
            server.get(ZONE).json()["months"],
            serde_json::json!([{ "month": "2015-08", "count": 1 }])
        );
    }
    let dump = cli.run(&["debug", "dump"]).ok().stdout;
    cli.run(&["rebuild"]).ok();
    assert_eq!(cli.run(&["debug", "dump"]).ok().stdout, dump);
}

#[test]
fn the_route_and_the_command_line_record_the_same_operations() {
    let by_route = undated();
    let by_command = undated();
    {
        let server = Server::start(&by_route);
        let reply = server.post(ZONE, r#"{"zone":"America/New_York","apply":true}"#, &[]);
        assert_eq!(reply.status, 200, "{}", String::from_utf8_lossy(&reply.body));
    }
    by_command
        .run(&["time-zone", "America/New_York", "--library", "family", "--apply"])
        .ok();
    let (route, command) = (operations(&by_route), operations(&by_command));
    assert!(route.iter().any(|op| op["actor"] == "time-zone"), "{route:?}");
    assert_eq!(route, command);
}

#[test]
fn with_two_photos_the_route_records_each_new_time_against_its_own_photo() {
    let by_route = two_months();
    let by_command = two_months();
    {
        let server = Server::start(&by_route);
        let reply = server.post(ZONE, r#"{"zone":"America/New_York","apply":true}"#, &[]);
        assert_eq!(reply.status, 200, "{}", String::from_utf8_lossy(&reply.body));
        assert_eq!(reply.json()["converted"], 2);
    }
    by_command
        .run(&["time-zone", "America/New_York", "--library", "family", "--apply"])
        .ok();
    // The order of records follows the asset ids, which differ between the two libraries, and so
    // does `seq`: compare the records as a set, each naming its photo by content hash.
    let records = |cli: &Cli| {
        let mut ops = operations(cli);
        for op in &mut ops {
            op.as_object_mut().unwrap().insert("seq".into(), 0.into());
        }
        ops.sort_by_key(|op| op.to_string());
        ops
    };
    let (route, command) = (records(&by_route), records(&by_command));
    let set_times = route
        .iter()
        .filter(|op| op["actor"] == "time-zone" && op["op"] == "field.set")
        .count();
    assert_eq!(set_times, 2, "{route:?}");
    assert_eq!(route, command);
}

#[test]
fn a_bad_date_or_an_unknown_library_is_refused_and_the_server_carries_on() {
    let cli = undated();
    let before = journal_seq(&cli);
    let journal = operations(&cli);
    {
        let server = Server::start(&cli);
        for (path, body) in [
            (ZONE, r#"{"zone":"America/New_York","from":"2015-13-45","apply":true}"#),
            (ZONE, r#"{"zone":"America/New_York","to":"99999999-01-01","apply":true}"#),
            (
                ZONE,
                r#"{"zone":"America/New_York","from":"2015-08-01","to":"2015-07-01","apply":true}"#,
            ),
            (ZONE, r#"{"zone":"../../etc/localtime","apply":true}"#),
            (
                "/api/libraries/nowhere/time-zone",
                r#"{"zone":"America/New_York","apply":true}"#,
            ),
            (
                "/api/libraries/%2E%2E/time-zone",
                r#"{"zone":"America/New_York","apply":true}"#,
            ),
        ] {
            let reply = server.post(path, body, &[]);
            assert_eq!(reply.status, 400, "{path} {body}: {}", String::from_utf8_lossy(&reply.body));
            assert!(reply.json()["error"].is_string(), "{path} {body}");
        }
        // Still running, and still taking changes.
        let reply = server.post(ZONE, r#"{"zone":"America/New_York"}"#, &[]);
        assert_eq!(reply.status, 200, "{}", String::from_utf8_lossy(&reply.body));
        assert_eq!(reply.json()["converted"], 1);
    }
    assert_eq!(journal_seq(&cli), before);
    assert_eq!(operations(&cli), journal);
}

#[test]
fn an_unknown_zone_is_refused_and_nothing_is_recorded() {
    let cli = undated();
    let before = journal_seq(&cli);
    let journal = operations(&cli);
    {
        let server = Server::start(&cli);
        let reply = server.post(ZONE, r#"{"zone":"Mars/Olympus","apply":true}"#, &[]);
        assert_eq!(reply.status, 400);
        assert!(reply.json()["error"].as_str().unwrap().contains("Mars/Olympus"));
        // The shape is checked too.
        assert_eq!(server.post(ZONE, r#"{"apply":true}"#, &[]).status, 400);
        assert_eq!(
            server.post(ZONE, r#"{"zone":"America/New_York","apply":"yes"}"#, &[]).status,
            400
        );
        assert_eq!(server.post(ZONE, r#"{"zone":"America/New_York","from":5}"#, &[]).status, 400);
        // A misspelt bound must not turn into "no bound".
        let misspelt = server.post(ZONE, r#"{"zone":"America/New_York","form":"2014-06-01","apply":true}"#, &[]);
        assert_eq!(misspelt.status, 400);
        assert!(misspelt.json()["error"].as_str().unwrap().contains("form"));
    }
    assert_eq!(journal_seq(&cli), before);
    assert_eq!(operations(&cli), journal);
}

#[test]
fn the_zone_names_are_served() {
    let cli = undated();
    let server = Server::start(&cli);
    let reply = server.get("/api/time-zones");
    assert_eq!(reply.status, 200);
    assert_eq!(reply.header("cache-control"), Some("no-cache"));
    let zones = reply.json()["zones"].clone();
    assert!(zones.as_array().unwrap().iter().any(|z| z == "America/New_York"));
}

#[test]
fn a_conversion_from_another_origin_is_refused() {
    let cli = undated();
    let before = journal_seq(&cli);
    let journal = operations(&cli);
    {
        let server = Server::start(&cli);
        let reply = server.post(
            ZONE,
            r#"{"zone":"America/New_York","apply":true}"#,
            &[("Origin", "http://evil.example")],
        );
        assert_eq!(reply.status, 403);
    }
    assert_eq!(journal_seq(&cli), before);
    assert_eq!(operations(&cli), journal);
}

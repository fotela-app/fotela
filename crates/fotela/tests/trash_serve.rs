//! `serve --empty-trash`: the real server empties what has been in the trash long enough, and only when asked.

use crate::common;

use common::*;
use fotela_media::testkit::{JpegSpec, photo_jpeg};
use std::time::{Duration, Instant};

const TUNING: &str =
    "durable=0,password_memory_kib=64,password_passes=1,trash_empty_first_ms=100,trash_empty_every_ms=100000,trash_retention_s=0";
const OPS: &str = "/api/v1/libraries/family/ops";
const TRASH: &str = "/api/v1/libraries/family/trash";

fn tuned() -> [(&'static str, &'static std::ffi::OsStr); 1] {
    [("FOTELA_DEBUG_TUNING", std::ffi::OsStr::new(TUNING))]
}

fn library_of(count: usize) -> Cli {
    let cli = Cli::new();
    for n in 0..count {
        let payload = format!("extra {n}");
        let spec = JpegSpec {
            date_time_original: Some("2022:05:06 07:08:09"),
            payload: payload.as_bytes(),
            ..Default::default()
        };
        cli.write(&format!("many/{n}.jpg"), &photo_jpeg(&spec, 16, 16));
    }
    cli.import().ok();
    cli
}

fn trash_everything(cli: &Cli) -> usize {
    let ids: Vec<String> = cli.assets().into_iter().map(|(id, _)| id).collect();
    let mut args = vec!["trash", "add"];
    args.extend(ids.iter().map(String::as_str));
    args.extend(["--library", "family"]);
    cli.run(&args).ok();
    ids.len()
}

fn trashed(server: &Server) -> usize {
    let reply = server.request(&format!("{TRASH}?limit=1000"), &[]);
    assert_eq!(reply.status, 200, "{}", String::from_utf8_lossy(&reply.body));
    reply.json()["items"].as_array().unwrap().len()
}

fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
    let until = Instant::now() + Duration::from_secs(60);
    while !done() {
        assert!(Instant::now() < until, "{what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn with_the_flag_an_expired_asset_is_purged_and_its_run_document_finished() {
    let cli = Cli::new();
    cli.import().ok();
    let count = trash_everything(&cli);
    let (server, captured) = Server::start_captured(&cli, &["--empty-trash"], &tuned());
    wait_until("the trash was not emptied", || trashed(&server) == 0);
    // The outcome is written, and then said, by a job after the one that purged the last asset.
    wait_until("the emptying was not reported", || {
        captured.has_said("files could not be removed")
    });
    drop(server);
    let said = String::from_utf8_lossy(&captured.finish()).into_owned();
    assert!(
        said.contains(&format!("trash family: purged {count}, kept 0, 0 files could not be removed")),
        "{said}"
    );
    assert!(said.contains("Trash older than 30 days is emptied every day"), "{said}");
    let runs = cli.files("meta/family/trash");
    assert_eq!(runs.len(), 1, "{runs:?}");
    let doc: serde_json::Value =
        serde_json::from_slice(&std::fs::read(cli.data().join("meta/family/trash").join(&runs[0])).unwrap()).unwrap();
    assert_eq!(doc["actor"], "trash");
    assert_eq!(doc["outcome"]["purged"].as_array().unwrap().len(), count);
    assert!(cli.assets().is_empty());
}

#[test]
fn without_the_flag_an_expired_asset_stays_in_the_trash() {
    let cli = Cli::new();
    cli.import().ok();
    let count = trash_everything(&cli);
    let (server, _) = Server::start_captured(&cli, &[], &tuned());
    std::thread::sleep(Duration::from_secs(2));
    assert_eq!(trashed(&server), count);
    drop(server);
    assert!(cli.files("meta/family/trash").is_empty());
}

#[test]
fn with_the_flag_and_nothing_expired_no_run_document_is_written() {
    let cli = Cli::new();
    cli.import().ok();
    let (server, captured) = Server::start_captured(&cli, &["--empty-trash"], &tuned());
    std::thread::sleep(Duration::from_secs(2));
    assert_eq!(trashed(&server), 0);
    drop(server);
    let said = String::from_utf8_lossy(&captured.finish()).into_owned();
    assert!(!said.contains("trash family:"), "{said}");
    assert!(cli.files("meta/family/trash").is_empty());
}

#[test]
fn while_two_hundred_assets_are_emptied_a_timeline_request_and_a_write_are_answered() {
    let cli = library_of(200);
    let count = trash_everything(&cli);
    assert!(count >= 200);
    // Keep one asset out of the trash for the write to touch.
    let spare = {
        let spec = JpegSpec {
            date_time_original: Some("2023:01:02 03:04:05"),
            payload: b"spare",
            ..Default::default()
        };
        cli.write("spare/spare.jpg", &photo_jpeg(&spec, 16, 16));
        cli.run(&["import", cli.src().join("spare").to_str().unwrap(), "--library", "family"])
            .ok();
        cli.assets()
            .into_iter()
            .map(|(id, _)| id)
            .find(|id| !trash_ids(&cli).contains(id))
            .unwrap()
    };
    let (server, _captured) = Server::start_captured(&cli, &["--empty-trash"], &tuned());
    let mut answered = 0;
    let started = Instant::now();
    while trashed(&server) > 0 {
        assert!(started.elapsed() < Duration::from_secs(120), "the trash was not emptied");
        let timeline = server.request("/api/v1/libraries/family/timeline?limit=10&undated=0", &[]);
        assert_eq!(timeline.status, 200);
        let body = format!(
            "{{\"op_id\":\"01JDXM00000000000000{:06}\",\"op\":\"favorite.set\",\"args\":{{\"assets\":[\"{spare}\"],\"value\":{}}}}}",
            answered,
            answered % 2 == 0
        );
        let reply = server.post(OPS, &body, &[]);
        assert_eq!(reply.status, 200, "{}", String::from_utf8_lossy(&reply.body));
        answered += 1;
    }
    assert!(answered > 0);
}

/// The ids in the trash, read from the journal-free way: the trash list of a stopped data directory.
fn trash_ids(cli: &Cli) -> Vec<String> {
    let listed = cli.run(&["trash", "list", "--json", "--library", "family"]).ok().json();
    listed
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["asset_id"].as_str().unwrap().to_owned())
        .collect()
}

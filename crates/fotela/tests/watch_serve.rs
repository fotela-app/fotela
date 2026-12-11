//! `fotela serve` imports from the watched folders while it runs and says how each is doing.

use crate::common;
use common::*;

use fotela_media::testkit::{JpegSpec, jpeg};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const TUNING: &str =
    "batch_files=4,durable=0,segment_max_records=3,watch_settle_ms=150,watch_scan_every_ms=300,watch_batch_files=4";
const OPS: &str = "/api/v1/libraries/family/ops";

/// A data directory watching an empty `phone` folder, and the server on it.
fn watching() -> (Cli, PathBuf) {
    let cli = Cli::new();
    let phone = cli.dir.path().join("phone");
    std::fs::create_dir_all(&phone).unwrap();
    cli.run(&["watch", "add", phone.to_str().unwrap(), "--library", "family"])
        .ok();
    (cli, phone)
}

fn start(cli: &Cli) -> Server {
    Server::start_plain(cli, &[("FOTELA_DEBUG_TUNING", OsStr::new(TUNING))]).0
}

fn picture(n: u32) -> Vec<u8> {
    let date = format!("2021:03:{:02} 09:{:02}:{:02}", 1 + n % 28, (n / 60) % 60, n % 60);
    jpeg(&JpegSpec {
        date_time_original: Some(&date),
        payload: format!("dropped {n}").as_bytes(),
        ..Default::default()
    })
}

fn folder(server: &Server) -> serde_json::Value {
    server.get("/api/watch").json()["folders"][0].clone()
}

fn counted(folder: &serde_json::Value) -> u64 {
    folder["imported"].as_u64().unwrap_or(0) + folder["duplicates"].as_u64().unwrap_or(0)
}

/// Poll every 100 ms for at most 60 s; panic with the last status body.
#[track_caller]
fn wait_until(server: &Server, what: &str, done: impl Fn(&serde_json::Value) -> bool) {
    let start = Instant::now();
    loop {
        let body = server.get("/api/watch").json();
        if done(&body["folders"][0]) {
            return;
        }
        assert!(
            start.elapsed() < Duration::from_secs(60),
            "timed out waiting for {what}: {body}"
        );
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn timeline_names(server: &Server) -> Vec<String> {
    let timeline = server.get("/api/v1/libraries/family/timeline?limit=500").json();
    timeline["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["name"].as_str().unwrap().to_owned())
        .collect()
}

fn first_asset(server: &Server) -> String {
    let timeline = server.get("/api/v1/libraries/family/timeline?limit=500").json();
    timeline["items"][0]["id"].as_str().unwrap().to_owned()
}

fn favorite(server: &Server, asset: &str, op_id: &str) -> Reply {
    let body = format!("{{\"op_id\":\"{op_id}\",\"op\":\"favorite.set\",\"args\":{{\"assets\":[\"{asset}\"],\"value\":true}}}}");
    server.post(OPS, &body, &[])
}

type Snapshot = Vec<(String, u64, std::time::SystemTime, Vec<u8>)>;

fn snapshot(root: &Path) -> Snapshot {
    fn walk(dir: &Path, root: &Path, out: &mut Snapshot) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let meta = std::fs::symlink_metadata(&path).unwrap();
            let rel = path.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/");
            if meta.is_dir() {
                out.push((format!("{rel}/"), 0, meta.modified().unwrap(), Vec::new()));
                walk(&path, root, out);
            } else {
                let bytes = if meta.is_file() {
                    std::fs::read(&path).unwrap()
                } else {
                    Vec::new()
                };
                out.push((rel, meta.len(), meta.modified().unwrap(), bytes));
            }
        }
    }
    let mut out = Vec::new();
    walk(root, root, &mut out);
    out.sort();
    out
}

#[test]
fn a_file_dropped_while_the_server_runs_appears_on_the_timeline() {
    let (cli, phone) = watching();
    let server = start(&cli);
    assert!(timeline_names(&server).is_empty());
    std::fs::write(phone.join("IMG_0001.jpg"), picture(1)).unwrap();
    wait_until(&server, "one import", |f| counted(f) == 1);
    assert_eq!(timeline_names(&server), ["IMG_0001.jpg"]);
}

#[test]
fn files_already_in_the_folder_are_imported_when_the_server_starts() {
    let (cli, phone) = watching();
    for n in 0..3 {
        std::fs::write(phone.join(format!("IMG_{n}.jpg")), picture(n)).unwrap();
    }
    let server = start(&cli);
    wait_until(&server, "three imports", |f| counted(f) == 3);
    assert_eq!(timeline_names(&server).len(), 3);
}

#[test]
fn the_status_route_reports_each_folder() {
    let (cli, phone) = watching();
    let server = start(&cli);
    let reply = server.get("/api/watch");
    assert_eq!(reply.status, 200);
    assert_eq!(reply.header("cache-control"), Some("no-store"));
    wait_until(&server, "a first look at the folder", |f| f["last_scan"].is_string());
    let f = folder(&server);
    assert!(f["dir"].as_str().unwrap().ends_with("phone"), "{f}");
    assert_eq!(
        f["dir"].as_str().unwrap(),
        std::fs::canonicalize(&phone).unwrap().to_str().unwrap()
    );
    assert_eq!(f["library"], "family");
    assert_eq!(f["reachable"], true);
    assert_eq!(f["delete_after_import"], false);
    assert!(f["waiting"].is_u64(), "{f}");
    assert!(f["skipped"].is_array(), "{f}");
    assert!(f["failed"].is_array(), "{f}");
    assert!(f["notifications"].is_boolean(), "{f}");
}

#[test]
fn the_status_route_answers_an_empty_list_when_nothing_is_watched() {
    let cli = Cli::new();
    let server = start(&cli);
    let reply = server.get("/api/watch");
    assert_eq!(reply.status, 200);
    assert_eq!(reply.header("cache-control"), Some("no-store"));
    assert_eq!(reply.json()["folders"], serde_json::json!([]));
}

#[test]
fn the_status_route_is_behind_the_loopback_guard() {
    let (cli, _phone) = watching();
    let server = start(&cli);
    assert_eq!(server.request("/api/watch", &[("Host", "evil.example")]).status, 403);
    assert_eq!(server.get("/api/watch").status, 200);
}

#[test]
fn a_skipped_file_is_listed_with_its_reason_and_left_in_place() {
    let (cli, phone) = watching();
    std::fs::write(phone.join("notes.txt"), b"not a picture").unwrap();
    std::fs::write(phone.join("IMG_1.jpg"), picture(1)).unwrap();
    let server = start(&cli);
    wait_until(&server, "the picture and the skip", |f| {
        counted(f) == 1 && f["skipped"].as_array().is_some_and(|s| !s.is_empty())
    });
    let f = folder(&server);
    let skipped = f["skipped"].as_array().unwrap();
    assert_eq!(skipped.len(), 1, "{f}");
    assert_eq!(skipped[0]["path"], "notes.txt");
    assert!(!skipped[0]["reason"].as_str().unwrap().is_empty(), "{f}");
    assert_eq!(std::fs::read(phone.join("notes.txt")).unwrap(), b"not a picture");
}

#[test]
fn an_operation_is_recorded_while_a_large_drop_is_being_imported() {
    let (cli, phone) = watching();
    let server = start(&cli);
    const DROPPED: u64 = 600;
    for n in 0..DROPPED as u32 {
        std::fs::write(phone.join(format!("IMG_{n:04}.jpg")), picture(n)).unwrap();
    }
    // Looked at often, so that the operation is sent while files are still being imported.
    let deadline = Instant::now() + Duration::from_secs(60);
    while counted(&folder(&server)) < 1 {
        assert!(
            Instant::now() < deadline,
            "timed out waiting for a first import: {}",
            folder(&server)
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    let asset = first_asset(&server);
    let reply = favorite(&server, &asset, "01JDXM00000000000000000001");
    assert_eq!(reply.status, 200, "{}", String::from_utf8_lossy(&reply.body));
    let now = counted(&folder(&server));
    if now < DROPPED {
        println!("the import was still going when the reply came ({now} of {DROPPED})");
    } else {
        println!("NOT EXERCISED: the import finished before the operation was sent");
    }
    wait_until(&server, "every import", |f| counted(f) == DROPPED);
}

#[test]
fn a_folder_that_disappears_is_reported_offline_and_writes_go_on() {
    let (cli, phone) = watching();
    std::fs::write(phone.join("IMG_1.jpg"), picture(1)).unwrap();
    let server = start(&cli);
    wait_until(&server, "one import", |f| counted(f) == 1);
    let asset = first_asset(&server);

    let away = cli.dir.path().join("phone-away");
    std::fs::rename(&phone, &away).unwrap();
    wait_until(&server, "the folder to be offline", |f| f["reachable"] == false);
    let reply = favorite(&server, &asset, "01JDXM00000000000000000002");
    assert_eq!(reply.status, 200, "{}", String::from_utf8_lossy(&reply.body));

    std::fs::rename(&away, &phone).unwrap();
    std::fs::write(phone.join("IMG_2.jpg"), picture(2)).unwrap();
    wait_until(&server, "two assets and the folder back", |f| {
        counted(f) == 2 && f["reachable"] == true
    });
    assert_eq!(timeline_names(&server).len(), 2);
}

#[test]
fn the_folder_is_as_it_was_after_its_files_are_imported() {
    let (cli, phone) = watching();
    for n in 0..5 {
        std::fs::write(phone.join(format!("IMG_{n}.jpg")), picture(n)).unwrap();
    }
    std::fs::write(phone.join("notes.txt"), b"x").unwrap();
    let before = snapshot(&phone);
    let server = start(&cli);
    wait_until(&server, "five imports", |f| counted(f) == 5);
    assert_eq!(snapshot(&phone), before);
}

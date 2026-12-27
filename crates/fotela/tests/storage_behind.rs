//! A server whose storage does not take originals: what is sent to it waits, up to a limit.

use crate::collect::photo;
use crate::common::*;
use fotela_store::s3::pretend::Trouble;
use serde_json::json;
use std::ffi::OsStr;
use std::time::{Duration, Instant};

const UPLOADS: &str = "/api/v1/libraries/family/uploads";
const TUNED: &str = "durable=0,password_memory_kib=64,password_passes=1,originals_pause_ms=300,originals_waiting_bytes=60000";

fn start(cli: &Cli) -> Server {
    let env = [
        ("FOTELA_DEBUG_TUNING", OsStr::new(TUNED)),
        ("FOTELA_DEBUG_ORIGINALS", OsStr::new("on")),
    ];
    Server::start_captured(cli, &[], &env).0
}

/// A photo of 25,000 bytes: two fit in what may wait.
fn large(n: u32) -> Vec<u8> {
    let mut bytes = photo(&n.to_string());
    bytes.resize(25_000, 0);
    bytes
}

fn send(server: &Server, n: u32) -> Reply {
    let name = format!("large{n}.jpg");
    let headers = [("fotela-name", &*name), ("content-type", "application/octet-stream")];
    server.post_bytes(UPLOADS, &large(n), &headers)
}

fn wait_for(what: &str, done: impl Fn() -> bool) {
    let end = Instant::now() + Duration::from_secs(30);
    while !done() {
        assert!(Instant::now() < end, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[test]
fn a_full_waiting_area_asks_a_phone_to_come_back_and_everything_else_goes_on() {
    let cli = Cli::with_storage();
    let storage = cli.storage.as_ref().unwrap();
    storage.trouble(Trouble {
        away: true,
        ..Default::default()
    });
    let server = start(&cli);
    for n in 0..2 {
        let sent = send(&server, n);
        assert_eq!((sent.status, sent.header("fotela-outcome")), (201, Some("imported")), "{n}");
    }
    let refused = send(&server, 2);
    assert_eq!((refused.status, refused.header("fotela-outcome")), (503, None));
    assert!(refused.header("retry-after").is_some());
    assert_eq!(refused.json()["code"], "busy");

    let shown = || server.get("/api/admin/server").json()["originals"].clone();
    let stuck = || shown()["stuck"] == true;
    wait_for("the storage to be given up for now", stuck);
    let mut state = shown();
    assert!(state["oldest"].take().is_string());
    assert!(state["waiting_bytes"].take().as_u64() > Some(50_000));
    let rest = json!({
        "waiting": 2, "waiting_bytes": null, "oldest": null, "late": false, "to_delete": 0, "stuck": true,
    });
    assert_eq!(state, rest);

    let asset = item_named(&server, "large0.jpg")["id"].clone();
    let op = json!({
        "op_id": "01JDXN00000000000000000901",
        "op": "favorite.set",
        "args": { "assets": [asset], "value": true },
    });
    let done = server.post("/api/v1/libraries/family/ops", &op.to_string(), &[]);
    assert_eq!(done.status, 200, "{:?}", String::from_utf8_lossy(&done.body));

    storage.trouble(Trouble::default());
    let sent = std::cell::RefCell::new(None);
    wait_for("the third photo to be taken in", || {
        let answer = send(&server, 2);
        let taken = answer.status != 503;
        sent.replace(Some(answer));
        taken
    });
    let sent = sent.take().unwrap();
    assert_eq!((sent.status, sent.header("fotela-outcome")), (201, Some("imported")));
    item_named(&server, "large2.jpg");
    wait_for("nothing to wait", || shown()["waiting"] == 0 && !stuck());
}

#[test]
fn thumbnails_are_made_before_an_original_leaves_so_that_it_is_not_fetched_back_for_them() {
    let cli = Cli::with_storage();
    let storage = cli.storage.as_ref().unwrap();
    let server = start(&cli);
    assert_eq!(send(&server, 0).status, 201);
    let here = || cli.original_paths().iter().filter(|path| path.exists()).count();
    wait_for("the photo to leave", || storage.names().len() == 1 && here() == 0);
    storage.trouble(Trouble {
        away: true,
        ..Default::default()
    });
    let faces = server.get("/api/v1/libraries/family/faces").json();
    assert_eq!(faces["fetch_bytes"], 25_000, "{faces}");
    let item = item_named(&server, "large0.jpg");
    let id = item["id"].as_str().unwrap();
    for size in ["256", "1440"] {
        let thumbnail = server.get(&format!("/t/{id}/{size}"));
        assert_eq!(thumbnail.status, 200, "{size}");
        assert!(jpeg_size(&thumbnail.body).0 > 0);
    }
}

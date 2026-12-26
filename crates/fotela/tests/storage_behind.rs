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

    let asset = item_named(&server, "large0.jpg")["id"].clone();
    let op = json!({
        "op_id": "01JDXN00000000000000000901",
        "op": "favorite.set",
        "args": { "assets": [asset], "value": true },
    });
    let done = server.post("/api/v1/libraries/family/ops", &op.to_string(), &[]);
    assert_eq!(done.status, 200, "{:?}", String::from_utf8_lossy(&done.body));

    storage.trouble(Trouble::default());
    let end = Instant::now() + Duration::from_secs(30);
    let sent = loop {
        let sent = send(&server, 2);
        if sent.status != 503 {
            break sent;
        }
        assert!(Instant::now() < end, "never taken in");
        std::thread::sleep(Duration::from_millis(100));
    };
    assert_eq!((sent.status, sent.header("fotela-outcome")), (201, Some("imported")));
    item_named(&server, "large2.jpg");
}

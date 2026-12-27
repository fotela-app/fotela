//! A server whose storage does not take originals: what is sent to it waits, up to a limit.
#![cfg(not(windows))]

use crate::collect::photo;
use crate::common::*;
use fotela_store::s3::pretend::Trouble;
use serde_json::json;
use std::ffi::OsStr;
use std::time::{Duration, Instant};

pub const UPLOADS: &str = "/api/v1/libraries/family/uploads";
pub const TUNED: &str = "durable=0,password_memory_kib=64,password_passes=1,originals_pause_ms=300,originals_waiting_bytes=60000";

pub fn start(cli: &Cli) -> Server {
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

pub fn wait_for(what: &str, done: impl Fn() -> bool) {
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
    assert_eq!(refused.json()["code"], "storage_behind");

    let shown = || server.get("/api/admin/server").json()["originals"].clone();
    wait_for("the storage to be away", || shown()["away"] == true);
    let mut state = shown();
    assert!(state["oldest"].take().is_string());
    assert!(state["trouble_since"].take().is_string());
    assert!(state["waiting_bytes"].take().as_u64() > Some(50_000));
    let rest = json!({
        "waiting": 2, "waiting_bytes": null, "oldest": null, "late": false, "to_delete": 0,
        "trouble": "no_answer", "trouble_since": null, "away": true, "damaged": 0,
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
    wait_for("nothing to wait", || shown()["waiting"] == 0 && shown()["trouble"].is_null());
}

#[test]
fn thumbnails_are_made_before_an_original_leaves_so_that_it_is_not_fetched_back_for_them() {
    let cli = Cli::with_storage();
    let storage = cli.storage.as_ref().unwrap();
    let server = start(&cli);
    assert_eq!(send(&server, 0).status, 201);
    let here = || cli.original_paths().iter().filter(|path| path.exists()).count();
    wait_for("the photo to leave", || storage.originals().len() == 1 && here() == 0);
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

pub fn moved(cli: &Cli, count: usize) {
    let storage = cli.storage.as_ref().unwrap();
    let here = || cli.original_paths().iter().filter(|path| path.exists()).count();
    wait_for("the originals to leave", || storage.originals().len() == count && here() == 0);
}

#[test]
fn a_video_in_the_storage_is_jumped_about_in_without_being_fetched_whole() {
    let cli = Cli::with_storage();
    let storage = cli.storage.as_ref().unwrap();
    let server = start(&cli);
    let mut bytes = photo("long");
    let filler = (0..12u32 << 18).flat_map(|n| n.wrapping_mul(2_654_435_761).to_le_bytes());
    bytes.extend(filler);
    let headers = [("fotela-name", "long.jpg"), ("content-type", "application/octet-stream")];
    assert_eq!(server.post_bytes(UPLOADS, &bytes, &headers).status, 201);
    moved(&cli, 1);
    let path = format!("/o/{}", item_named(&server, "long.jpg")["id"].as_str().unwrap());

    let len = bytes.len();
    storage.asked();
    let jumps = [(0, 999), (9_000_000, 9_065_535), (len - 7, len - 1), (3, 3), (65_530, 65_545)];
    for (from, to) in jumps {
        let piece = server.request(&path, &[("range", &format!("bytes={from}-{to}"))]);
        assert_eq!(piece.status, 206);
        assert!(piece.body == bytes[from..=to], "{from}-{to}");
    }
    // The server also looks now and then whether the storage is still its own.
    let mut asked = storage.asked();
    asked.retain(|line| !line.contains("/owner/") && !line.ends_with("/greeting"));
    assert!(!asked.is_empty() && asked.len() <= 3 * jumps.len(), "{asked:?}");
    let whole = server.get(&path);
    assert_eq!(whole.status, 200);
    assert!(whole.body == bytes);
}

#[test]
fn while_the_storage_is_away_an_original_is_to_be_asked_for_later_and_the_rest_goes_on() {
    let cli = Cli::with_storage();
    let storage = cli.storage.as_ref().unwrap();
    let server = start(&cli);
    assert_eq!(send(&server, 0).status, 201);
    moved(&cli, 1);
    let away = Trouble {
        away: true,
        ..Default::default()
    };
    storage.trouble(away.clone());
    let id = item_named(&server, "large0.jpg")["id"].as_str().unwrap().to_owned();
    let original = server.get(&format!("/o/{id}"));
    assert_eq!((original.status, &original.json()["code"]), (503, &json!("storage_away")));

    let op = |id: &str, op: &str, asset: &str| {
        let op = json!({ "op_id": id, "op": op, "args": { "assets": [asset] } });
        server.post("/api/v1/libraries/family/ops", &op.to_string(), &[]).status
    };
    assert_eq!(op("01JDXN00000000000000000902", "asset.trash", &id), 200);
    assert_eq!(op("01JDXN00000000000000000903", "asset.restore", &id), 200);
    storage.trouble(Trouble::default());
    assert!(server.get(&format!("/o/{id}")).body == large(0));

    // To another server: everything has to be in the storage first.
    storage.trouble(away.clone());
    assert_eq!(send(&server, 1).status, 201);
    drop(server);
    let on = [("FOTELA_DEBUG_ORIGINALS", OsStr::new("on"))];
    let status = || cli.run_with(&["--json", "originals", "status"], &on);
    assert_eq!(status().code, 2);
    storage.trouble(Trouble::default());
    let known = status();
    assert_eq!((known.code, &known.json()["waiting"]), (1, &json!(1)));
    let server = start(&cli);
    moved(&cli, 2);
    drop(server);
    let done = status();
    assert_eq!((done.code, &done.json()["waiting"]), (0, &json!(0)), "{}", done.stdout);
}

#[test]
fn an_album_is_taken_whole_from_the_storage_and_a_broken_one_does_not_look_whole() {
    let cli = Cli::with_storage();
    let storage = cli.storage.as_ref().unwrap();
    let server = start(&cli);
    for n in 0..3 {
        assert_eq!(send(&server, n).status, 201);
        moved(&cli, n as usize + 1);
    }
    let ids: Vec<_> = (0..3)
        .map(|n| item_named(&server, &format!("large{n}.jpg"))["id"].clone())
        .collect();
    let op = |id: &str, op: &str, args: serde_json::Value| {
        let op = json!({ "op_id": id, "op": op, "args": args });
        let done = server.post("/api/v1/libraries/family/ops", &op.to_string(), &[]);
        assert_eq!(done.status, 200, "{}", String::from_utf8_lossy(&done.body));
    };
    let album = "01JDXN00000000000000000A01";
    op(
        "01JDXN00000000000000000904",
        "album.create",
        json!({ "album_id": album, "title": "All" }),
    );
    op(
        "01JDXN00000000000000000905",
        "album.add",
        json!({ "album_id": album, "assets": ids }),
    );

    let path = format!("/api/v1/albums/{album}/archive");
    let bytes = crate::archive::dechunk(&server.get(&path).body);
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut sizes = Vec::new();
    for n in 0..zip.len() {
        let mut found = Vec::new();
        std::io::Read::read_to_end(&mut zip.by_index(n).unwrap(), &mut found).unwrap();
        assert!((0..3).any(|n| found == large(n)));
        sizes.push(found.len());
    }
    assert_eq!(sizes, [25_000; 3]);

    // A photo this small takes one request.
    storage.trouble(Trouble {
        leaves_after: Some(2),
        ..Default::default()
    });
    let broken = server.get(&path);
    assert!(!broken.body.ends_with(b"0\r\n\r\n"), "it ends as a whole answer does");

    drop(server);
    storage.trouble(Trouble {
        away: true,
        ..Default::default()
    });
    let on = [("FOTELA_DEBUG_ORIGINALS", OsStr::new("on"))];
    let unknown = cli.run_with(&["verify"], &on).ok();
    assert!(
        unknown.stdout.contains("not every original was checked"),
        "{}",
        unknown.stdout
    );
    assert!(unknown.stdout.contains(" 0 errors"), "{}", unknown.stdout);
    storage.trouble(Trouble::default());
    let known = cli.run_with(&["verify"], &on).ok();
    assert!(known.stdout.contains(" 0 errors, 0 warnings"), "{}", known.stdout);
}

#[test]
fn an_outage_is_said_on_every_page_to_the_administrator_and_twice_in_the_log() {
    let cli = Cli::with_storage();
    let storage = cli.storage.as_ref().unwrap();
    let env = [
        ("FOTELA_DEBUG_TUNING", OsStr::new(TUNED)),
        ("FOTELA_DEBUG_ORIGINALS", OsStr::new("on")),
    ];
    let (server, log) = Server::start_captured(&cli, &[], &env);
    assert_eq!(send(&server, 0).status, 201);
    moved(&cli, 1);
    let id = item_named(&server, "large0.jpg")["id"].as_str().unwrap().to_owned();
    let away = || server.get("/api/v1/session").json()["storage_away"] == true;
    let originals = || server.get("/api/admin/server").json()["originals"].clone();
    assert!(!away());
    assert_eq!((&originals()["trouble"], &originals()["away"]), (&json!(null), &json!(false)));

    // Nothing waits, and nobody opens a photo: it is noticed all the same.
    storage.trouble(Trouble {
        deny: Some(("", 403, "InvalidAccessKeyId")),
        ..Default::default()
    });
    wait_for("the session to say it", away);
    let now = originals();
    assert_eq!(
        (&now["trouble"], &now["away"], &now["waiting"]),
        (&json!("key"), &json!(true), &json!(0))
    );
    assert!(now["trouble_since"].is_string());
    // A picture that has to be made from an original that is only there says the same.
    std::fs::remove_dir_all(cli.data().join("derived")).unwrap();
    for path in [format!("/o/{id}"), format!("/t/{id}/1440")] {
        let refused = server.get(&path);
        assert_eq!(
            (refused.status, refused.header("fotela-code")),
            (503, Some("storage_away")),
            "{path}"
        );
    }

    storage.trouble(Trouble::default());
    wait_for("the session to say no more", || !away());
    assert!(server.get(&format!("/o/{id}")).body == large(0));
    assert_eq!(originals()["trouble"], json!(null));
    // The line in the log comes with the mover's next look.
    std::thread::sleep(Duration::from_secs(1));
    drop(server);
    let log = String::from_utf8(log.finish()).unwrap();
    let said: Vec<&str> = log
        .lines()
        .filter(|line| line.contains("the storage of the originals"))
        .collect();
    let of = |words: &str| said.iter().filter(|line| line.contains(words)).count();
    assert_eq!((of("refuses the key"), of("works again")), (1, 1), "{log}");
    assert!(log.contains("InvalidAccessKeyId"), "what the storage said itself: {log}");
}

#[cfg(unix)]
#[test]
fn whoever_runs_the_server_is_told_what_is_wrong_with_the_storage() {
    let cli = Cli::with_storage();
    let socket = cli.dir.path().join("op.sock");
    let config = cli.data().join("config.toml");
    let before = std::fs::read_to_string(&config).unwrap_or_default();
    std::fs::write(&config, format!("{before}\n[operator]\nsocket = {socket:?}\n")).unwrap();
    let _server = start(&cli);
    let said = || cli.run(&["operator", "state"]).ok().stdout;
    assert!(!said().contains("the storage of the originals"), "{}", said());
    cli.storage.as_ref().unwrap().trouble(Trouble {
        away: true,
        ..Default::default()
    });
    wait_for("the operator to be told", || {
        said().contains("the storage of the originals does not answer, since ")
    });
    assert!(said().contains("cannot be opened or downloaded"), "{}", said());
}

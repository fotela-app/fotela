//! The addresses under `/api/v1` that clients not shipped with the server use.

mod common;
use common::*;
use fotela_media::testkit::{JpegSpec, MovSpec, jpeg, mov, photo_jpeg};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::{Duration, Instant};

const ANNA: &str = "anna's long password";
const BEN: &str = "ben's long password";

fn text(reply: &Reply) -> String {
    String::from_utf8_lossy(&reply.body).into_owned()
}

fn with(cookie: &str) -> Vec<(&str, &str)> {
    vec![("Cookie", cookie)]
}

/// Everything recorded in `family`'s journal.
fn journal(cli: &Cli) -> String {
    cli.files("meta/family/journal")
        .into_iter()
        .map(|rel| std::fs::read_to_string(cli.data().join("meta/family/journal").join(rel)).unwrap())
        .collect()
}

/// `family` with its usual files and two clips that have no date, and an
/// empty library `trips`.
fn family() -> Cli {
    let cli = Cli::new();
    for n in 0..2 {
        cli.write(
            &format!("clips/VID_{n}.MOV"),
            &mov(&MovSpec {
                duration_ms: 2500,
                payload: format!("clip {n}").as_bytes(),
                ..Default::default()
            }),
        );
    }
    cli.import().ok();
    cli.run(&["library", "create", "trips"]).ok();
    cli
}

struct People {
    anna: String,
    anna_id: String,
    ben: String,
    ben_id: String,
}

/// Administrator `anna`, and `ben` with a grant on `family` only, both logged in.
fn people(server: &Server) -> People {
    let anna = server.setup("anna", "Anna", ANNA);
    let listed = server.request("/api/accounts", &with(&anna)).json();
    let anna_id = listed["accounts"][0]["account_id"].as_str().unwrap().to_owned();
    let body = json!({ "login": "ben", "name": "ben", "role": "member", "password": BEN });
    let created = server.post("/api/accounts", &body.to_string(), &with(&anna));
    assert_eq!(created.status, 201, "{}", text(&created));
    let ben_id = created.json()["account"]["account_id"].as_str().unwrap().to_owned();
    let granted = server.post(
        &format!("/api/accounts/{ben_id}"),
        &json!({ "grants": [{ "library": "family", "level": "writer" }] }).to_string(),
        &with(&anna),
    );
    assert_eq!(granted.status, 200, "{}", text(&granted));
    let ben = server.login("ben", BEN);
    People {
        anna,
        anna_id,
        ben,
        ben_id,
    }
}

fn op(id: &str, asset: &str) -> String {
    json!({ "op_id": id, "op": "favorite.set", "args": { "assets": [asset], "value": true } }).to_string()
}

/// Status and body, without what differs by itself (a time, a token, an id).
fn same(reply: &Reply) -> (u16, Value) {
    let mut body = reply.json();
    fn clean(v: &mut Value) {
        match v {
            Value::Object(map) => {
                for key in ["last_used", "op_id", "seq"] {
                    map.remove(key);
                }
                map.values_mut().for_each(clean);
            }
            Value::Array(list) => list.iter_mut().for_each(clean),
            _ => {}
        }
    }
    clean(&mut body);
    (reply.status, body)
}

#[test]
fn what_is_supported_is_said_without_logging_in() {
    let cli = family();
    let server = Server::start(&cli);
    let _ = people(&server);
    assert_eq!(server.get("/api/v1/libraries").status, 401);
    let reply = server.get("/api/v1");
    assert_eq!(reply.status, 200, "{}", text(&reply));
    assert_eq!(
        reply.json(),
        json!({
            "versions": [1],
            "limits": { "timeline": 500, "changes": 500 },
            "features": ["timeline", "ops", "uploads", "assets", "changes"],
        })
    );
    assert_eq!(reply.header("cache-control"), Some("no-store"));
    let said = text(&reply);
    for name in ["family", "trips", "anna", "ben", env!("CARGO_PKG_VERSION")] {
        assert!(!said.contains(name), "{name} in {said}");
    }
}

/// The addresses the page used before it had `/api/v1`, removed on 2026-11-30: not even a session is asked for.
#[test]
fn the_unversioned_addresses_that_have_a_version_1_address_are_gone() {
    let cli = family();
    let server = Server::start(&cli);
    let people = people(&server);
    let asset = server.request("/api/v1/libraries/family/timeline", &with(&people.ben)).json()["items"][0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let (token, _) = server.device_login("ben", BEN, "phone");
    let bearer = format!("Bearer {token}");
    let before = journal(&cli);
    let login = json!({ "login": "ben", "password": BEN }).to_string();
    let device = json!({ "login": "ben", "password": BEN, "name": "x" }).to_string();
    for (method, path, body) in [
        ("GET", "/api/session", None),
        ("POST", "/api/session", Some(login)),
        ("DELETE", "/api/session", Some("{}".to_owned())),
        ("GET", "/api/libraries", None),
        ("GET", "/api/timeline?library=family", None),
        (
            "POST",
            "/api/libraries/family/ops",
            Some(op("01JDXN00000000000000000776", &asset)),
        ),
        ("POST", "/api/devices", Some(device)),
        ("GET", "/api/devices", None),
        ("DELETE", "/api/devices/01JDXK3M8Q4T7W2N5R9B6C0FHZ", Some("{}".to_owned())),
    ] {
        let replies = match &body {
            None => vec![server.get(path), server.request(path, &with(&people.ben))],
            Some(body) => vec![
                server.change(method, path, body, &[]),
                server.change(method, path, body, &with(&people.ben)),
                server.bare(method, path, &[("Authorization", bearer.as_str())], Some(body)),
            ],
        };
        for reply in replies {
            assert_eq!(reply.status, 404, "{method} {path}: {}", text(&reply));
            assert!(reply.header("set-cookie").is_none(), "{method} {path}");
            assert!(!text(&reply).contains("fd1_"), "{method} {path}");
        }
    }
    assert_eq!(journal(&cli), before);
    // The session and the device are still there.
    assert_eq!(server.request("/api/v1/libraries", &with(&people.ben)).status, 200);
    let devices = server.request("/api/v1/devices", &with(&people.ben)).json();
    assert_eq!(devices["devices"].as_array().unwrap().len(), 1, "{devices}");
}

#[test]
fn a_library_says_what_the_one_who_asks_may_do_there() {
    let cli = family();
    let photos = cli.dir.path().join("photos");
    std::fs::create_dir_all(&photos).unwrap();
    cli.run(&["library", "create", "shared", "--external", photos.to_str().unwrap()])
        .ok();
    // Before any account everyone may do everything.
    let server = Server::start(&cli);
    let seen = |reply: Reply| -> Vec<(String, String, bool)> {
        assert_eq!(reply.status, 200, "{}", text(&reply));
        let mut list: Vec<_> = reply.json()["libraries"]
            .as_array()
            .unwrap()
            .iter()
            .map(|l| {
                (
                    l["slug"].as_str().unwrap().to_owned(),
                    l["level"].as_str().unwrap().to_owned(),
                    l["uploads"].as_bool().unwrap(),
                )
            })
            .collect();
        list.sort();
        list
    };
    let line = |slug: &str, level: &str, uploads: bool| (slug.to_owned(), level.to_owned(), uploads);
    let all = [
        line("family", "owner", true),
        line("shared", "owner", false),
        line("trips", "owner", true),
    ];
    assert_eq!(seen(server.get("/api/v1/libraries")), all);
    let people = people(&server);
    assert_eq!(seen(server.request("/api/v1/libraries", &with(&people.anna))), all);

    let grant = |grants: Value| {
        let reply = server.post(
            &format!("/api/accounts/{}", people.ben_id),
            &json!({ "grants": grants }).to_string(),
            &with(&people.anna),
        );
        assert_eq!(reply.status, 200, "{}", text(&reply));
    };
    grant(json!([
        { "library": "family", "level": "reader" },
        { "library": "trips", "level": "writer" },
        { "library": "shared", "level": "writer" },
    ]));
    let expected = [
        line("family", "reader", false),
        line("shared", "writer", false),
        line("trips", "writer", true),
    ];
    let (token, _) = server.device_login("ben", BEN, "phone");
    let bearer = format!("Bearer {token}");
    let h = [("Authorization", bearer.as_str())];
    assert_eq!(seen(server.request("/api/v1/libraries", &with(&people.ben))), expected);
    assert_eq!(seen(server.bare("GET", "/api/v1/libraries", &h, None)), expected);

    // What `uploads` says is what an upload is told.
    for (slug, _, uploads) in &expected {
        let reply = server.bare(
            "POST",
            &format!("/api/v1/libraries/{slug}/uploads"),
            &[h[0], ("Fotela-Name", "a.jpg"), ("Upload-Complete", "?0")],
            Some(""),
        );
        assert_eq!(reply.status < 400, *uploads, "{slug}: {} {}", reply.status, text(&reply));
    }

    // Who is asking, by token as by session; and nobody.
    let session = server.bare("GET", "/api/v1/session", &h, None).json();
    assert_eq!(session["account"]["login"], "ben");
    let nobody = server.get("/api/v1/session").json();
    assert_eq!(nobody, json!({ "setup": false, "no_login": false }));
    // A device's first use is there once it was used, and not before.
    let (_, unused) = server.device_login("ben", BEN, "tablet");
    let devices = server.bare("GET", "/api/v1/devices", &h, None).json();
    for device in devices["devices"].as_array().unwrap() {
        assert_eq!(device.get("last_used").is_some(), device["device_id"] != unused, "{device}");
    }
}

#[test]
fn an_operation_at_the_version_1_address_is_recorded() {
    let cli = family();
    let server = Server::start(&cli);
    let people = people(&server);
    let items = server.request("/api/v1/libraries/family/timeline", &with(&people.ben)).json();
    let asset = items["items"][0]["id"].as_str().unwrap().to_owned();
    let id = "01JDXN00000000000000000777";
    let reply = server.post("/api/v1/libraries/family/ops", &op(id, &asset), &with(&people.ben));
    assert_eq!(reply.status, 200, "{}", text(&reply));
    let recorded = journal(&cli);
    let line = recorded
        .lines()
        .find(|l| l.contains(id))
        .expect("the operation is in the journal");
    assert!(line.contains(&format!("\"actor\":\"user:{}\"", people.ben_id)), "{line}");
    assert!(!line.contains(&people.anna_id));
}

#[test]
fn a_device_logs_in_at_the_version_1_address_and_its_token_works() {
    let cli = family();
    let server = Server::start(&cli);
    let people = people(&server);
    let body = json!({ "login": "ben", "password": BEN, "name": "phone" }).to_string();
    let reply = server.bare("POST", "/api/v1/devices", &[], Some(&body));
    assert_eq!(reply.status, 201, "{}", text(&reply));
    let token = reply.json()["token"].as_str().unwrap().to_owned();
    assert!(token.starts_with("fd1_"));
    let bearer = format!("Bearer {token}");
    let h = [("Authorization", bearer.as_str())];
    let libraries = server.bare("GET", "/api/v1/libraries", &h, None);
    assert_eq!(libraries.status, 200, "{}", text(&libraries));
    assert_eq!(libraries.json()["libraries"].as_array().unwrap().len(), 1);
    let timeline = server.bare("GET", "/api/v1/libraries/family/timeline", &h, None);
    assert_eq!(timeline.status, 200);
    let items = timeline.json();
    let asset = items["items"][0]["id"].as_str().unwrap();
    let id = "01JDXN00000000000000000778";
    let done = server.bare("POST", "/api/v1/libraries/family/ops", &h, Some(&op(id, asset)));
    assert_eq!(done.status, 200, "{}", text(&done));
    let _ = people;
}

#[test]
fn the_version_1_device_login_takes_only_json() {
    let cli = family();
    let server = Server::start(&cli);
    let _ = people(&server);
    let body = json!({ "login": "ben", "password": BEN, "name": "phone" }).to_string();
    for content_type in ["application/octet-stream", "text/plain"] {
        let reply = server.bare("POST", "/api/v1/devices", &[("Content-Type", content_type)], Some(&body));
        assert_eq!(reply.status, 415, "{content_type}: {}", text(&reply));
        assert!(!text(&reply).contains("fd1_"));
    }
}

#[test]
fn a_foreign_page_cannot_use_the_version_1_addresses() {
    let cli = family();
    let server = Server::start(&cli);
    let people = people(&server);
    let asset = server.request("/api/v1/libraries/family/timeline", &with(&people.ben)).json()["items"][0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let evil = ("Origin", "https://evil.example");
    let login = json!({ "login": "ben", "password": BEN }).to_string();
    let device = json!({ "login": "ben", "password": BEN, "name": "x" }).to_string();
    let before = journal(&cli);
    let cookie = people.ben.as_str();
    let cases = [
        ("POST", "/api/v1/session", login.clone()),
        (
            "POST",
            "/api/v1/libraries/family/ops",
            op("01JDXN00000000000000000779", &asset),
        ),
        ("POST", "/api/v1/devices", device.clone()),
        ("DELETE", "/api/v1/session", "{}".to_owned()),
        ("DELETE", "/api/v1/devices/01JDXK3M8Q4T7W2N5R9B6C0FHZ", "{}".to_owned()),
    ];
    for (method, path, body) in cases {
        let reply = server.change(method, path, &body, &[("Cookie", cookie), evil]);
        assert_eq!(reply.status, 403, "{method} {path}: {}", text(&reply));
        assert!(reply.header("set-cookie").is_none(), "{method} {path}");
        assert!(!text(&reply).contains("fd1_"), "{method} {path}");
    }
    assert_eq!(journal(&cli), before);
    assert!(
        !server
            .request("/api/v1/devices", &with(cookie))
            .json()
            .to_string()
            .contains("\"x\""),
        "no device was made"
    );
    // The session survived the refused log-out.
    assert_eq!(server.request("/api/v1/libraries", &with(cookie)).status, 200);
}

/// `family` as above, with one picture in `trips` too.
fn family_and_trips() -> Cli {
    let cli = family();
    let src = cli.dir.path().join("trips-src");
    std::fs::create_dir_all(&src).unwrap();
    let bytes = jpeg(&JpegSpec {
        date_time_original: Some("2022:05:05 10:00:00"),
        payload: b"in trips",
        ..Default::default()
    });
    std::fs::write(src.join("beach.jpg"), bytes).unwrap();
    cli.run(&["import", src.to_str().unwrap(), "--library", "trips"]).ok();
    cli
}

fn first_item(server: &Server, slug: &str, cookie: &str) -> Value {
    let list = server
        .request(&format!("/api/v1/libraries/{slug}/timeline"), &with(cookie))
        .json();
    list["items"][0].clone()
}

fn changes_at(server: &Server, slug: &str, query: &str, cookie: &str) -> Reply {
    server.request(&format!("/api/v1/libraries/{slug}/changes{query}"), &with(cookie))
}

/// The asset ids of a page of changes.
fn ids_of(page: &Value) -> Vec<String> {
    page["changes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| c["kind"] == "asset")
        .map(|c| c["id"].as_str().unwrap().to_owned())
        .collect()
}

#[test]
fn an_asset_is_answered_in_full() {
    let cli = family();
    let server = Server::start(&cli);
    let people = people(&server);
    let item = first_item(&server, "family", &people.ben);
    let id = item["id"].as_str().unwrap();
    for cookie in [&people.anna, &people.ben] {
        let reply = server.request(&format!("/api/v1/assets/{id}"), &with(cookie));
        assert_eq!(reply.status, 200, "{}", text(&reply));
        assert_eq!(reply.header("cache-control"), Some("no-store"));
        let detail = reply.json();
        assert_eq!(detail["id"], item["id"]);
        assert_eq!(detail["name"], item["name"]);
        assert_eq!(detail["favorite"], false);
        assert!(!detail["files"].as_array().unwrap().is_empty(), "{detail}");
        let said = text(&reply);
        for private in ["originals/", "x:1:", "locator", "password", "fd1_"] {
            assert!(!said.contains(private), "{private} in {said}");
        }
    }
    // A change shows in the next answer.
    let done = server.post(
        "/api/v1/libraries/family/ops",
        &op("01JDXN00000000000000000801", id),
        &with(&people.ben),
    );
    assert_eq!(done.status, 200, "{}", text(&done));
    let after = server.request(&format!("/api/v1/assets/{id}"), &with(&people.ben)).json();
    assert_eq!(after["favorite"], true);
}

#[test]
fn an_asset_that_is_not_there_is_404() {
    let cli = family();
    let server = Server::start(&cli);
    let people = people(&server);
    // Well formed, and not in any library.
    for cookie in [&people.anna, &people.ben] {
        let reply = server.request("/api/v1/assets/01JDXN00000000000000000999", &with(cookie));
        assert_eq!(reply.status, 404, "{}", text(&reply));
        assert_eq!(reply.header("cache-control"), Some("no-store"));
    }
    // The control: an asset that is there answers.
    let id = first_item(&server, "family", &people.anna)["id"].as_str().unwrap().to_owned();
    assert_eq!(
        server.request(&format!("/api/v1/assets/{id}"), &with(&people.anna)).status,
        200
    );
}

#[test]
fn a_member_without_a_grant_gets_404_whatever_the_position() {
    let cli = family_and_trips();
    let server = Server::start(&cli);
    let people = people(&server);
    // The control: for someone it is granted to, the library and its asset answer.
    let trips_asset = first_item(&server, "trips", &people.anna)["id"].as_str().unwrap().to_owned();
    let page = changes_at(&server, "trips", "", &people.anna);
    assert_eq!(page.status, 200, "{}", text(&page));
    assert_eq!(ids_of(&page.json()), std::slice::from_ref(&trips_asset));
    let valid = format!("?after={}", page.json()["next"].as_str().unwrap());
    assert_eq!(changes_at(&server, "trips", &valid, &people.anna).status, 200);
    assert_eq!(
        server
            .request(&format!("/api/v1/assets/{trips_asset}"), &with(&people.anna))
            .status,
        200
    );

    let missing = server.request("/api/v1/libraries/nowhere/changes", &with(&people.ben));
    let missing = same(&missing);
    assert_eq!(missing.0, 404);
    for query in [
        "".to_owned(),
        valid,
        "?after=abc.1.xyz".to_owned(),
        "?after=".to_owned(),
        "?after=not%20a%20position".to_owned(),
        "?limit=1".to_owned(),
    ] {
        let reply = changes_at(&server, "trips", &query, &people.ben);
        assert_eq!(same(&reply), missing, "{query}");
    }
    let reply = server.request(&format!("/api/v1/assets/{trips_asset}"), &with(&people.ben));
    assert_eq!(reply.status, 404);
    let unknown = server.request("/api/v1/assets/01JDXN00000000000000000999", &with(&people.ben));
    assert_eq!(same(&reply), same(&unknown));
}

#[test]
fn a_device_token_follows_a_library() {
    let cli = family();
    let server = Server::start(&cli);
    let people = people(&server);
    let (token, _) = server.device_login("ben", BEN, "phone");
    let bearer = format!("Bearer {token}");
    let h = [("Authorization", bearer.as_str())];
    let first = server.bare("GET", "/api/v1/libraries/family/changes?limit=500", &h, None);
    assert_eq!(first.status, 200, "{}", text(&first));
    let first = first.json();
    assert_eq!(first["more"], false);
    // The two clips and the twelve assets of the usual files.
    assert_eq!(ids_of(&first).len(), 14, "{first}");
    let position = first["next"].as_str().unwrap();

    let nothing = server.bare("GET", &format!("/api/v1/libraries/family/changes?after={position}"), &h, None);
    assert_eq!(nothing.status, 200);
    assert!(ids_of(&nothing.json()).is_empty());

    let asset = first_item(&server, "family", &people.ben)["id"].as_str().unwrap().to_owned();
    let done = server.bare(
        "POST",
        "/api/v1/libraries/family/ops",
        &h,
        Some(&op("01JDXN00000000000000000802", &asset)),
    );
    assert_eq!(done.status, 200, "{}", text(&done));
    let next = server.bare("GET", &format!("/api/v1/libraries/family/changes?after={position}"), &h, None);
    assert_eq!(next.status, 200, "{}", text(&next));
    let next = next.json();
    assert_eq!(ids_of(&next), [asset]);
    assert_eq!(next["changes"][0]["asset"]["favorite"], true);
    // And from the new position, nothing more.
    let again = server.bare(
        "GET",
        &format!("/api/v1/libraries/family/changes?after={}", next["next"].as_str().unwrap()),
        &h,
        None,
    );
    assert!(ids_of(&again.json()).is_empty());
}

/// Send one photo as an upload, in one request.
fn upload_photo(server: &Server, name: &str, bytes: &[u8]) {
    let mut request = format!(
        "POST /api/v1/libraries/family/uploads HTTP/1.1\r\nHost: {a}\r\nOrigin: http://{a}\r\nX-Fotela-Request: 1\r\nConnection: close\r\nFotela-Name: {name}\r\nContent-Length: {n}\r\n\r\n",
        a = server.addr,
        n = bytes.len()
    )
    .into_bytes();
    request.extend_from_slice(bytes);
    let mut stream = TcpStream::connect(&server.addr).unwrap();
    stream.write_all(&request).unwrap();
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).unwrap();
    let said = String::from_utf8_lossy(&raw).to_lowercase();
    assert!(said.contains("fotela-outcome"), "{said}");
}

#[test]
fn an_upload_and_a_watched_file_appear_among_the_changes() {
    const TUNING: &str = "batch_files=4,durable=0,segment_max_records=3,password_memory_kib=64,password_passes=1,watch_settle_ms=150,watch_scan_every_ms=300,watch_batch_files=4";
    let cli = Cli::new();
    let phone = cli.dir.path().join("phone");
    std::fs::create_dir_all(&phone).unwrap();
    cli.run(&["watch", "add", phone.to_str().unwrap(), "--library", "family"])
        .ok();
    let (server, _) = Server::start_plain(&cli, &[("FOTELA_DEBUG_TUNING", OsStr::new(TUNING))]);
    let start = server.get("/api/v1/libraries/family/changes?limit=500").json();
    assert!(ids_of(&start).is_empty());
    let position = start["next"].as_str().unwrap().to_owned();

    let dated = |label: &str, date: &str| {
        jpeg(&JpegSpec {
            date_time_original: Some(date),
            payload: label.as_bytes(),
            ..Default::default()
        })
    };
    upload_photo(&server, "sent.jpg", &dated("sent", "2021:04:01 08:00:00"));
    std::fs::write(phone.join("dropped.jpg"), dated("dropped", "2021:04:02 08:00:00")).unwrap();

    let begun = Instant::now();
    loop {
        let page = server.get(&format!("/api/v1/libraries/family/changes?after={position}&limit=500"));
        assert_eq!(page.status, 200, "{}", text(&page));
        let page = page.json();
        let mut names: Vec<&str> = page["changes"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|c| c["asset"]["name"].as_str())
            .collect();
        names.sort();
        if names == ["dropped.jpg", "sent.jpg"] {
            break;
        }
        assert!(begun.elapsed() < Duration::from_secs(60), "only {names:?} after a minute");
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[test]
fn a_position_survives_a_killed_server() {
    let cli = family();
    let mut first = Server::start(&cli);
    let people = people(&first);
    let (token, _) = first.device_login("ben", BEN, "phone");
    let bearer = format!("Bearer {token}");
    let h = [("Authorization", bearer.as_str())];
    let page = first
        .bare("GET", "/api/v1/libraries/family/changes?limit=500", &h, None)
        .json();
    let position = page["next"].as_str().unwrap().to_owned();
    let asset = first_item(&first, "family", &people.ben)["id"].as_str().unwrap().to_owned();
    let done = first.post(
        "/api/v1/libraries/family/ops",
        &op("01JDXN00000000000000000803", &asset),
        &with(&people.ben),
    );
    assert_eq!(done.status, 200, "{}", text(&done));
    first.child.kill().unwrap();
    first.child.wait().unwrap();
    drop(first);

    let second = Server::start(&cli);
    let next = second.bare("GET", &format!("/api/v1/libraries/family/changes?after={position}"), &h, None);
    assert_eq!(next.status, 200, "{}", text(&next));
    let next = next.json();
    assert_eq!(ids_of(&next), [asset]);
    assert_eq!(next["changes"][0]["asset"]["favorite"], true);
}

#[test]
fn a_position_from_before_a_rebuild_is_410() {
    let cli = family();
    let mut first = Server::start(&cli);
    let anna = first.setup("anna", "Anna", ANNA);
    let page = changes_at(&first, "family", "?limit=500", &anna).json();
    let position = page["next"].as_str().unwrap().to_owned();
    first.child.kill().unwrap();
    first.child.wait().unwrap();
    drop(first);
    for name in ["index.db", "index.db-wal", "index.db-shm"] {
        let _ = std::fs::remove_file(cli.data().join("db").join(name));
    }
    assert!(!cli.data().join("db/index.db").exists());

    let second = Server::start(&cli);
    let anna = second.login("anna", ANNA);
    let stale = changes_at(&second, "family", &format!("?after={position}"), &anna);
    assert_eq!(stale.status, 410, "{}", text(&stale));
    assert_eq!(stale.header("cache-control"), Some("no-store"));
    assert_eq!(
        stale.json(),
        json!({
            "error": "this position cannot be continued; read the library from the start",
            "start_over": true,
        })
    );
    // The control: starting over works, and its position continues.
    let again = changes_at(&second, "family", "?limit=500", &anna);
    assert_eq!(again.status, 200);
    let fresh = again.json();
    assert_eq!(ids_of(&fresh).len(), 14);
    let next = changes_at(
        &second,
        "family",
        &format!("?after={}", fresh["next"].as_str().unwrap()),
        &anna,
    );
    assert_eq!(next.status, 200);
}

#[test]
fn text_that_is_not_a_position_is_400() {
    let cli = family();
    let server = Server::start(&cli);
    let people = people(&server);
    for after in [
        "",
        "x",
        "a.b",
        "a.1",
        "a.1.b.c",
        "a.-1.b",
        "a.1.b%20c",
        "%00",
        "a.99999999999999999999999.b",
    ] {
        let reply = changes_at(&server, "family", &format!("?after={after}"), &people.ben);
        assert_eq!(reply.status, 400, "{after:?}: {}", text(&reply));
        assert_eq!(reply.header("cache-control"), Some("no-store"));
        assert!(reply.json()["error"].is_string());
    }
    // The control: a real position is not refused.
    let page = changes_at(&server, "family", "", &people.ben).json();
    let ok = changes_at(
        &server,
        "family",
        &format!("?after={}", page["next"].as_str().unwrap()),
        &people.ben,
    );
    assert_eq!(ok.status, 200);
}

/// Every field of an answer with its type, one line each: `a.b: string`, `a[].c: number`.
fn fields(value: &Value) -> BTreeSet<String> {
    fn walk(value: &Value, at: &str, out: &mut BTreeSet<String>) {
        match value {
            Value::Object(map) => {
                for (key, value) in map {
                    let path = if at.is_empty() { key.clone() } else { format!("{at}.{key}") };
                    walk(value, &path, out);
                }
            }
            Value::Array(list) => {
                out.insert(format!("{at}: array"));
                for value in list {
                    walk(value, &format!("{at}[]"), out);
                }
            }
            Value::String(_) => drop(out.insert(format!("{at}: string"))),
            Value::Number(_) => drop(out.insert(format!("{at}: number"))),
            Value::Bool(_) => drop(out.insert(format!("{at}: bool"))),
            Value::Null => drop(out.insert(format!("{at}: null"))),
        }
    }
    let mut out = BTreeSet::new();
    walk(value, "", &mut out);
    out
}

#[test]
fn version_1_answers_have_exactly_these_fields() {
    let cli = Cli::new();
    cli.write(
        "full/full.jpg",
        &photo_jpeg(
            &JpegSpec {
                date_time_original: Some("2022:05:06 07:08:09"),
                offset_time_original: Some("+02:00"),
                make: Some("Apple"),
                model: Some("iPhone 8"),
                orientation: Some(6),
                gps: Some((48.5, 11.25)),
                payload: b"full",
                ..Default::default()
            },
            400,
            200,
        ),
    );
    cli.write(
        "clips/VID_1.MOV",
        &mov(&MovSpec {
            duration_ms: 2500,
            payload: b"clip",
            ..Default::default()
        }),
    );
    cli.import().ok();
    let server = Server::start(&cli);
    let nobody = server.get("/api/v1/session");
    let people = people(&server);
    let c = with(&people.ben);
    let get = |path: &str| -> Value {
        let reply = server.request(path, &c);
        assert_eq!(reply.status, 200, "{path}: {}", text(&reply));
        reply.json()
    };
    let timeline = get("/api/v1/libraries/family/timeline");
    let named = |name: &str| -> String {
        let items = timeline["items"].as_array().unwrap();
        let item = items.iter().find(|i| i["name"] == name).unwrap();
        item["id"].as_str().unwrap().to_owned()
    };
    let (full, live) = (named("full.jpg"), named("IMG_1.HEIC"));
    let mut n = 900;
    let mut record = |name: &str, args: Value| -> Value {
        n += 1;
        let body = json!({ "op_id": format!("01JDXN00000000000000000{n}"), "op": name, "args": args });
        let reply = server.post("/api/v1/libraries/family/ops", &body.to_string(), &c);
        assert_eq!(reply.status, 200, "{name}: {}", text(&reply));
        reply.json()
    };
    let recorded = record("favorite.set", json!({ "assets": [full], "value": true }));
    record("tag.add", json!({ "assets": [full], "tag": "Beach" }));
    record("album.create", json!({ "album_id": "A1", "title": "One" }));
    record("album.create", json!({ "album_id": "A2", "title": "Two" }));
    record("album.add", json!({ "album_id": "A1", "assets": [full] }));
    record("field.set", json!({ "asset": full, "name": "title", "value": "T" }));
    record("field.set", json!({ "asset": full, "name": "description", "value": "D" }));
    record("asset.trash", json!({ "assets": [full] }));
    let start = get("/api/v1/libraries/family/changes");
    record("album.delete", json!({ "album_id": "A2" }));
    let next = get(&format!(
        "/api/v1/libraries/family/changes?after={}",
        start["next"].as_str().unwrap()
    ));
    let entry = |page: &Value, id: &str| -> Value {
        let list = page["changes"].as_array().unwrap();
        list.iter().find(|e| e["id"] == id).unwrap().clone()
    };
    let login = json!({ "login": "ben", "password": BEN, "name": "phone" }).to_string();
    let device = server.bare("POST", "/api/v1/devices", &[], Some(&login)).json();
    let has = server.post(
        "/api/v1/libraries/family/has",
        &json!({ "hashes": ["0".repeat(64)] }).to_string(),
        &c,
    );
    const ITEM: &str = "items: array; items[].captured: string; items[].id: string; items[].live_video: bool; \
         items[].mime: string; items[].name: string; items[].thumb: bool; items[].version: string";
    const UNDATED: &str = "items: array; items[].duration_ms: number; items[].id: string; items[].mime: string; \
         items[].name: string; items[].thumb: bool; items[].version: string";
    const FULL: &str = "albums: array; albums[]: string; camera_make: string; camera_model: string; captured: string; \
         captured_offset_min: number; description: string; favorite: bool; files: array; files[].content_hash: string; \
         files[].mime: string; files[].name: string; files[].role: string; files[].size: number; gps.lat: number; \
         gps.lon: number; height: number; id: string; imported_at: string; mime: string; name: string; \
         orientation: number; sort_ts: number; tags: array; tags[]: string; thumb: bool; title: string; \
         trashed_at: string; version: string; width: number";
    const LIVE: &str = "albums: array; captured: string; favorite: bool; files: array; files[].content_hash: string; \
         files[].mime: string; files[].name: string; files[].role: string; files[].size: number; id: string; \
         imported_at: string; live_video: bool; mime: string; name: string; sort_ts: number; tags: array; thumb: bool; \
         version: string";
    const VIDEO: &str = "albums: array; duration_ms: number; favorite: bool; files: array; files[].content_hash: string; \
         files[].mime: string; files[].name: string; files[].role: string; files[].size: number; id: string; \
         imported_at: string; mime: string; name: string; sort_ts: number; tags: array; thumb: bool; version: string";
    const ACCOUNT: &str = "account.account_id: string; account.login: string; account.name: string; account.role: string";
    let undated = get("/api/v1/libraries/family/timeline?undated=1");
    let video = undated["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["name"] == "VID_1.MOV")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let answers = [
        (
            "what is supported",
            get("/api/v1"),
            "features: array; features[]: string; limits.changes: number; limits.timeline: number; versions: array; versions[]: number"
                .to_owned(),
        ),
        (
            "the session before any account",
            nobody.json(),
            "no_login: bool; setup: bool".to_owned(),
        ),
        (
            "the session of a person",
            get("/api/v1/session"),
            format!("{ACCOUNT}; no_login: bool; setup: bool"),
        ),
        (
            "the libraries",
            get("/api/v1/libraries"),
            "libraries: array; libraries[].dated: number; libraries[].level: string; libraries[].library_id: string; \
             libraries[].name: string; libraries[].slug: string; libraries[].trashed: number; libraries[].undated: number; \
             libraries[].uploads: bool"
                .to_owned(),
        ),
        ("a timeline", timeline.clone(), format!("{ITEM}; more: bool")),
        (
            "the trash",
            get("/api/v1/libraries/family/trash"),
            "items: array; items[].captured: string; items[].id: string; items[].kept_until: string; items[].mime: string; \
             items[].name: string; items[].thumb: bool; items[].trashed_at: string; items[].version: string; more: bool"
                .to_owned(),
        ),
        ("an undated timeline", undated, format!("{UNDATED}; more: bool")),
        (
            "a page of a timeline",
            get("/api/v1/libraries/family/timeline?limit=2"),
            format!("{ITEM}; more: bool; next: string"),
        ),
        ("an operation", recorded, "duplicate: bool; op_id: string; seq: number".to_owned()),
        ("an asset", get(&format!("/api/v1/assets/{full}")), FULL.to_owned()),
        ("a Live Photo", get(&format!("/api/v1/assets/{live}")), LIVE.to_owned()),
        ("a video", get(&format!("/api/v1/assets/{video}")), VIDEO.to_owned()),
        ("the changed asset", entry(&start, &full)["asset"].clone(), FULL.to_owned()),
        ("the changed Live Photo", entry(&start, &live)["asset"].clone(), LIVE.to_owned()),
        (
            "an album that is there",
            entry(&start, "A1"),
            "album.id: string; album.title: string; id: string; kind: string".to_owned(),
        ),
        (
            "an album that is gone",
            entry(&next, "A2"),
            "gone: bool; id: string; kind: string".to_owned(),
        ),
        (
            "a device login",
            device,
            format!("{ACCOUNT}; device_id: string; token: string"),
        ),
        (
            "the devices, one of them not used yet",
            get("/api/v1/devices"),
            "devices: array; devices[].created: string; devices[].device_id: string; \
             devices[].name: string"
                .to_owned(),
        ),
        (
            "what the library has",
            has.json(),
            "missing: array; missing[]: string; purged: array; trashed: array".to_owned(),
        ),
        (
            "something that is not there",
            server.request("/api/v1/assets/none", &c).json(),
            "error: string".to_owned(),
        ),
        (
            "a position that cannot be continued",
            server
                .request("/api/v1/libraries/family/changes?after=other.1.view", &c)
                .json(),
            "error: string; start_over: bool".to_owned(),
        ),
    ];
    for (what, answer, expected) in answers {
        let expected: BTreeSet<String> = expected.split("; ").map(str::to_owned).collect();
        assert_eq!(fields(&answer), expected, "{what}");
    }
    let mut keys: Vec<&str> = start.as_object().unwrap().keys().map(String::as_str).collect();
    keys.sort();
    assert_eq!(keys, ["changes", "more", "next"]);
    assert!(start["more"].is_boolean() && start["next"].is_string());
    assert_eq!(entry(&start, &full)["kind"], "asset");
    assert_eq!(entry(&start, "A1")["kind"], "album");
    assert_eq!(entry(&next, "A2")["gone"], true);
}

#[test]
fn guesses_at_the_session_slow_the_device_login() {
    /// Three failures lock the pair for longer than the test runs.
    const LOCKING: &str =
        "password_memory_kib=64,password_passes=1,login_lock_after=3,login_delay_after=100,login_lock_ms=600000";
    let cli = family();
    // The account is made first, by a server that does not matter here.
    let server = Server::start(&cli);
    let _ = people(&server);
    drop(server);
    let (server, _) = Server::start_plain_args(&cli, &[], &[("FOTELA_DEBUG_TUNING", OsStr::new(LOCKING))]);
    let guess = |path: &str, password: &str| -> u16 {
        let body = if path.ends_with("/session") {
            json!({ "login": "ben", "password": password })
        } else {
            json!({ "login": "ben", "password": password, "name": "x" })
        };
        server.post(path, &body.to_string(), &[]).status
    };
    // One table of failures, whichever address is used.
    for path in ["/api/v1/session", "/api/v1/session", "/api/v1/devices"] {
        assert_eq!(guess(path, "wrong"), 401, "{path}");
    }
    for path in ["/api/v1/session", "/api/v1/devices"] {
        assert_eq!(guess(path, BEN), 429, "{path}, with the right password");
    }
}

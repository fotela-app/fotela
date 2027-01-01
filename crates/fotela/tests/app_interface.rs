//! The addresses under `/api/v1` that clients not shipped with the server use.

use crate::common;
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
    ben: String,
    ben_id: String,
}

/// Administrator `anna`, and `ben` with a grant on `family` only, both logged in.
fn people(server: &Server) -> People {
    let anna = server.setup("anna", "Anna", ANNA);
    let body = json!({ "login": "ben", "name": "ben", "role": "member", "password": BEN });
    let created = server.post("/api/v1/accounts", &body.to_string(), &with(&anna));
    assert_eq!(created.status, 201, "{}", text(&created));
    let ben_id = created.json()["account"]["account_id"].as_str().unwrap().to_owned();
    let granted = server.post(
        &format!("/api/v1/accounts/{ben_id}"),
        &json!({ "grants": [{ "library": "family", "level": "writer" }] }).to_string(),
        &with(&anna),
    );
    assert_eq!(granted.status, 200, "{}", text(&granted));
    let ben = server.login("ben", BEN);
    People { anna, ben, ben_id }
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
fn what_is_supported_is_said_to_anyone_and_a_request_that_cannot_be_answered_gets_an_error_with_its_code() {
    let cli = family();
    let server = Server::start(&cli);
    let people = people(&server);
    let (anna, ben) = (with(&people.anna), with(&people.ben));

    // What is supported, without logging in, and with no name of anything here.
    assert_eq!(server.get("/api/v1/libraries").status, 401);
    let reply = server.get("/api/v1");
    assert_eq!(reply.status, 200, "{}", text(&reply));
    assert_eq!(
        reply.json(),
        json!({
            "versions": [1],
            "limits": { "timeline": 500, "changes": 500 },
            "features": ["timeline", "ops", "uploads", "assets", "changes", "months", "collections", "sharing", "archive", "jpeg", "faces", "server", "found", "search", "similar"],
        })
    );
    assert_eq!(reply.header("cache-control"), Some("no-store"));
    assert_eq!(reply.header("fotela-code"), None);
    let said = text(&reply);
    for name in ["family", "trips", "anna", "ben", env!("CARGO_PKG_VERSION")] {
        assert!(!said.contains(name), "{name} in {said}");
    }

    // Every error carries its code, in the body and in the `Fotela-Code` header.
    let bad = [("Authorization", "Bearer not-a-token")];
    let timeline = "/api/v1/libraries/family/timeline?limit=abc";
    for (what, reply, status, code) in [
        ("a bad token", server.request("/api/v1/libraries", &bad), 401, "log_in"),
        ("a bad token on an open route", server.request("/api/v1", &bad), 401, "log_in"),
        ("an unknown path", server.get("/api/v1/no-such-route"), 404, "not_found"),
        ("a malformed query", server.request(timeline, &anna), 400, "bad_request"),
        (
            "a malformed address",
            server.request("/t/some-asset/abc", &anna),
            400,
            "bad_request",
        ),
        (
            "a wrong method",
            server.change("DELETE", "/api/v1", "", &[]),
            405,
            "method_not_allowed",
        ),
        (
            "another wrong method",
            server.change("PUT", "/api/v1", "{}", &[]),
            405,
            "method_not_allowed",
        ),
    ] {
        assert_eq!(reply.status, status, "{what}: {}", text(&reply));
        assert_eq!(reply.header("content-type"), Some("application/json"), "{what}");
        assert_eq!(reply.json()["code"], code, "{what}: {}", text(&reply));
        assert!(reply.json()["error"].is_string(), "{what}: {}", text(&reply));
        assert_eq!(reply.header("fotela-code"), Some(code), "{what}");
    }
    // An answer to HEAD has no body, but keeps the header.
    let head = server.head("/api/v1/libraries", &bad);
    assert_eq!(head.status, 401, "HEAD with a bad token");
    assert_eq!(head.header("fotela-code"), Some("log_in"), "HEAD with a bad token");

    // An asset id that is well formed, and not in any library, is 404. One that is there answers.
    for who in [&anna, &ben] {
        let reply = server.request("/api/v1/assets/01JDXN00000000000000000999", who);
        assert_eq!(reply.status, 404, "an unknown asset: {}", text(&reply));
        assert_eq!(reply.header("cache-control"), Some("no-store"), "an unknown asset");
    }
    let id = first_item(&server, "family", &people.anna)["id"].as_str().unwrap().to_owned();
    let there = server.request(&format!("/api/v1/assets/{id}"), &anna);
    assert_eq!(there.status, 200, "an asset that is there");

    // Text that is not a position is 400. A real position is not refused.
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
        assert_eq!(reply.status, 400, "the position {after:?}: {}", text(&reply));
        assert_eq!(reply.header("cache-control"), Some("no-store"), "the position {after:?}");
        assert!(reply.json()["error"].is_string(), "the position {after:?}");
    }
    let page = changes_at(&server, "family", "", &people.ben).json();
    let real = format!("?after={}", page["next"].as_str().unwrap());
    let ok = changes_at(&server, "family", &real, &people.ben);
    assert_eq!(ok.status, 200, "a real position");

    // What is not a month, or not a place in one, is 400. A month with nothing in it is empty.
    for bad in [
        "2024-13",
        "last",
        "2024-1",
        "2024-00",
        "20240-1",
        "2020-01?after=2019-06-01T08:00:00.abc",
        "2020-01?after=junk",
    ] {
        let reply = server.request(&format!("/api/v1/libraries/family/months/{bad}"), &ben);
        assert_eq!(reply.status, 400, "the month {bad}: {}", text(&reply));
    }
    let empty = server.request("/api/v1/libraries/family/months/1999-01", &ben);
    assert_eq!(empty.status, 200, "an empty month: {}", text(&empty));
    assert_eq!(empty.json(), json!({ "items": [], "more": false }), "an empty month");
    assert_eq!(empty.header("cache-control"), Some("no-store"), "an empty month");

    // A collection needs exactly one filter.
    for route in ["assets", "assets/ids"] {
        let ask = |query: &str| server.request(&format!("/api/v1/libraries/family/{route}{query}"), &ben);
        for query in ["", "?album=A1&tag=x", "?favorite=1&undated=1", "?favorite=2", "?undated=yes"] {
            let reply = ask(query);
            assert_eq!(reply.status, 400, "{route}{query}: {}", text(&reply));
        }
        let no_album = ask("?album=nosuch");
        assert_eq!(no_album.status, 404, "{route}, an unknown album: {}", text(&no_album));
        let no_tag = ask("?tag=nobody%20has%20this");
        assert_eq!(no_tag.status, 200, "{route}, an unknown tag: {}", text(&no_tag));
        let answer = no_tag.json();
        let empty = answer.get("items").or(answer.get("ids")).unwrap();
        assert_eq!(empty, &json!([]), "{route}, an unknown tag");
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
            &format!("/api/v1/accounts/{}", people.ben_id),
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
            "code": "start_over",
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

/// A picture of blocks of grey that `seed` decides: the same seed at another size is a copy.
fn png(seed: u64, width: u32, height: u32) -> Vec<u8> {
    let grey = |column: u32, row: u32| {
        let cell = seed * 64 + u64::from(row * 8 + column);
        (blake3::hash(&cell.to_le_bytes()).as_bytes()[0] / 2) + 60
    };
    let mut raw = Vec::new();
    for y in 0..height {
        raw.push(0);
        for x in 0..width {
            let g = grey(x * 8 / width, y * 6 / height);
            raw.extend_from_slice(&[g, g, g]);
        }
    }
    let mut packed = vec![0x78, 0x01];
    let blocks = raw.chunks(65_535).count();
    for (i, block) in raw.chunks(65_535).enumerate() {
        packed.push(u8::from(i + 1 == blocks));
        let length = block.len() as u16;
        packed.extend_from_slice(&length.to_le_bytes());
        packed.extend_from_slice(&(!length).to_le_bytes());
        packed.extend_from_slice(block);
    }
    let (a, b) = raw.iter().fold((1u32, 0u32), |(a, b), &byte| {
        let a = (a + u32::from(byte)) % 65_521;
        (a, (b + a) % 65_521)
    });
    packed.extend_from_slice(&(b << 16 | a).to_be_bytes());

    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut chunk = |kind: &[u8], data: &[u8]| {
        png.extend_from_slice(&(data.len() as u32).to_be_bytes());
        let body = [kind, data].concat();
        let crc = !body.iter().fold(!0u32, |mut crc, &byte| {
            crc ^= u32::from(byte);
            for _ in 0..8 {
                crc = (crc >> 1) ^ (0xedb8_8320 & (crc & 1).wrapping_neg());
            }
            crc
        });
        png.extend_from_slice(&body);
        png.extend_from_slice(&crc.to_be_bytes());
    };
    let header = [&width.to_be_bytes()[..], &height.to_be_bytes(), &[8, 2, 0, 0, 0]].concat();
    chunk(b"IHDR", &header);
    chunk(b"IDAT", &packed);
    chunk(b"IEND", &[]);
    png
}

const SIMILAR: &str = "/api/v1/libraries/family/similar";

/// The five answers about similar photos, from a library of one picture and its half-size copy,
/// once the looking is done: the list, the state, a keep, the kept list and a clearing.
fn similar_answers() -> Vec<(&'static str, Value, String)> {
    let cli = Cli::new();
    // Without the usual files, which would be looked through too.
    std::fs::remove_dir_all(cli.src()).unwrap();
    cli.write("full/full.png", &png(1, 640, 480));
    cli.write("half/half.png", &png(1, 320, 240));
    cli.import().ok();
    // A server without search, so that plain copies are looked for.
    let none = tempfile::tempdir().unwrap();
    let env: [(&str, &OsStr); 1] = [("FOTELA_SEARCH_DIR", none.path().as_os_str())];
    let server = Server::start_plain(&cli, &env).0;
    let cookie = server.setup("anna", "Anna", "correct horse");
    let c = with(&cookie);
    let turned_on = server.post(
        "/api/admin/similar",
        &json!({ "on": true, "speed": "full", "external": true }).to_string(),
        &c,
    );
    assert_eq!(turned_on.status, 200, "{}", text(&turned_on));
    let began = Instant::now();
    loop {
        let state = server.request(&format!("{SIMILAR}/state"), &c).json();
        if state["state"] == "done" {
            break;
        }
        assert!(
            began.elapsed() < Duration::from_secs(120),
            "gave up waiting for the looking: {state}"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    let list = server.request(SIMILAR, &c).json();
    let state = server.request(&format!("{SIMILAR}/state"), &c).json();
    let group = &list["groups"][0];
    let ids: Vec<String> = group["photos"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["asset_id"].as_str().unwrap().to_owned())
        .collect();
    // The second group is refused, which is where `why` comes.
    let keep = json!({ "groups": [{
        "op_id": "01JDXN00000000000000000901",
        "keep": ids,
        "trash": [],
        "merge": true,
        "decided": group["decided"],
    }, {
        "op_id": "01JDXN00000000000000000902",
        "keep": ["01JDXV0000000000000000ZZZZ"],
        "trash": [],
        "merge": true,
        "decided": 0,
    }] });
    let kept_group = server.post(&format!("{SIMILAR}/keep"), &keep.to_string(), &c);
    assert_eq!(kept_group.status, 200, "{}", text(&kept_group));
    let kept_group = kept_group.json();
    let kept = server.request(&format!("{SIMILAR}/kept"), &c).json();
    assert_eq!(kept_group["groups"][0]["kept"], true, "{kept_group} {kept}");
    let distinct = kept["kept"][0]["distinct_ids"][0].as_str().unwrap().to_owned();
    let cleared = server.post(
        &format!("{SIMILAR}/kept/clear"),
        &json!({ "ids": [distinct] }).to_string(),
        &c,
    );
    assert_eq!(cleared.status, 200, "{}", text(&cleared));
    let cleared = cleared.json();
    vec![
        (
            "a list of similar photos",
            list,
            "total: number; less_certain.lined_up: number; less_certain.same_second: number; \
             less_certain.kept_before: number; less_certain.raw_pair: number; less_certain.not_measured: number; external: bool; \
             groups: array; groups[].id: string; groups[].kind: string; groups[].photos: array; \
             groups[].photos[].asset_id: string; groups[].photos[].v: string; groups[].photos[].width: number; \
             groups[].photos[].height: number; groups[].photos[].bytes: number; groups[].photos[].mime: string; \
             groups[].photos[].name: string; groups[].photos[].position: bool; groups[].photos[].video: bool; groups[].photos[].named_faces: number; \
             groups[].photos[].matches: array; groups[].photos[].matches[].asset_id: string; \
             groups[].photos[].matches[].how: string; groups[].choices.recommended: string; \
             groups[].choices.largest: string; groups[].choices.smallest: string; groups[].choices.best: string; \
             groups[].reason: string; groups[].less_certain: array; groups[].decided: number"
                .to_owned(),
        ),
        (
            "the state of the looking",
            state,
            "state: string; speed: string; progress.done: number; progress.total: number; \
             progress.passed_over: number; without_vector: number; limited.reason: string; \
             limited.photos: number; found.copies: number; found.shots: number; found.raw_pairs: number; \
             found.bytes: number; kept: number; last_looked: string"
                .to_owned(),
        ),
        (
            "a group settled",
            kept_group,
            "groups: array; groups[].op_id: string; groups[].kept: bool; groups[].distinct_id: string; \
             groups[].why: string"
                .to_owned(),
        ),
        (
            "the kept groups",
            kept,
            "kept: array; kept[].distinct_ids: array; kept[].distinct_ids[]: string; kept[].at: string; \
             kept[].by.account_id: string; kept[].by.name: string; kept[].photos: array; \
             kept[].photos[].asset_id: string; kept[].photos[].v: string; \
             total: number"
                .to_owned(),
        ),
        ("a clearing of kept groups", cleared, "cleared: number".to_owned()),
    ]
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
                lens_model: Some("iPhone 8 back camera 3.99mm f/1.8"),
                focal_length: Some((399, 100)),
                focal_length_35mm: Some(28),
                f_number: Some((9, 5)),
                exposure_time: Some((1, 120)),
                iso: Some(25),
                exposure_bias: Some((-2, 3)),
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
    let month_page = get("/api/v1/libraries/family/months/2022-05");
    let named = |name: &str| -> String {
        let items = timeline["items"].as_array().unwrap();
        let item = items.iter().find(|i| i["name"] == name).unwrap();
        item["id"].as_str().unwrap().to_owned()
    };
    let (full, live) = (named("full.jpg"), named("IMG_1.HEIC"));
    let aspect = |name: &str| {
        timeline["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|i| i["name"] == name)
            .unwrap()["aspect"]
            .clone()
    };
    // 400 x 200 stored, turned a quarter by orientation 6.
    assert_eq!(aspect("full.jpg"), json!(0.5));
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
    record("field.set", json!({ "asset": full, "name": "rating", "value": 4 }));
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
    const ITEM: &str = "items: array; items[].aspect: number; items[].captured: string; items[].id: string; items[].live_video: bool; \
         items[].mime: string; items[].name: string; items[].thumb: bool; items[].version: string";
    const UNDATED: &str = "items: array; items[].duration_ms: number; items[].id: string; items[].mime: string; \
         items[].name: string; items[].thumb: bool; items[].version: string";
    const FULL: &str = "albums: array; albums[]: string; aspect: number; camera_make: string; camera_model: string; captured: string; \
         captured_offset_min: number; description: string; exposure_bias_ev: number; exposure_time: string; \
         f_number: number; favorite: bool; files: array; files[].content_hash: string; \
         files[].mime: string; files[].name: string; files[].role: string; files[].size: number; \
         focal_length_35mm: number; focal_length_mm: number; gps.lat: number; gps.lon: number; height: number; id: string; imported_at: string; \
         iso: number; lens_model: string; mime: string; name: string; \
         orientation: number; rating: number; sort_ts: number; tags: array; tags[]: string; thumb: bool; title: string; \
         trashed_at: string; version: string; width: number";
    const LIVE: &str = "albums: array; captured: string; favorite: bool; files: array; files[].content_hash: string; \
         files[].mime: string; files[].name: string; files[].role: string; files[].size: number; id: string; \
         imported_at: string; live_video: bool; mime: string; name: string; sort_ts: number; tags: array; thumb: bool; \
         version: string";
    const VIDEO: &str = "albums: array; albums[]: string; duration_ms: number; favorite: bool; files: array; files[].content_hash: string; \
         files[].mime: string; files[].name: string; files[].role: string; files[].size: number; id: string; \
         imported_at: string; mime: string; name: string; sort_ts: number; tags: array; tags[]: string; thumb: bool; version: string";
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
    record("album.create", json!({ "album_id": "A3", "title": "Three" }));
    record("album.add", json!({ "album_id": "A3", "assets": [video] }));
    record("tag.add", json!({ "assets": [video], "tag": "Shore" }));
    record("favorite.set", json!({ "assets": [video], "value": true }));
    let months = get("/api/v1/libraries/family/months");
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
            "the months",
            months,
            "months: array; months[].count: number; months[].month: string".to_owned(),
        ),
        (
            "a month",
            month_page,
            "items: array; items[].aspect: number; items[].captured: string; items[].id: string; items[].mime: string; \
             items[].name: string; items[].thumb: bool; items[].version: string; more: bool"
                .to_owned(),
        ),
        (
            "the trash",
            get("/api/v1/libraries/family/trash"),
            "items: array; items[].aspect: number; items[].captured: string; items[].favorite: bool; items[].id: string; items[].kept_until: string; items[].mime: string; \
             items[].name: string; items[].thumb: bool; items[].trashed_at: string; items[].version: string; more: bool"
                .to_owned(),
        ),
        ("an undated timeline", undated, format!("{UNDATED}; more: bool")),
        (
            "a page of a timeline",
            get("/api/v1/libraries/family/timeline?limit=2"),
            format!("{}; more: bool; next: string", ITEM.replace("items[].aspect: number; ", "")),
        ),
        (
            "the albums",
            get("/api/v1/libraries/family/albums"),
            "albums: array; albums[].album_id: string; albums[].changed.at: string; albums[].changed.by: string; \
             albums[].count: number; albums[].cover.duration_ms: number; \
             albums[].cover.favorite: bool; albums[].cover.id: string; albums[].cover.mime: string; \
             albums[].cover.name: string; albums[].cover.thumb: bool; albums[].cover.version: string; \
             albums[].groups: array; albums[].people: array; albums[].shared: bool; albums[].title: string"
                .to_owned(),
        ),
        (
            "the tags",
            get("/api/v1/libraries/family/tags"),
            "tags: array; tags[].count: number; tags[].name: string".to_owned(),
        ),
        (
            "a page of an album",
            get("/api/v1/libraries/family/assets?album=A3"),
            format!("{}; more: bool", UNDATED.replace("items[].id: string;", "items[].favorite: bool; items[].id: string;")),
        ),
        (
            "a page of the favourites",
            get("/api/v1/libraries/family/assets?favorite=1"),
            format!("{}; more: bool", UNDATED.replace("items[].id: string;", "items[].favorite: bool; items[].id: string;")),
        ),
        (
            "the ids of an album",
            get("/api/v1/libraries/family/assets/ids?album=A3"),
            "ids: array; ids[]: string".to_owned(),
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
            "code: string; error: string".to_owned(),
        ),
        (
            "a position that cannot be continued",
            server
                .request("/api/v1/libraries/family/changes?after=other.1.view", &c)
                .json(),
            "code: string; error: string; start_over: bool".to_owned(),
        ),
    ];
    for (what, answer, expected) in answers.into_iter().chain(similar_answers()) {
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

    // Album A3 (the clip) shown to cleo, an account with no grant on the library. After the
    // answers above, so that their `people` stays empty.
    let cleo_password = "cleo's own password";
    let body = json!({ "login": "cleo", "name": "cleo", "role": "member", "password": cleo_password });
    let created = server.post("/api/v1/accounts", &body.to_string(), &with(&people.anna));
    assert_eq!(created.status, 201, "{}", text(&created));
    let cleo_id = created.json()["account"]["account_id"].as_str().unwrap().to_owned();
    record("album.share", json!({ "album_id": "A3", "shared": true }));
    record(
        "album.grant",
        json!({ "album_id": "A3", "account_id": cleo_id, "level": "reader" }),
    );
    let cleo = server.login("cleo", cleo_password);
    let as_cleo = |path: &str| -> Value {
        let reply = server.request(path, &with(&cleo));
        assert_eq!(reply.status, 200, "{path}: {}", text(&reply));
        reply.json()
    };
    let batch = json!({ "op_id": "01JDXN00000000000000000990", "op": "tag.add", "args": { "assets": [video], "tag": "Batch" } });
    let batched = server.post("/api/v1/libraries/family/batch", &batch.to_string(), &c);
    assert_eq!(batched.status, 200, "{}", text(&batched));
    const COVER: &str = "cover.duration_ms: number; cover.id: string; cover.mime: string; cover.name: string; \
         cover.thumb: bool; cover.version: string";
    let member_album = format!(
        "album_id: string; changed.at: string; changed.by: string; count: number; {COVER}; cover.favorite: bool; \
         groups: array; people: array; people[].account_id: string; people[].name: string; shared: bool; title: string"
    );
    // Its cover's `favorite` is written, and false: the members' favourites are theirs.
    let shown_album = format!("album_id: string; count: number; {COVER}; cover.favorite: bool; title: string");
    let in_a_list = |fields: &str| -> String {
        let each: Vec<String> = fields.split("; ").map(|f| format!("albums[].{f}")).collect();
        format!("albums: array; {}", each.join("; "))
    };
    let shown = [
        ("an album as a member sees it", get("/api/v1/albums/A3"), member_album),
        (
            "an album as an account it is shown to sees it",
            as_cleo("/api/v1/albums/A3"),
            shown_album.clone(),
        ),
        (
            "the albums shown to an account",
            as_cleo("/api/v1/shared"),
            // Each album says whether it is new to the account; no library is shared with Cleo.
            format!("{}; albums[].new: bool; libraries: array", in_a_list(&shown_album)),
        ),
        (
            "a page of an album as an account it is shown to sees it",
            as_cleo("/api/v1/albums/A3/assets"),
            // Every item says `favorite: false` to an account the album is only shown to.
            format!(
                "{}; more: bool",
                UNDATED.replace("items[].id: string;", "items[].favorite: bool; items[].id: string;")
            ),
        ),
        (
            "the people",
            get("/api/v1/people"),
            "people: array; people[].account_id: string; people[].name: string".to_owned(),
        ),
        (
            "a batch",
            batched.json(),
            "duplicate: bool; left_out: array; op_id: string; seq: number".to_owned(),
        ),
    ];
    for (what, answer, expected) in shown {
        let expected: BTreeSet<String> = expected.split("; ").map(str::to_owned).collect();
        assert_eq!(fields(&answer), expected, "{what}");
    }

    // A code for a phone needs an address a phone reaches, which a server takes only once it has
    // an account: started again with one.
    drop(server);
    let server = Server::start_listening(&cli, &["--listen", "127.0.0.1:0", "--origin", "https://photos.example"], &[]);
    let ben = server.login("ben", BEN);
    let code = server.post("/api/v1/devices/code", "{}", &with(&ben)).json();
    let login = json!({ "code": code["code"], "name": "phone" }).to_string();
    let device = server.bare("POST", "/api/v1/devices", &[], Some(&login)).json();
    let bearer = format!("Bearer {}", device["token"].as_str().unwrap());
    let by_phone =
        |method: &str, path: &str, body: Option<&str>| server.bare(method, path, &[("Authorization", &bearer)], body).json();
    let new = json!({ "new": "ben's next password" }).to_string();
    let added = [
        (
            "a code for a phone",
            code,
            "code: string; ends: string; origin: string".to_owned(),
        ),
        (
            "a device login with a code",
            device,
            format!("{ACCOUNT}; device_id: string; token: string"),
        ),
        (
            "the devices, one of them added by a code and used",
            by_phone("GET", "/api/v1/devices", None),
            "devices: array; devices[].by: string; devices[].created: string; devices[].device_id: string; \
             devices[].last_used: string; devices[].name: string"
                .to_owned(),
        ),
        (
            "a password change that needs the current one",
            by_phone("POST", "/api/v1/account/password", Some(&new)),
            "code: string; error: string".to_owned(),
        ),
    ];
    for (what, answer, expected) in added {
        let expected: BTreeSet<String> = expected.split("; ").map(str::to_owned).collect();
        assert_eq!(fields(&answer), expected, "{what}");
    }
}

/// A JPEG taken at `local` (`YYYY:MM:DD HH:MM:SS`), 40 x 30, named by `payload`.
fn dated_photo(local: &str, offset: Option<&str>, payload: &str) -> Vec<u8> {
    photo_jpeg(
        &JpegSpec {
            date_time_original: Some(local),
            offset_time_original: offset,
            payload: payload.as_bytes(),
            ..Default::default()
        },
        40,
        30,
    )
}

/// `(month, count)` as listed.
type Listed = Vec<(String, u64)>;
/// `(month, ids)` as read, page by page.
type Pages = Vec<(String, Vec<String>)>;

/// Every item of every month, read `limit` at a time: `(month, ids)` in the order the months were listed.
fn every_month(server: &Server, cookie: &str, limit: u32) -> (Listed, Pages) {
    let c = with(cookie);
    let listed = server.request("/api/v1/libraries/family/months", &c).json();
    let months: Vec<(String, u64)> = listed["months"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| (m["month"].as_str().unwrap().to_owned(), m["count"].as_u64().unwrap()))
        .collect();
    let mut read = Vec::new();
    for (month, _) in &months {
        let mut ids = Vec::new();
        let mut after = String::new();
        loop {
            let path = format!("/api/v1/libraries/family/months/{month}?limit={limit}{after}");
            let reply = server.request(&path, &c);
            assert_eq!(reply.status, 200, "{path}: {}", text(&reply));
            let page = reply.json();
            ids.extend(
                page["items"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|i| i["id"].as_str().unwrap().to_owned()),
            );
            if page["more"] == false {
                assert!(page.get("next").is_none(), "{page}");
                break;
            }
            after = format!("&after={}", page["next"].as_str().unwrap());
        }
        read.push((month.clone(), ids));
    }
    (months, read)
}

#[test]
fn the_months_count_what_their_pages_hold() {
    let cli = Cli::new();
    for (n, date) in [
        "2020:02:29 12:00:00",
        "2020:02:29 12:00:00",
        "2020:02:03 09:00:00",
        "2021:12:31 23:59:59",
        "2018:07:07 07:07:07",
    ]
    .into_iter()
    .enumerate()
    {
        cli.write(&format!("more/m{n}.jpg"), &dated_photo(date, None, &format!("month {n}")));
    }
    cli.import().ok();
    let server = Server::start(&cli);
    let people = people(&server);
    let c = with(&people.ben);
    let timeline = server.request("/api/v1/libraries/family/timeline?limit=100", &c).json();
    let victim = timeline["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["name"] == "m2.jpg")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let body = json!({ "op_id": "01JDXN000000000000000000A1", "op": "asset.trash", "args": { "assets": [victim] } });
    assert_eq!(server.post("/api/v1/libraries/family/ops", &body.to_string(), &c).status, 200);
    let (months, read) = every_month(&server, &people.ben, 2);
    assert!(months.len() > 3, "{months:?}");
    let names: Vec<&str> = months.iter().map(|(m, _)| m.as_str()).collect();
    let mut newest_first = names.clone();
    newest_first.sort_by(|a, b| b.cmp(a));
    assert_eq!(names, newest_first);
    let mut all = Vec::new();
    for ((month, count), (_, ids)) in months.iter().zip(&read) {
        assert_eq!(ids.len() as u64, *count, "{month}");
        all.extend(ids.iter().cloned());
    }
    let distinct: BTreeSet<&String> = all.iter().collect();
    assert_eq!(distinct.len(), all.len(), "an asset came twice");
    assert!(!all.contains(&victim), "the trashed asset is in a month");
    let summary = server.request("/api/v1/libraries", &c).json();
    let family = summary["libraries"]
        .as_array()
        .unwrap()
        .iter()
        .find(|l| l["slug"] == "family")
        .unwrap();
    assert_eq!(all.len() as u64, family["dated"].as_u64().unwrap());
    assert!(family["undated"].as_u64().unwrap() > 0, "the library has undated assets");
    let in_month: Vec<String> = timeline["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|i| i["captured"].as_str().is_some_and(|t| t.starts_with("2020-02")))
        .map(|i| i["id"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(in_month.len(), 3, "two at noon of the 29th and the one trashed");
}

#[test]
fn a_month_is_that_of_the_wall_clock_in_every_zone() {
    let cli = Cli::new();
    cli.write("zones/late.jpg", &dated_photo("2020:10:31 23:30:00", Some("-04:00"), "late"));
    cli.write(
        "zones/early.jpg",
        &dated_photo("2020:11:01 00:10:00", Some("+09:00"), "early"),
    );
    cli.import().ok();
    let server = Server::start(&cli);
    let people = people(&server);
    let c = with(&people.ben);
    let names_in = |month: &str| -> Vec<String> {
        let page = server.request(&format!("/api/v1/libraries/family/months/{month}"), &c).json();
        page["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|i| i["name"].as_str().unwrap().to_owned())
            .collect()
    };
    assert_eq!(names_in("2020-10"), ["late.jpg"]);
    assert_eq!(names_in("2020-11"), ["early.jpg"]);
}

#[test]
fn a_sideways_video_has_a_tall_aspect() {
    let cli = Cli::new();
    cli.write("clips/sideways.mov", fotela_media::testkit::CLIP_QUARTERS_SIDEWAYS.bytes);
    cli.import().ok();
    let server = Server::start(&cli);
    let people = people(&server);
    let c = with(&people.ben);
    let mut found = None;
    for path in [
        "/api/v1/libraries/family/timeline?limit=100",
        "/api/v1/libraries/family/timeline?undated=1&limit=100",
    ] {
        let page = server.request(path, &c).json();
        let items = page["items"].as_array().unwrap().clone();
        found = found.or_else(|| items.into_iter().find(|i| i["name"] == "sideways.mov"));
    }
    let aspect = found.expect("the clip is on a timeline")["aspect"]
        .as_f64()
        .expect("the clip has an aspect");
    assert!((aspect - 64.0 / 96.0).abs() < 1e-3, "{aspect}");
}

/// Every id of `path`'s pages, read `limit` at a time.
fn every_page(server: &Server, c: &[(&str, &str)], path: &str, limit: usize) -> Vec<String> {
    let mut read = Vec::new();
    let mut after = String::new();
    loop {
        let reply = server.request(&format!("{path}&limit={limit}{after}"), c);
        assert_eq!(reply.status, 200, "{path}: {}", text(&reply));
        let page = reply.json();
        let items = page["items"].as_array().unwrap();
        assert!(items.len() <= limit);
        read.extend(items.iter().map(|i| i["id"].as_str().unwrap().to_owned()));
        match page["next"].as_str() {
            Some(next) => {
                assert_eq!(page["more"], true);
                after = format!("&after={next}");
            }
            None => {
                assert_eq!(page["more"], false);
                return read;
            }
        }
    }
}

#[test]
fn a_collection_is_read_in_pages_and_its_ids_agree() {
    let cli = family();
    let server = Server::start(&cli);
    let people = people(&server);
    let c = with(&people.ben);
    let ids_of = |path: &str| -> Vec<String> {
        server.request(path, &c).json()["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|i| i["id"].as_str().unwrap().to_owned())
            .collect()
    };
    let dated = ids_of("/api/v1/libraries/family/timeline");
    let undated = ids_of("/api/v1/libraries/family/timeline?undated=1");
    assert!(dated.len() >= 3 && undated.len() >= 2, "{dated:?} {undated:?}");
    let chosen: Vec<String> = dated[..3].iter().chain(undated[..2].iter()).cloned().collect();
    for (n, (name, args)) in [
        ("album.create", json!({ "album_id": "A1", "title": "Mixed" })),
        ("album.add", json!({ "album_id": "A1", "assets": chosen })),
    ]
    .into_iter()
    .enumerate()
    {
        let body = json!({ "op_id": format!("01JDXM000000000000000000{n:02}"), "op": name, "args": args });
        let reply = server.post("/api/v1/libraries/family/ops", &body.to_string(), &c);
        assert_eq!(reply.status, 200, "{name}: {}", text(&reply));
    }
    let paged = every_page(&server, &c, "/api/v1/libraries/family/assets?album=A1", 2);
    assert_eq!(paged.len(), 5);
    let listed = server.request("/api/v1/libraries/family/assets/ids?album=A1", &c);
    assert_eq!(listed.status, 200, "{}", text(&listed));
    assert_eq!(listed.header("cache-control"), Some("no-store"));
    let listed: Vec<String> = listed.json()["ids"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().to_owned())
        .collect();
    assert_eq!(listed, paged);
    let mut sorted = paged.clone();
    sorted.sort();
    let mut expected = chosen;
    expected.sort();
    assert_eq!(sorted, expected);
    let undated_page = every_page(&server, &c, "/api/v1/libraries/family/assets?undated=1", 1);
    assert_eq!(undated_page.len(), undated.len());
}

//! Several accounts on one library, and an album shown to an account outside it, asked of the real `fotela serve`.

use crate::common;

use common::*;
use fotela_media::testkit::{JpegSpec, photo_jpeg};
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::atomic::{AtomicU64, Ordering};

const ALBUM: &str = "shared-a";

fn fresh_op_id() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    format!("01JDXN{:020}", NEXT.fetch_add(1, Ordering::Relaxed))
}

fn op(name: &str, args: Value) -> String {
    json!({ "op_id": fresh_op_id(), "op": name, "args": args }).to_string()
}

fn op_id_of(body: &str) -> String {
    serde_json::from_str::<Value>(body).unwrap()["op_id"]
        .as_str()
        .unwrap()
        .to_owned()
}

fn picture(payload: &str, date: &str) -> Vec<u8> {
    photo_jpeg(
        &JpegSpec {
            date_time_original: Some(date),
            payload: payload.as_bytes(),
            ..Default::default()
        },
        64,
        32,
    )
}

/// `family` holds the usual files and pictures `pic1` to `pic5` that decode; `trips` holds `trip.jpg`.
fn world() -> Cli {
    let cli = Cli::new();
    cli.run(&["library", "create", "trips"]).ok();
    for n in 1..=5 {
        cli.write(
            &format!("pics/pic{n}.jpg"),
            &picture(&format!("picture {n}"), &format!("2021:03:0{n} 10:00:00")),
        );
    }
    cli.import().ok();
    let trips = cli.dir.path().join("trips-src");
    std::fs::create_dir_all(&trips).unwrap();
    std::fs::write(trips.join("trip.jpg"), picture("in trips", "2022:05:05 10:00:00")).unwrap();
    cli.run(&["import", trips.to_str().unwrap(), "--library", "trips"]).ok();
    cli
}

struct Person {
    cookie: String,
    id: String,
    name: &'static str,
}

struct People {
    anna: Person,
    cleo: Person,
    finn: Person,
    ben: Person,
    eve: Person,
    gus: Person,
}

fn with(cookie: &str) -> Vec<(&str, &str)> {
    if cookie.is_empty() { vec![] } else { vec![("Cookie", cookie)] }
}

fn ask(server: &Server, method: &str, path: &str, body: &str, cookie: &str) -> Reply {
    if method == "GET" {
        server.request(path, &with(cookie))
    } else {
        server.change(method, path, body, &with(cookie))
    }
}

fn get(server: &Server, who: &Person, path: &str) -> Reply {
    ask(server, "GET", path, "", &who.cookie)
}

fn text(reply: &Reply) -> String {
    String::from_utf8_lossy(&reply.body).into_owned()
}

fn people(server: &Server) -> People {
    let anna = server.setup("anna", "Anna", "anna-password-1");
    let listed = server.request("/api/v1/accounts", &with(&anna)).json();
    let anna_id = listed["accounts"][0]["account_id"].as_str().unwrap().to_owned();
    let make = |name: &'static str, grant: Option<&str>| -> Person {
        let password = format!("{name}-password-1");
        let body = json!({ "login": name, "name": name, "role": "member", "password": password });
        let created = server.post("/api/v1/accounts", &body.to_string(), &with(&anna));
        assert_eq!(created.status, 201, "creating {name}: {}", text(&created));
        let id = created.json()["account"]["account_id"].as_str().unwrap().to_owned();
        if let Some(level) = grant {
            let granted = server.post(
                &format!("/api/v1/accounts/{id}"),
                &json!({ "grants": [{ "library": "family", "level": level }] }).to_string(),
                &with(&anna),
            );
            assert_eq!(granted.status, 200, "granting {name}: {}", text(&granted));
        }
        Person {
            cookie: server.login(name, &password),
            id,
            name,
        }
    };
    let cleo = make("cleo", Some("writer"));
    let finn = make("finn", Some("writer"));
    let ben = make("ben", Some("reader"));
    let eve = make("eve", None);
    let gus = make("gus", None);
    People {
        anna: Person {
            cookie: anna,
            id: anna_id,
            name: "Anna",
        },
        cleo,
        finn,
        ben,
        eve,
        gus,
    }
}

/// Send `body` to `slug`'s `/ops` as `who`.
fn send(server: &Server, who: &Person, slug: &str, body: &str) -> Reply {
    ask(server, "POST", &format!("/api/v1/libraries/{slug}/ops"), body, &who.cookie)
}

#[track_caller]
fn done(server: &Server, who: &Person, name: &str, args: Value) {
    let reply = send(server, who, "family", &op(name, args));
    assert_eq!(reply.status, 200, "{name}: {}", text(&reply));
}

fn timeline_ids(server: &Server, who: &Person, slug: &str) -> Vec<String> {
    let reply = get(server, who, &format!("/api/v1/libraries/{slug}/timeline?limit=100"));
    assert_eq!(reply.status, 200, "{slug}: {}", text(&reply));
    reply.json()["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["id"].as_str().unwrap().to_owned())
        .collect()
}

/// The id of the picture called `name` in `slug`.
fn named(server: &Server, who: &Person, slug: &str, name: &str) -> String {
    let reply = get(server, who, &format!("/api/v1/libraries/{slug}/timeline?limit=100"));
    assert_eq!(reply.status, 200, "{}", text(&reply));
    let timeline = reply.json();
    let found: Vec<&Value> = timeline["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|i| i["name"] == name)
        .collect();
    assert_eq!(found.len(), 1, "{name} in {slug}");
    found[0]["id"].as_str().unwrap().to_owned()
}

fn journal(cli: &Cli) -> Vec<(String, Vec<u8>)> {
    let root = cli.data().join("meta/family/journal");
    cli.files("meta/family/journal")
        .into_iter()
        .map(|rel| {
            let bytes = std::fs::read(root.join(&rel)).unwrap();
            (rel, bytes)
        })
        .collect()
}

fn journal_line(cli: &Cli, op_id: &str) -> String {
    let lines: Vec<String> = journal(cli)
        .into_iter()
        .flat_map(|(_, bytes)| {
            String::from_utf8(bytes)
                .unwrap()
                .lines()
                .map(str::to_owned)
                .collect::<Vec<_>>()
        })
        .filter(|l| l.contains(op_id))
        .collect();
    assert_eq!(lines.len(), 1, "{op_id}: {lines:?}");
    lines[0].clone()
}

fn albums(server: &Server, who: &Person) -> Value {
    let reply = get(server, who, "/api/v1/libraries/family/albums");
    assert_eq!(reply.status, 200, "{}", text(&reply));
    reply.json()
}

fn album_ids(server: &Server, who: &Person, path: &str) -> Vec<String> {
    let reply = get(server, who, path);
    assert_eq!(reply.status, 200, "{path}: {}", text(&reply));
    reply.json()["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["id"].as_str().unwrap().to_owned())
        .collect()
}

/// Whether an item says it is a favourite (a false one may be left out of the answer).
fn favourite(item: &Value) -> bool {
    item["favorite"].as_bool().unwrap_or(false)
}

fn shared(server: &Server, who: &Person) -> Vec<Value> {
    let reply = get(server, who, "/api/v1/shared");
    assert_eq!(reply.status, 200, "{}", text(&reply));
    reply.json()["albums"].as_array().unwrap().clone()
}

/// Statuses of `/t/{id}/256`, `/o/{id}` and `/api/v1/assets/{id}` for `who`.
fn three_routes(server: &Server, who: &Person, id: &str) -> [u16; 3] {
    [format!("/t/{id}/256"), format!("/o/{id}"), format!("/api/v1/assets/{id}")].map(|path| get(server, who, &path).status)
}

/// Album `ALBUM` of `family`, made by cleo with `p1`, `p2` and `p3`, shared and granted to `to`.
/// Returns the ids of the three.
fn shown_to(server: &Server, people: &People, to: &[&Person]) -> Vec<String> {
    let ids: Vec<String> = (1..=3)
        .map(|n| named(server, &people.cleo, "family", &format!("pic{n}.jpg")))
        .collect();
    done(
        server,
        &people.cleo,
        "album.create",
        json!({ "album_id": ALBUM, "title": "Holiday" }),
    );
    done(server, &people.cleo, "album.add", json!({ "album_id": ALBUM, "assets": ids }));
    done(
        server,
        &people.cleo,
        "album.share",
        json!({ "album_id": ALBUM, "shared": true }),
    );
    for person in to {
        grant(server, &people.cleo, ALBUM, person);
    }
    ids
}

fn grant(server: &Server, by: &Person, album: &str, to: &Person) {
    done(
        server,
        by,
        "album.grant",
        json!({ "album_id": album, "account_id": to.id, "level": "reader" }),
    );
}

#[test]
fn two_writers_change_one_album_and_the_journal_names_each() {
    let cli = world();
    let server = Server::start(&cli);
    let people = people(&server);
    let asset = named(&server, &people.cleo, "family", "pic1.jpg");
    done(
        &server,
        &people.cleo,
        "album.create",
        json!({ "album_id": ALBUM, "title": "Old" }),
    );
    done(
        &server,
        &people.cleo,
        "album.add",
        json!({ "album_id": ALBUM, "assets": [asset] }),
    );
    let rename = op("album.rename", json!({ "album_id": ALBUM, "title": "New" }));
    let reply = send(&server, &people.finn, "family", &rename);
    assert_eq!(reply.status, 200, "{}", text(&reply));
    for who in [&people.cleo, &people.finn] {
        let list = albums(&server, who);
        assert_eq!(list["albums"][0]["title"], "New");
        assert_eq!(list["albums"][0]["changed"]["by"], "finn");
        let one = get(&server, who, &format!("/api/v1/albums/{ALBUM}")).json();
        assert_eq!(one["title"], "New");
    }
    let line = journal_line(&cli, &op_id_of(&rename));
    assert!(line.contains(&format!("\"actor\":\"user:{}\"", people.finn.id)), "{line}");
}

fn upload_as(server: &Server, who: &Person, name: &str, bytes: &[u8]) -> String {
    let mut request = format!(
        "POST /api/v1/libraries/family/uploads HTTP/1.1\r\nHost: {}\r\nOrigin: http://{}\r\nX-Fotela-Request: 1\r\nCookie: {}\r\nFotela-Name: {name}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        server.addr,
        server.addr,
        who.cookie,
        bytes.len()
    )
    .into_bytes();
    request.extend_from_slice(bytes);
    let mut tcp = TcpStream::connect(&server.addr).unwrap();
    tcp.write_all(&request).unwrap();
    let mut raw = Vec::new();
    tcp.read_to_end(&mut raw).unwrap();
    let head_end = raw.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
    let head = String::from_utf8_lossy(&raw[..head_end]).into_owned();
    assert!(head.starts_with("HTTP/1.1 201"), "{head}");
    head.lines()
        .find_map(|l| {
            let (n, v) = l.split_once(':')?;
            n.eq_ignore_ascii_case("fotela-asset").then(|| v.trim().to_owned())
        })
        .expect("a Fotela-Asset header")
}

#[test]
fn a_writer_trashes_an_upload_of_another_writer_for_everyone() {
    let cli = world();
    let server = Server::start(&cli);
    let people = people(&server);
    let asset = upload_as(
        &server,
        &people.cleo,
        "up.jpg",
        &picture("uploaded by cleo", "2023:01:01 10:00:00"),
    );
    for who in [&people.cleo, &people.finn] {
        assert!(timeline_ids(&server, who, "family").contains(&asset));
    }
    let trash = op("asset.trash", json!({ "assets": [asset] }));
    assert_eq!(send(&server, &people.finn, "family", &trash).status, 200);
    for who in [&people.cleo, &people.finn] {
        assert!(!timeline_ids(&server, who, "family").contains(&asset));
    }
    let line = journal_line(&cli, &op_id_of(&trash));
    assert!(line.contains(&format!("\"actor\":\"user:{}\"", people.finn.id)), "{line}");
    done(&server, &people.cleo, "asset.restore", json!({ "assets": [asset] }));
    for who in [&people.cleo, &people.finn] {
        assert!(timeline_ids(&server, who, "family").contains(&asset));
    }
    drop(server);
    cli.run(&["verify"]).ok();
}

#[test]
fn a_reader_lists_albums_and_its_album_changes_are_refused() {
    let cli = world();
    let server = Server::start(&cli);
    let people = people(&server);
    done(
        &server,
        &people.cleo,
        "album.create",
        json!({ "album_id": ALBUM, "title": "Old" }),
    );
    let before = journal(&cli);
    assert_eq!(get(&server, &people.ben, "/api/v1/libraries/family/albums").status, 200);
    let rename = op("album.rename", json!({ "album_id": ALBUM, "title": "New" }));
    assert_eq!(send(&server, &people.ben, "family", &rename).status, 403);
    assert_eq!(journal(&cli), before);
}

#[test]
fn a_writer_whose_grant_is_removed_gets_not_found_on_its_next_request() {
    let cli = world();
    let server = Server::start(&cli);
    let people = people(&server);
    assert_eq!(get(&server, &people.finn, "/api/v1/libraries/family/timeline").status, 200);
    let removed = server.post(
        &format!("/api/v1/accounts/{}", people.finn.id),
        &json!({ "grants": [] }).to_string(),
        &with(&people.anna.cookie),
    );
    assert_eq!(removed.status, 200, "{}", text(&removed));
    assert_eq!(get(&server, &people.finn, "/api/v1/libraries/family/timeline").status, 404);
    let body = op("album.create", json!({ "album_id": ALBUM, "title": "x" }));
    assert_eq!(send(&server, &people.finn, "family", &body).status, 404);
}

#[test]
fn a_writer_cannot_hand_a_level_on() {
    let cli = world();
    let server = Server::start(&cli);
    let people = people(&server);
    let body = json!({ "grants": [{ "library": "family", "level": "reader" }] }).to_string();
    let reply = server.post(
        &format!("/api/v1/accounts/{}", people.eve.id),
        &body,
        &with(&people.cleo.cookie),
    );
    assert_eq!(reply.status, 403, "{}", text(&reply));
    let listed = server.request("/api/v1/accounts", &with(&people.anna.cookie)).json();
    let eve = listed["accounts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["account_id"] == people.eve.id.as_str())
        .unwrap();
    assert!(eve["grants"].as_array().is_none_or(|g| g.is_empty()), "{eve}");
}

#[test]
fn an_album_shown_to_an_outside_account_is_seen_as_a_member_sees_it() {
    let cli = world();
    let server = Server::start(&cli);
    let people = people(&server);
    let ids = shown_to(&server, &people, &[&people.eve]);
    done(
        &server,
        &people.cleo,
        "favorite.set",
        json!({ "assets": [ids[0]], "value": true }),
    );
    let mine = albums(&server, &people.cleo)["albums"][0].clone();
    let listed = shared(&server, &people.eve);
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0]["album_id"], ALBUM);
    assert_eq!(listed[0]["count"], mine["count"]);
    assert_eq!(listed[0]["cover"]["id"], mine["cover"]["id"]);
    assert!(!favourite(&listed[0]["cover"]));
    let one = get(&server, &people.eve, &format!("/api/v1/albums/{ALBUM}"));
    assert_eq!(one.status, 200, "{}", text(&one));
    assert!(!favourite(&one.json()["cover"]));
    let outside = album_ids(&server, &people.eve, &format!("/api/v1/albums/{ALBUM}/assets"));
    let inside = album_ids(
        &server,
        &people.cleo,
        &format!("/api/v1/libraries/family/assets?album={ALBUM}"),
    );
    assert_eq!(outside.len(), 3);
    assert_eq!(outside, inside);
    let page = get(&server, &people.eve, &format!("/api/v1/albums/{ALBUM}/assets")).json();
    for item in page["items"].as_array().unwrap() {
        assert!(!favourite(item), "{item}");
    }
}

#[test]
fn the_rest_of_the_library_is_not_found_for_an_outside_account() {
    let cli = world();
    let server = Server::start(&cli);
    let people = people(&server);
    let ids = shown_to(&server, &people, &[&people.eve]);
    let other = named(&server, &people.cleo, "family", "pic4.jpg");
    done(
        &server,
        &people.cleo,
        "album.create",
        json!({ "album_id": "other", "title": "Other" }),
    );
    done(
        &server,
        &people.cleo,
        "album.add",
        json!({ "album_id": "other", "assets": [other] }),
    );
    let trip = named(&server, &people.anna, "trips", "trip.jpg");
    let trips_op = op("album.create", json!({ "album_id": "trips-album", "title": "Trips" }));
    assert_eq!(send(&server, &people.anna, "trips", &trips_op).status, 200);
    let eve = &people.eve;
    let libraries = get(&server, eve, "/api/v1/libraries").json();
    assert!(!libraries.to_string().contains("family"), "{libraries}");
    for path in [
        "timeline",
        "months",
        "albums",
        "trash",
        "changes",
        "tags",
        "assets?album=shared-a",
    ] {
        let reply = get(&server, eve, &format!("/api/v1/libraries/family/{path}"));
        assert_eq!(reply.status, 404, "{path}");
    }
    for path in [
        "/api/v1/albums/other".to_owned(),
        "/api/v1/albums/trips-album".to_owned(),
        "/api/v1/albums/other/assets".to_owned(),
        format!("/t/{other}/256"),
        format!("/o/{other}"),
        format!("/api/v1/assets/{other}"),
        format!("/t/{trip}/256"),
        format!("/o/{trip}"),
        format!("/t/{}/256?trash=1", ids[0]),
    ] {
        assert_eq!(get(&server, eve, &path).status, 404, "{path}");
    }
    assert_eq!(three_routes(&server, eve, &ids[0]), [200, 200, 200]);
}

#[test]
fn a_change_through_an_album_grant_is_not_found_and_writes_nothing() {
    let cli = world();
    let server = Server::start(&cli);
    let people = people(&server);
    let ids = shown_to(&server, &people, &[&people.eve]);
    let before = journal(&cli);
    let rename = op("album.rename", json!({ "album_id": ALBUM, "title": "Mine now" }));
    assert_eq!(send(&server, &people.eve, "family", &rename).status, 404);
    let trash = op("asset.trash", json!({ "assets": [ids[0]] }));
    assert_eq!(send(&server, &people.eve, "family", &trash).status, 404);
    assert_eq!(journal(&cli), before);
}

#[test]
fn an_asset_taken_out_of_the_album_is_not_found_on_the_next_request() {
    let cli = world();
    let server = Server::start(&cli);
    let people = people(&server);
    let ids = shown_to(&server, &people, &[&people.eve]);
    assert_eq!(three_routes(&server, &people.eve, &ids[0]), [200, 200, 200]);
    done(
        &server,
        &people.cleo,
        "album.remove",
        json!({ "album_id": ALBUM, "assets": [ids[0]] }),
    );
    assert_eq!(three_routes(&server, &people.eve, &ids[0]), [404, 404, 404]);
    for id in &ids[1..] {
        assert_eq!(three_routes(&server, &people.eve, id), [200, 200, 200]);
    }
}

#[test]
fn removing_one_person_leaves_the_other() {
    let cli = world();
    let server = Server::start(&cli);
    let people = people(&server);
    shown_to(&server, &people, &[&people.eve, &people.gus]);
    done(
        &server,
        &people.cleo,
        "album.revoke",
        json!({ "album_id": ALBUM, "account_id": people.gus.id }),
    );
    let path = format!("/api/v1/albums/{ALBUM}");
    assert_eq!(get(&server, &people.gus, &path).status, 404);
    assert_eq!(get(&server, &people.eve, &path).status, 200);
    assert!(shared(&server, &people.gus).is_empty());
    assert_eq!(shared(&server, &people.eve).len(), 1);
}

#[test]
fn switching_sharing_off_refuses_everyone_and_on_restores_exactly_them() {
    let cli = world();
    let server = Server::start(&cli);
    let people = people(&server);
    shown_to(&server, &people, &[&people.eve, &people.gus]);
    let path = format!("/api/v1/albums/{ALBUM}");
    done(
        &server,
        &people.cleo,
        "album.share",
        json!({ "album_id": ALBUM, "shared": false }),
    );
    for who in [&people.eve, &people.gus] {
        assert_eq!(get(&server, who, &path).status, 404);
        assert!(shared(&server, who).is_empty());
    }
    let mine = albums(&server, &people.cleo)["albums"][0].clone();
    assert_eq!(mine["shared"], false);
    let named: Vec<&str> = mine["people"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["name"].as_str().unwrap())
        .collect();
    assert_eq!(named.len(), 2);
    assert!(named.contains(&"eve") && named.contains(&"gus"), "{named:?}");
    done(
        &server,
        &people.cleo,
        "album.share",
        json!({ "album_id": ALBUM, "shared": true }),
    );
    for who in [&people.eve, &people.gus] {
        assert_eq!(get(&server, who, &path).status, 200);
    }
}

#[test]
fn a_deleted_album_leaves_no_grant_even_if_its_id_is_used_again() {
    let cli = world();
    let server = Server::start(&cli);
    let people = people(&server);
    let ids = shown_to(&server, &people, &[&people.eve]);
    done(&server, &people.cleo, "album.delete", json!({ "album_id": ALBUM }));
    assert_eq!(get(&server, &people.eve, &format!("/o/{}", ids[0])).status, 404);
    done(
        &server,
        &people.cleo,
        "album.create",
        json!({ "album_id": ALBUM, "title": "Again" }),
    );
    done(
        &server,
        &people.cleo,
        "album.add",
        json!({ "album_id": ALBUM, "assets": [ids[0]] }),
    );
    done(
        &server,
        &people.cleo,
        "album.share",
        json!({ "album_id": ALBUM, "shared": true }),
    );
    assert_eq!(get(&server, &people.eve, &format!("/api/v1/albums/{ALBUM}")).status, 404);
    assert!(shared(&server, &people.eve).is_empty());
}

#[test]
fn an_outside_account_saves_the_same_bytes_as_a_member() {
    let cli = world();
    let server = Server::start(&cli);
    let people = people(&server);
    let ids = shown_to(&server, &people, &[&people.eve]);
    let source = std::fs::read(cli.src().join("pics/pic1.jpg")).unwrap();
    assert_eq!(ids[0], named(&server, &people.cleo, "family", "pic1.jpg"));
    let outside = get(&server, &people.eve, &format!("/o/{}", ids[0]));
    let inside = get(&server, &people.cleo, &format!("/o/{}", ids[0]));
    assert_eq!((outside.status, inside.status), (200, 200));
    assert_eq!(outside.body, inside.body);
    assert_eq!(outside.body, source);
}

#[test]
fn the_asset_detail_through_an_album_grant_names_only_that_album_and_no_tags() {
    let cli = world();
    let server = Server::start(&cli);
    let people = people(&server);
    let ids = shown_to(&server, &people, &[&people.eve]);
    done(
        &server,
        &people.cleo,
        "album.create",
        json!({ "album_id": "other", "title": "Other" }),
    );
    done(
        &server,
        &people.cleo,
        "album.add",
        json!({ "album_id": "other", "assets": [ids[0]] }),
    );
    done(
        &server,
        &people.cleo,
        "tag.add",
        json!({ "assets": [ids[0]], "tag": "holiday" }),
    );
    done(
        &server,
        &people.cleo,
        "favorite.set",
        json!({ "assets": [ids[0]], "value": true }),
    );
    let mine = get(&server, &people.cleo, &format!("/api/v1/assets/{}", ids[0])).json();
    assert_eq!(mine["albums"].as_array().unwrap().len(), 2, "{mine}");
    let detail = get(&server, &people.eve, &format!("/api/v1/assets/{}", ids[0])).json();
    assert_eq!(detail["albums"], json!([ALBUM]));
    assert_eq!(detail["tags"], json!([]));
    assert!(!favourite(&detail));
}

#[test]
fn a_grant_to_an_account_that_does_not_exist_or_is_disabled_is_refused() {
    let cli = world();
    let server = Server::start(&cli);
    let people = people(&server);
    shown_to(&server, &people, &[]);
    let disabled = server.post(
        &format!("/api/v1/accounts/{}", people.gus.id),
        &json!({ "disabled": true }).to_string(),
        &with(&people.anna.cookie),
    );
    assert_eq!(disabled.status, 200, "{}", text(&disabled));
    let before = journal(&cli);
    let attempts = [
        json!({ "album_id": ALBUM, "account_id": "01JDXNZZZZZZZZZZZZZZZZZZZZ", "level": "reader" }),
        json!({ "album_id": ALBUM, "account_id": people.gus.id, "level": "reader" }),
        json!({ "album_id": ALBUM, "account_id": people.eve.id, "level": "writer" }),
    ];
    for args in attempts {
        let reply = send(&server, &people.cleo, "family", &op("album.grant", args.clone()));
        assert_eq!(reply.status, 400, "{args}: {}", text(&reply));
    }
    assert_eq!(journal(&cli), before);
}

#[test]
fn two_members_see_the_same_albums_counts_and_covers() {
    let cli = world();
    let server = Server::start(&cli);
    let people = people(&server);
    shown_to(&server, &people, &[&people.eve]);
    done(
        &server,
        &people.cleo,
        "album.create",
        json!({ "album_id": "other", "title": "Other" }),
    );
    let ben = albums(&server, &people.ben);
    let cleo = albums(&server, &people.cleo);
    assert_eq!(ben.as_object().unwrap().len(), cleo.as_object().unwrap().len());
    assert_eq!(ben, cleo);
    assert_eq!(cleo["albums"].as_array().unwrap().len(), 2);
}

#[test]
fn people_lists_names_of_enabled_accounts_without_logins() {
    let cli = world();
    let server = Server::start(&cli);
    let people = people(&server);
    let reply = get(&server, &people.cleo, "/api/v1/people");
    assert_eq!(reply.status, 200, "{}", text(&reply));
    let body = reply.json();
    let mut names: Vec<&str> = body["people"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["name"].as_str().unwrap())
        .collect();
    names.sort();
    assert_eq!(names, ["Anna", "ben", "eve", "finn", "gus"]);
    let raw = body.to_string();
    for key in ["login", "role", "grants", "password"] {
        assert!(!raw.contains(&format!("\"{key}\"")), "{key} in the answer");
    }
    let _ = people.anna.name;
}

#[test]
fn albums_of_two_libraries_are_shared_with_me_and_one_switched_off_is_not() {
    let cli = world();
    let server = Server::start(&cli);
    let people = people(&server);
    shown_to(&server, &people, &[&people.eve]);
    // An album of `trips`, shown to eve by its administrator.
    let trip = named(&server, &people.anna, "trips", "trip.jpg");
    for (name, args) in [
        ("album.create", json!({ "album_id": "road", "title": "Road trip" })),
        ("album.add", json!({ "album_id": "road", "assets": [trip] })),
        ("album.share", json!({ "album_id": "road", "shared": true })),
        (
            "album.grant",
            json!({ "album_id": "road", "account_id": people.eve.id, "level": "reader" }),
        ),
    ] {
        let reply = send(&server, &people.anna, "trips", &op(name, args));
        assert_eq!(reply.status, 200, "{name}: {}", text(&reply));
    }
    // A third, naming eve, with its sharing never switched on.
    done(
        &server,
        &people.cleo,
        "album.create",
        json!({ "album_id": "quiet", "title": "Quiet" }),
    );
    grant(&server, &people.cleo, "quiet", &people.eve);

    let listed = shared(&server, &people.eve);
    let titles: Vec<&str> = listed.iter().map(|a| a["title"].as_str().unwrap()).collect();
    assert_eq!(titles, ["Holiday", "Road trip"]);
    assert_eq!(listed[0]["count"], 3);
    assert_eq!(listed[1]["count"], 1);
    assert_eq!(listed[1]["cover"]["id"], trip.as_str());
    // Nothing about the libraries that hold them.
    for album in &listed {
        let mut keys: Vec<&str> = album.as_object().unwrap().keys().map(String::as_str).collect();
        keys.sort_unstable();
        assert_eq!(keys, ["album_id", "count", "cover", "new", "title"], "{album}");
    }
    let body = get(&server, &people.eve, "/api/v1/shared").body;
    let body = String::from_utf8(body).unwrap();
    assert!(!body.contains("family") && !body.contains("trips"), "{body}");
}

// ---- Sharing a library, groups, leaving, and what is new ------------------------------------

fn post_to(server: &Server, who: &Person, path: &str, body: Value) -> Reply {
    ask(server, "POST", path, &body.to_string(), &who.cookie)
}

/// `finn` becomes an owner of `family`, and stays a member.
fn finn_owns_family(server: &Server, people: &People) {
    let reply = server.post(
        &format!("/api/v1/accounts/{}", people.finn.id),
        &json!({ "grants": [{ "library": "family", "level": "owner" }] }).to_string(),
        &with(&people.anna.cookie),
    );
    assert_eq!(reply.status, 200, "{}", text(&reply));
}

/// Make a group of `members` as the administrator; its id.
fn group_of(server: &Server, people: &People, name: &str, members: &[&Person]) -> String {
    let ids: Vec<&str> = members.iter().map(|m| m.id.as_str()).collect();
    let reply = post_to(
        server,
        &people.anna,
        "/api/admin/groups",
        json!({ "name": name, "members": ids }),
    );
    assert_eq!(reply.status, 200, "{}", text(&reply));
    reply.json()["group"]["group_id"].as_str().unwrap().to_owned()
}

/// Give (or with `None` take) `level` on `slug` to the account or group `key: id`.
fn give(server: &Server, by: &Person, slug: &str, key: &str, id: &str, level: Option<&str>) -> Reply {
    post_to(
        server,
        by,
        &format!("/api/v1/libraries/{slug}/access"),
        json!({ key: id, "level": level }),
    )
}

fn libraries_of(server: &Server, who: &Person) -> Vec<Value> {
    let reply = get(server, who, "/api/v1/shared");
    assert_eq!(reply.status, 200, "{}", text(&reply));
    reply.json()["libraries"].as_array().unwrap().clone()
}

fn can_read_family(server: &Server, who: &Person) -> u16 {
    get(server, who, "/api/v1/libraries/family/timeline").status
}

#[test]
fn an_owner_gives_reader_to_an_account_and_it_reads_on_its_next_request() {
    let cli = world();
    let server = Server::start(&cli);
    let people = people(&server);
    finn_owns_family(&server, &people);
    assert_eq!(can_read_family(&server, &people.eve), 404);
    let reply = give(&server, &people.finn, "family", "account_id", &people.eve.id, Some("reader"));
    assert_eq!(reply.status, 200, "{}", text(&reply));
    let listed = reply.json();
    let eve = listed["accounts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["account_id"] == people.eve.id.as_str())
        .unwrap();
    assert_eq!(eve["level"], "reader");
    assert_eq!(can_read_family(&server, &people.eve), 200);
    // As a reader it does not change anything.
    let rename = op("album.create", json!({ "album_id": "x", "title": "x" }));
    assert_eq!(send(&server, &people.eve, "family", &rename).status, 403);
    let reply = give(&server, &people.finn, "family", "account_id", &people.eve.id, Some("writer"));
    assert_eq!(reply.status, 200, "{}", text(&reply));
    assert_eq!(send(&server, &people.eve, "family", &rename).status, 200);
    let reply = give(&server, &people.finn, "family", "account_id", &people.eve.id, None);
    assert_eq!(reply.status, 200, "{}", text(&reply));
    assert_eq!(can_read_family(&server, &people.eve), 404);
}

#[test]
fn a_writer_asking_who_has_access_or_giving_it_is_refused_and_nothing_is_written() {
    let cli = world();
    let server = Server::start(&cli);
    let people = people(&server);
    let before = std::fs::read(cli.data().join("meta/system/accounts.json")).unwrap();
    assert_eq!(get(&server, &people.cleo, "/api/v1/libraries/family/access").status, 403);
    let reply = give(&server, &people.cleo, "family", "account_id", &people.eve.id, Some("reader"));
    assert_eq!(reply.status, 403, "{}", text(&reply));
    assert_eq!(can_read_family(&server, &people.eve), 404);
    assert_eq!(std::fs::read(cli.data().join("meta/system/accounts.json")).unwrap(), before);
}

#[test]
fn an_owner_of_one_library_has_no_say_over_another() {
    let cli = world();
    let server = Server::start(&cli);
    let people = people(&server);
    finn_owns_family(&server, &people);
    assert_eq!(get(&server, &people.finn, "/api/v1/libraries/trips/access").status, 404);
    let reply = give(&server, &people.finn, "trips", "account_id", &people.eve.id, Some("reader"));
    assert_eq!(reply.status, 404, "{}", text(&reply));
}

#[test]
fn an_owner_cannot_give_owner_or_touch_an_owners_access() {
    let cli = world();
    let server = Server::start(&cli);
    let people = people(&server);
    finn_owns_family(&server, &people);
    let reply = give(&server, &people.finn, "family", "account_id", &people.eve.id, Some("owner"));
    assert_eq!(reply.status, 403, "{}", text(&reply));
    assert_eq!(can_read_family(&server, &people.eve), 404);
    // Anna makes cleo an owner too: finn cannot take it away.
    let made = server.post(
        &format!("/api/v1/accounts/{}", people.cleo.id),
        &json!({ "grants": [{ "library": "family", "level": "owner" }] }).to_string(),
        &with(&people.anna.cookie),
    );
    assert_eq!(made.status, 200, "{}", text(&made));
    let reply = give(&server, &people.finn, "family", "account_id", &people.cleo.id, None);
    assert_eq!(reply.status, 403, "{}", text(&reply));
    assert_eq!(can_read_family(&server, &people.cleo), 200);
}

#[test]
fn giving_access_to_a_disabled_account_or_one_that_is_not_is_refused() {
    let cli = world();
    let server = Server::start(&cli);
    let people = people(&server);
    finn_owns_family(&server, &people);
    let disabled = server.post(
        &format!("/api/v1/accounts/{}", people.gus.id),
        &json!({ "disabled": true }).to_string(),
        &with(&people.anna.cookie),
    );
    assert_eq!(disabled.status, 200, "{}", text(&disabled));
    let reply = give(&server, &people.finn, "family", "account_id", &people.gus.id, Some("reader"));
    assert_eq!(reply.status, 400, "{}", text(&reply));
    let reply = give(
        &server,
        &people.finn,
        "family",
        "account_id",
        "01JDXNZZZZZZZZZZZZZZZZZZZZ",
        Some("reader"),
    );
    assert_eq!(reply.status, 400, "{}", text(&reply));
    let both = post_to(
        &server,
        &people.finn,
        "/api/v1/libraries/family/access",
        json!({ "account_id": people.eve.id, "group_id": people.eve.id, "level": "reader" }),
    );
    assert_eq!(both.status, 400, "{}", text(&both));
}

#[test]
fn an_owner_who_is_a_member_sees_who_has_access_and_no_logins_nor_other_libraries() {
    let cli = world();
    let server = Server::start(&cli);
    let people = people(&server);
    finn_owns_family(&server, &people);
    let reply = get(&server, &people.finn, "/api/v1/libraries/family/access");
    assert_eq!(reply.status, 200, "{}", text(&reply));
    let body = reply.json();
    let names: Vec<&str> = body["accounts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["ben", "cleo", "finn"]);
    let raw = text(&reply);
    for key in ["login", "password", "role", "grants"] {
        assert!(!raw.contains(&format!("\"{key}\"")), "{key} in {raw}");
    }
    assert!(!raw.contains("trips"), "{raw}");
    let accounts = get(&server, &people.finn, "/api/v1/accounts");
    assert_eq!(accounts.status, 403);
}

#[test]
fn a_person_leaves_a_library_given_to_them_and_the_owner_gives_it_back() {
    let cli = world();
    let server = Server::start(&cli);
    let people = people(&server);
    finn_owns_family(&server, &people);
    give(&server, &people.finn, "family", "account_id", &people.eve.id, Some("reader"));
    assert_eq!(libraries_of(&server, &people.eve).len(), 1);
    let reply = post_to(&server, &people.eve, "/api/v1/libraries/family/leave", json!({}));
    assert_eq!(reply.status, 200, "{}", text(&reply));
    assert_eq!(can_read_family(&server, &people.eve), 404);
    assert!(libraries_of(&server, &people.eve).is_empty());
    // Leaving again: it is not shared with them.
    let again = post_to(&server, &people.eve, "/api/v1/libraries/family/leave", json!({}));
    assert_eq!(again.status, 404, "{}", text(&again));
    let back = give(&server, &people.finn, "family", "account_id", &people.eve.id, Some("reader"));
    assert_eq!(back.status, 200, "{}", text(&back));
    assert_eq!(can_read_family(&server, &people.eve), 200);
}

#[test]
fn a_person_leaves_what_a_group_gives_and_is_invited_back_by_an_owner() {
    let cli = world();
    let server = Server::start(&cli);
    let people = people(&server);
    let kin = group_of(&server, &people, "kin", &[&people.gus]);
    let given = give(&server, &people.anna, "family", "group_id", &kin, Some("reader"));
    assert_eq!(given.status, 200, "{}", text(&given));
    assert_eq!(can_read_family(&server, &people.gus), 200);
    let reply = post_to(&server, &people.gus, "/api/v1/libraries/family/leave", json!({}));
    assert_eq!(reply.status, 200, "{}", text(&reply));
    assert_eq!(can_read_family(&server, &people.gus), 404);
    // The group still has it, and the others in it keep it.
    assert_eq!(can_read_family(&server, &people.anna), 200);
    let back = give(&server, &people.anna, "family", "account_id", &people.gus.id, Some("reader"));
    assert_eq!(back.status, 200, "{}", text(&back));
    assert_eq!(can_read_family(&server, &people.gus), 200);
}

#[test]
fn an_owner_cannot_leave_and_an_administrator_has_nothing_to_leave() {
    let cli = world();
    let server = Server::start(&cli);
    let people = people(&server);
    finn_owns_family(&server, &people);
    let reply = post_to(&server, &people.finn, "/api/v1/libraries/family/leave", json!({}));
    assert_eq!(reply.status, 409, "{}", text(&reply));
    assert_eq!(can_read_family(&server, &people.finn), 200);
    let reply = post_to(&server, &people.anna, "/api/v1/libraries/family/leave", json!({}));
    assert_eq!(reply.status, 400, "{}", text(&reply));
    assert!(text(&reply).contains("an administrator has every library"));
}

#[test]
fn a_person_leaves_an_album_shown_to_them_and_cannot_make_another_leave() {
    let cli = world();
    let server = Server::start(&cli);
    let people = people(&server);
    shown_to(&server, &people, &[&people.eve, &people.gus]);
    let path = format!("/api/v1/albums/{ALBUM}/leave");
    let reply = post_to(&server, &people.eve, &path, json!({}));
    assert_eq!(reply.status, 200, "{}", text(&reply));
    assert_eq!(get(&server, &people.eve, &format!("/api/v1/albums/{ALBUM}")).status, 404);
    assert!(shared(&server, &people.eve).is_empty());
    assert_eq!(shared(&server, &people.gus).len(), 1);
    // The line says who sent it and whom it names.
    let line = journal(&cli)
        .into_iter()
        .flat_map(|(_, b)| String::from_utf8(b).unwrap().lines().map(str::to_owned).collect::<Vec<_>>())
        .find(|l| l.contains("album.leave"))
        .unwrap();
    assert!(
        line.contains(&format!("user:{}", people.eve.id)) && line.contains(&people.eve.id),
        "{line}"
    );
    // Naming somebody else, by the album's route or by the write route, is refused.
    let named = post_to(&server, &people.gus, &path, json!({ "account_id": people.gus.id }));
    assert_eq!(named.status, 400, "{}", text(&named));
    let before = journal(&cli);
    // Gus is no member of `family`, so the write route does not know it for him at all.
    for (who, status) in [(&people.gus, 404), (&people.cleo, 400), (&people.anna, 400)] {
        let sent = op("album.leave", json!({ "album_id": ALBUM, "account_id": people.gus.id }));
        let reply = send(&server, who, "family", &sent);
        assert_eq!(reply.status, status, "{}", text(&reply));
    }
    assert_eq!(journal(&cli), before);
    assert_eq!(shared(&server, &people.gus).len(), 1);
    // An administrator has every library, so there is nothing to leave.
    let reply = post_to(&server, &people.anna, &path, json!({}));
    assert_eq!(reply.status, 400, "{}", text(&reply));
}

#[test]
fn what_is_new_to_one_account_is_not_new_to_another_and_looking_clears_it() {
    let cli = world();
    let server = Server::start(&cli);
    let people = people(&server);
    shown_to(&server, &people, &[&people.eve]);
    let before = shared(&server, &people.eve);
    assert_eq!(before.len(), 1);
    assert_eq!(before[0]["new"], true);
    let seen = post_to(&server, &people.eve, "/api/v1/shared/seen", json!({}));
    assert_eq!(seen.status, 200, "{}", text(&seen));
    assert_eq!(shared(&server, &people.eve)[0]["new"], false);
    // Gus has not looked, and a later grant is new to the one who looked.
    std::thread::sleep(std::time::Duration::from_millis(2100));
    done(
        &server,
        &people.cleo,
        "album.create",
        json!({ "album_id": "second", "title": "Second" }),
    );
    done(
        &server,
        &people.cleo,
        "album.share",
        json!({ "album_id": "second", "shared": true }),
    );
    grant(&server, &people.cleo, "second", &people.eve);
    grant(&server, &people.cleo, "second", &people.gus);
    let eve = shared(&server, &people.eve);
    let flags: Vec<(&str, bool)> = eve
        .iter()
        .map(|a| (a["title"].as_str().unwrap(), a["new"].as_bool().unwrap()))
        .collect();
    assert_eq!(flags, [("Holiday", false), ("Second", true)]);
    let gus = shared(&server, &people.gus);
    assert!(gus.iter().all(|a| a["new"] == true), "{gus:?}");
    // An administrator has nothing from outside, and a library given is marked too.
    assert!(shared(&server, &people.anna).is_empty());
    let reply = give(&server, &people.anna, "family", "account_id", &people.gus.id, Some("reader"));
    assert_eq!(reply.status, 200, "{}", text(&reply));
    let libraries = libraries_of(&server, &people.gus);
    assert_eq!(libraries.len(), 1);
    assert_eq!(libraries[0]["slug"], "family");
    assert_eq!(libraries[0]["new"], true);
    let seen = post_to(&server, &people.gus, "/api/v1/shared/seen", json!({}));
    assert_eq!(seen.status, 200, "{}", text(&seen));
    assert_eq!(libraries_of(&server, &people.gus)[0]["new"], false);
}

#[test]
fn a_member_cannot_change_a_group_and_an_administrator_can() {
    let cli = world();
    let server = Server::start(&cli);
    let people = people(&server);
    let kin = group_of(&server, &people, "kin", &[&people.gus]);
    let before = std::fs::read(cli.data().join("meta/system/accounts.json")).unwrap();
    for who in [&people.cleo, &people.eve] {
        assert_eq!(
            post_to(&server, who, &format!("/api/admin/groups/{kin}"), json!({ "name": "x" })).status,
            403
        );
        assert_eq!(
            post_to(&server, who, &format!("/api/admin/groups/{kin}/remove"), json!({})).status,
            403
        );
        assert_eq!(
            post_to(&server, who, "/api/admin/groups", json!({ "name": "y", "members": [] })).status,
            403
        );
    }
    assert_eq!(std::fs::read(cli.data().join("meta/system/accounts.json")).unwrap(), before);
    // A member reads the groups, with names and no logins.
    let listed = get(&server, &people.cleo, "/api/v1/groups");
    assert_eq!(listed.status, 200, "{}", text(&listed));
    assert_eq!(listed.json()["groups"][0]["name"], "kin");
    assert!(!text(&listed).contains("login"));
    // A name in use is refused with 409, and a member that does not exist with 400.
    let again = post_to(
        &server,
        &people.anna,
        "/api/admin/groups",
        json!({ "name": "KIN", "members": [] }),
    );
    assert_eq!(again.status, 409, "{}", text(&again));
    let ghost = post_to(
        &server,
        &people.anna,
        &format!("/api/admin/groups/{kin}"),
        json!({ "members": ["01JDXNZZZZZZZZZZZZZZZZZZZZ"] }),
    );
    assert_eq!(ghost.status, 400, "{}", text(&ghost));
    let renamed = post_to(
        &server,
        &people.anna,
        &format!("/api/admin/groups/{kin}"),
        json!({ "name": "Kin" }),
    );
    assert_eq!(renamed.status, 200, "{}", text(&renamed));
    assert_eq!(renamed.json()["group"]["name"], "Kin");
}

#[test]
fn joining_a_group_later_gives_what_it_has_and_leaving_it_takes_it_away() {
    let cli = world();
    let server = Server::start(&cli);
    let people = people(&server);
    let kin = group_of(&server, &people, "kin", &[&people.eve]);
    give(&server, &people.anna, "family", "group_id", &kin, Some("reader"));
    assert_eq!(can_read_family(&server, &people.eve), 200);
    assert_eq!(can_read_family(&server, &people.gus), 404);
    let joined = post_to(
        &server,
        &people.anna,
        &format!("/api/admin/groups/{kin}"),
        json!({ "members": [people.eve.id, people.gus.id] }),
    );
    assert_eq!(joined.status, 200, "{}", text(&joined));
    assert_eq!(can_read_family(&server, &people.gus), 200);
    let out = post_to(
        &server,
        &people.anna,
        &format!("/api/admin/groups/{kin}"),
        json!({ "members": [people.eve.id] }),
    );
    assert_eq!(out.status, 200, "{}", text(&out));
    assert_eq!(can_read_family(&server, &people.gus), 404);
    assert_eq!(can_read_family(&server, &people.eve), 200);
}

#[test]
fn an_account_with_two_sources_has_the_higher_and_a_removed_group_gives_nothing() {
    let cli = world();
    let server = Server::start(&cli);
    let people = people(&server);
    let kin = group_of(&server, &people, "kin", &[&people.ben]);
    give(&server, &people.anna, "family", "group_id", &kin, Some("writer"));
    // Ben is a reader by his own grant and a writer by the group's.
    let rename = op("album.create", json!({ "album_id": "x", "title": "x" }));
    assert_eq!(send(&server, &people.ben, "family", &rename).status, 200);
    let gone = post_to(&server, &people.anna, &format!("/api/admin/groups/{kin}/remove"), json!({}));
    assert_eq!(gone.status, 200, "{}", text(&gone));
    let rename = op("album.create", json!({ "album_id": "y", "title": "y" }));
    assert_eq!(send(&server, &people.ben, "family", &rename).status, 403);
    assert_eq!(can_read_family(&server, &people.ben), 200);
    assert_eq!(get(&server, &people.anna, "/api/v1/groups").json()["groups"], json!([]));
    let again = post_to(&server, &people.anna, &format!("/api/admin/groups/{kin}/remove"), json!({}));
    assert_eq!(again.status, 400, "{}", text(&again));
    // A group that is gone gave eve nothing.
    let eve_group = group_of(&server, &people, "others", &[&people.eve]);
    give(&server, &people.anna, "family", "group_id", &eve_group, Some("reader"));
    assert_eq!(can_read_family(&server, &people.eve), 200);
    post_to(
        &server,
        &people.anna,
        &format!("/api/admin/groups/{eve_group}/remove"),
        json!({}),
    );
    assert_eq!(can_read_family(&server, &people.eve), 404);
}

#[test]
fn an_album_shown_to_a_group_is_seen_by_its_members_and_a_group_that_is_not_there_is_refused() {
    let cli = world();
    let server = Server::start(&cli);
    let people = people(&server);
    shown_to(&server, &people, &[]);
    let kin = group_of(&server, &people, "kin", &[&people.gus]);
    let path = format!("/api/v1/albums/{ALBUM}");
    assert_eq!(get(&server, &people.gus, &path).status, 404);
    let ghost = send(
        &server,
        &people.cleo,
        "family",
        &op(
            "album.grant_group",
            json!({ "album_id": ALBUM, "group_id": "01JDXNZZZZZZZZZZZZZZZZZZZZ", "level": "reader" }),
        ),
    );
    assert_eq!(ghost.status, 400, "{}", text(&ghost));
    assert!(text(&ghost).contains("no such group"));
    done(
        &server,
        &people.cleo,
        "album.grant_group",
        json!({ "album_id": ALBUM, "group_id": kin, "level": "reader" }),
    );
    assert_eq!(get(&server, &people.gus, &path).status, 200);
    assert_eq!(shared(&server, &people.gus).len(), 1);
    assert_eq!(get(&server, &people.gus, "/api/v1/libraries/family/timeline").status, 404);
    // A member of the library reads the groups the album is shown to, by name.
    let album = get(&server, &people.cleo, &path).json();
    assert_eq!(album["groups"], json!([{ "group_id": kin, "name": "kin" }]));
    // Gus is taken out of the group: the album is gone for him.
    let out = post_to(
        &server,
        &people.anna,
        &format!("/api/admin/groups/{kin}"),
        json!({ "members": [] }),
    );
    assert_eq!(out.status, 200, "{}", text(&out));
    assert_eq!(get(&server, &people.gus, &path).status, 404);
    let back = post_to(
        &server,
        &people.anna,
        &format!("/api/admin/groups/{kin}"),
        json!({ "members": [people.gus.id] }),
    );
    assert_eq!(back.status, 200, "{}", text(&back));
    assert_eq!(get(&server, &people.gus, &path).status, 200);
    // The album is deleted and made again with the same id: it is shown to nobody.
    let ids = (1..=3)
        .map(|n| named(&server, &people.cleo, "family", &format!("pic{n}.jpg")))
        .collect::<Vec<_>>();
    done(&server, &people.cleo, "album.delete", json!({ "album_id": ALBUM }));
    done(
        &server,
        &people.cleo,
        "album.create",
        json!({ "album_id": ALBUM, "title": "Again" }),
    );
    done(
        &server,
        &people.cleo,
        "album.add",
        json!({ "album_id": ALBUM, "assets": [ids[0]] }),
    );
    done(
        &server,
        &people.cleo,
        "album.share",
        json!({ "album_id": ALBUM, "shared": true }),
    );
    assert_eq!(get(&server, &people.gus, &path).status, 404);
    assert!(shared(&server, &people.gus).is_empty());
}

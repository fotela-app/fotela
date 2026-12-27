//! Taking an album whole (`GET /api/v1/albums/{album_id}/archive`), asked of the real `fotela serve`.

use crate::common;

use common::*;
use fotela_media::testkit::{JpegSpec, photo_jpeg};
use serde_json::{Value, json};
use std::io::{Cursor, Read, Write};
use std::net::TcpStream;
use std::sync::atomic::{AtomicU64, Ordering};

const ALBUM: &str = "holiday";

fn fresh_op_id() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    format!("01JDXP{:020}", NEXT.fetch_add(1, Ordering::Relaxed))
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

/// `family` holds the usual files (with the Live Photo `IMG_1.HEIC` and its video) and `pic1` to `pic3`.
fn world() -> Cli {
    let cli = Cli::new();
    for n in 1..=3 {
        cli.write(
            &format!("pics/pic{n}.jpg"),
            &picture(&format!("picture {n}"), &format!("2021:03:0{n} 10:00:00")),
        );
    }
    cli.import().ok();
    cli
}

struct Person {
    cookie: String,
    id: String,
}

struct People {
    anna: Person,
    cleo: Person,
    finn: Person,
    ben: Person,
    eve: Person,
}

fn with(cookie: &str) -> Vec<(&str, &str)> {
    vec![("Cookie", cookie)]
}

fn text(reply: &Reply) -> String {
    String::from_utf8_lossy(&reply.body).into_owned()
}

fn get(server: &Server, who: &Person, path: &str) -> Reply {
    server.request(path, &with(&who.cookie))
}

/// anna administrator; cleo and finn writers of `family`; ben its reader; eve with no grant.
fn people(server: &Server) -> People {
    let anna = server.setup("anna", "Anna", "anna-password-1");
    let make = |name: &str, grant: Option<&str>| -> Person {
        let password = format!("{name}-password-1");
        let body = json!({ "login": name, "name": name, "role": "member", "password": password });
        let created = server.post("/api/v1/accounts", &body.to_string(), &with(&anna));
        assert_eq!(created.status, 201, "creating {name}: {}", text(&created));
        let id = created.json()["account"]["account_id"].as_str().unwrap().to_owned();
        if let Some(level) = grant {
            let body = json!({ "grants": [{ "library": "family", "level": level }] });
            let granted = server.post(&format!("/api/v1/accounts/{id}"), &body.to_string(), &with(&anna));
            assert_eq!(granted.status, 200, "granting {name}: {}", text(&granted));
        }
        Person {
            cookie: server.login(name, &password),
            id,
        }
    };
    People {
        cleo: make("cleo", Some("writer")),
        finn: make("finn", Some("writer")),
        ben: make("ben", Some("reader")),
        eve: make("eve", None),
        anna: Person {
            cookie: anna,
            id: String::new(),
        },
    }
}

#[track_caller]
fn done(server: &Server, who: &Person, name: &str, args: Value) {
    let body = json!({ "op_id": fresh_op_id(), "op": name, "args": args }).to_string();
    let reply = server.post("/api/v1/libraries/family/ops", &body, &with(&who.cookie));
    assert_eq!(reply.status, 200, "{name}: {}", text(&reply));
}

/// The id of the item called `name` on the timeline.
fn named(server: &Server, who: &Person, name: &str) -> String {
    let timeline = get(server, who, "/api/v1/libraries/family/timeline?limit=100").json();
    let found: Vec<&Value> = timeline["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|i| i["name"] == name)
        .collect();
    assert_eq!(found.len(), 1, "{name}");
    found[0]["id"].as_str().unwrap().to_owned()
}

/// Upload `bytes` as `who` under `name`; the new asset's id.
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

/// The body of a `Transfer-Encoding: chunked` answer, put together.
pub fn dechunk(mut raw: &[u8]) -> Vec<u8> {
    let mut body = Vec::new();
    loop {
        let line = raw.windows(2).position(|w| w == b"\r\n").expect("a chunk size line");
        let size = usize::from_str_radix(std::str::from_utf8(&raw[..line]).unwrap().trim(), 16).unwrap();
        raw = &raw[line + 2..];
        if size == 0 {
            return body;
        }
        body.extend_from_slice(&raw[..size]);
        assert_eq!(&raw[size..size + 2], b"\r\n");
        raw = &raw[size + 2..];
    }
}

/// The album taken whole by `who`: each entry's name and bytes, in the archive's order.
fn archive(server: &Server, who: &Person, album: &str) -> Vec<(String, Vec<u8>)> {
    let reply = get(server, who, &format!("/api/v1/albums/{album}/archive"));
    assert_eq!(reply.status, 200, "{}", text(&reply));
    assert_eq!(reply.header("content-type"), Some("application/zip"));
    assert_eq!(reply.header("cache-control"), Some("no-store"));
    let bytes = if reply.header("transfer-encoding") == Some("chunked") {
        dechunk(&reply.body)
    } else {
        reply.body.clone()
    };
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).expect("a ZIP");
    (0..zip.len())
        .map(|i| {
            let mut entry = zip.by_index(i).unwrap();
            let name = entry.name().unwrap().into_owned();
            assert_eq!(entry.compression(), zip::CompressionMethod::Stored, "{name}");
            let mut bytes = Vec::new();
            entry.read_to_end(&mut bytes).unwrap();
            (name, bytes)
        })
        .collect()
}

fn original(server: &Server, who: &Person, path: &str) -> Vec<u8> {
    let reply = get(server, who, path);
    assert_eq!(reply.status, 200, "{path}: {}", text(&reply));
    reply.body
}

/// Every file under the data directory with its size and modification time.
fn data_files(cli: &Cli) -> Vec<(String, u64, std::time::SystemTime)> {
    cli.files("")
        .into_iter()
        .map(|rel| {
            let meta = std::fs::metadata(cli.data().join(&rel)).unwrap();
            (rel, meta.len(), meta.modified().unwrap())
        })
        .collect()
}

#[test]
fn album_with_two_contributors_is_taken_whole_by_a_reader() {
    let cli = world();
    let server = Server::start(&cli);
    let people = people(&server);
    let pic1 = named(&server, &people.cleo, "pic1.jpg");
    let live = named(&server, &people.cleo, "IMG_1.HEIC");
    let finns = picture("finn's own", "2023:07:07 07:07:07");
    let uploaded = upload_as(&server, &people.finn, "finn.jpg", &finns);
    done(
        &server,
        &people.cleo,
        "album.create",
        json!({ "album_id": ALBUM, "title": "Holiday 2021" }),
    );
    done(
        &server,
        &people.cleo,
        "album.add",
        json!({ "album_id": ALBUM, "assets": [pic1, live] }),
    );
    done(
        &server,
        &people.finn,
        "album.add",
        json!({ "album_id": ALBUM, "assets": [uploaded] }),
    );
    let albums = get(&server, &people.ben, "/api/v1/libraries/family/albums").json();
    assert_eq!(albums["albums"][0]["count"], 3);

    let before = data_files(&cli);
    let reply = get(&server, &people.ben, &format!("/api/v1/albums/{ALBUM}/archive"));
    let disposition = reply.header("content-disposition").unwrap();
    assert!(
        disposition.starts_with("attachment;") && disposition.contains("Holiday 2021.zip"),
        "{disposition}"
    );
    let entries = archive(&server, &people.ben, ALBUM);
    // One entry per file: three assets, one of them a Live Photo with its video.
    let names: Vec<&str> = entries.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(entries.len(), 4, "{names:?}");
    for (name, path) in [
        ("finn.jpg", format!("/o/{uploaded}")),
        ("pic1.jpg", format!("/o/{pic1}")),
        ("IMG_1.HEIC", format!("/o/{live}")),
        ("IMG_1.MOV", format!("/o/{live}?role=live_video")),
    ] {
        let found = entries
            .iter()
            .find(|(n, _)| n == name)
            .unwrap_or_else(|| panic!("{name} in {names:?}"));
        assert_eq!(found.1, original(&server, &people.cleo, &path), "{name}");
    }
    assert_eq!(entries.iter().find(|(n, _)| n == "finn.jpg").unwrap().1, finns);
    // The still comes before its video.
    let at = |name: &str| names.iter().position(|n| *n == name).unwrap();
    assert!(at("IMG_1.HEIC") < at("IMG_1.MOV"), "{names:?}");
    // Nothing was written: taking an album is a read.
    assert_eq!(data_files(&cli), before);
}

#[test]
fn an_account_shown_the_album_gets_the_same_files_and_nothing_else() {
    let cli = world();
    let server = Server::start(&cli);
    let people = people(&server);
    let ids: Vec<String> = (1..=3)
        .map(|n| named(&server, &people.cleo, &format!("pic{n}.jpg")))
        .collect();
    let outside = named(&server, &people.cleo, "p0.jpg");
    done(
        &server,
        &people.cleo,
        "album.create",
        json!({ "album_id": ALBUM, "title": "Holiday" }),
    );
    done(
        &server,
        &people.cleo,
        "album.add",
        json!({ "album_id": ALBUM, "assets": ids }),
    );
    done(
        &server,
        &people.cleo,
        "album.share",
        json!({ "album_id": ALBUM, "shared": true }),
    );
    done(
        &server,
        &people.cleo,
        "album.grant",
        json!({ "album_id": ALBUM, "account_id": people.eve.id, "level": "reader" }),
    );
    let as_member = archive(&server, &people.ben, ALBUM);
    let as_outside = archive(&server, &people.eve, ALBUM);
    assert_eq!(as_outside, as_member);
    let names: Vec<&str> = as_outside.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(names.len(), 3, "{names:?}");
    assert!(!names.contains(&"p0.jpg"), "{names:?}: {outside} is not in the album");

    // A picture moved to the trash leaves the archive, for everyone.
    done(&server, &people.finn, "asset.trash", json!({ "assets": [ids[1]] }));
    for who in [&people.ben, &people.eve] {
        let names: Vec<String> = archive(&server, who, ALBUM).into_iter().map(|(n, _)| n).collect();
        assert_eq!(names.len(), 2, "{names:?}");
        assert!(!names.contains(&"pic2.jpg".to_owned()), "{names:?}");
    }
}

#[test]
fn two_files_with_one_name_are_both_in_the_archive() {
    let cli = world();
    let server = Server::start(&cli);
    let people = people(&server);
    let first = picture("the first", "2020:01:01 10:00:00");
    let second = picture("the second", "2020:01:02 10:00:00");
    let a = upload_as(&server, &people.cleo, "same.jpg", &first);
    let b = upload_as(&server, &people.finn, "same.jpg", &second);
    done(
        &server,
        &people.cleo,
        "album.create",
        json!({ "album_id": ALBUM, "title": "Twins" }),
    );
    done(
        &server,
        &people.cleo,
        "album.add",
        json!({ "album_id": ALBUM, "assets": [a, b] }),
    );
    let entries = archive(&server, &people.cleo, ALBUM);
    let mut names: Vec<&str> = entries.iter().map(|(n, _)| n.as_str()).collect();
    names.sort_unstable();
    assert_eq!(names, ["same (2).jpg", "same.jpg"]);
    let mut bodies: Vec<&Vec<u8>> = entries.iter().map(|(_, b)| b).collect();
    bodies.sort();
    let mut expected = vec![&first, &second];
    expected.sort();
    assert_eq!(bodies, expected);
}

#[test]
fn an_album_that_is_not_shown_is_not_found() {
    let cli = world();
    let server = Server::start(&cli);
    let people = people(&server);
    let pic1 = named(&server, &people.cleo, "pic1.jpg");
    done(
        &server,
        &people.cleo,
        "album.create",
        json!({ "album_id": ALBUM, "title": "Holiday" }),
    );
    done(
        &server,
        &people.cleo,
        "album.add",
        json!({ "album_id": ALBUM, "assets": [pic1] }),
    );
    let path = format!("/api/v1/albums/{ALBUM}/archive");
    // Not shown to eve at all.
    assert_eq!(get(&server, &people.eve, &path).status, 404);
    // Named, but sharing is off.
    done(
        &server,
        &people.cleo,
        "album.grant",
        json!({ "album_id": ALBUM, "account_id": people.eve.id, "level": "reader" }),
    );
    assert_eq!(get(&server, &people.eve, &path).status, 404);
    done(
        &server,
        &people.cleo,
        "album.share",
        json!({ "album_id": ALBUM, "shared": true }),
    );
    assert_eq!(get(&server, &people.eve, &path).status, 200);
    // Revoked.
    done(
        &server,
        &people.cleo,
        "album.revoke",
        json!({ "album_id": ALBUM, "account_id": people.eve.id }),
    );
    assert_eq!(get(&server, &people.eve, &path).status, 404);
    // An album nobody has, for an outsider, a member and the administrator alike.
    for who in [&people.eve, &people.ben, &people.anna] {
        assert_eq!(get(&server, who, "/api/v1/albums/nothing-here/archive").status, 404);
    }
}

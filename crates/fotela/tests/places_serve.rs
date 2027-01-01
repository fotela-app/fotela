//! Place names asked of the real `fotela serve` (the place-names change), with the small border
//! file of `fotela-core`'s tests put into `db/places/` before the server starts. Nothing is
//! downloaded here: no test asks the server to turn place names on unless that is refused.

use crate::collect::raw;
use crate::common::*;
use fotela_media::testkit::{JpegSpec, photo_jpeg};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::time::{Duration, Instant};

const PASSWORD: &str = "correct horse";
const ALBUM: &str = "01JDXN00000000000000000920";
const OPS: &str = "/api/v1/libraries/family/ops";

/// A photo taken in the fixtures' Harbour.
fn there() -> Vec<u8> {
    photo_jpeg(
        &JpegSpec {
            date_time_original: Some("2024:05:05 10:00:00"),
            gps: Some((50.62, 10.2)),
            payload: b"at the harbour",
            ..Default::default()
        },
        64,
        32,
    )
}

/// The library of [`Cli::new`] with that photo in it.
fn library() -> Cli {
    let cli = Cli::new();
    cli.write("there.jpg", &there());
    cli.import().ok();
    cli
}

fn border_file(cli: &Cli, n: u32) -> PathBuf {
    cli.data().join(format!("db/places/small.{n}.db"))
}

/// The fixture `small.n` as an installed file.
fn install(cli: &Cli, n: u32) {
    let name = format!("../fotela-core/tests/fixtures/places/small.{n}.db");
    let from = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(name);
    std::fs::create_dir_all(border_file(cli, n).parent().unwrap()).unwrap();
    std::fs::copy(from, border_file(cli, n)).unwrap();
}

/// The fixture `landmarks.1` as an installed file.
fn install_landmarks(cli: &Cli) {
    let from = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../fotela-core/tests/fixtures/places/landmarks.1.db");
    let to = cli.data().join("db/places/landmarks/landmarks.1.db");
    std::fs::create_dir_all(to.parent().unwrap()).unwrap();
    std::fs::copy(from, to).unwrap();
}

fn text(reply: &Reply) -> String {
    String::from_utf8_lossy(&reply.body).into_owned()
}

#[track_caller]
fn get_ok(server: &Server, path: &str, headers: &[(&str, &str)]) -> Value {
    let reply = server.request(path, headers);
    assert_eq!(reply.status, 200, "{path}: {}", text(&reply));
    reply.json()
}

#[track_caller]
fn until(what: &str, mut done: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(60);
    while !done() {
        assert!(Instant::now() < end, "{what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// The English name of the town in the detail of `asset`, or null.
fn town(server: &Server, asset: &str) -> Value {
    get_ok(server, &format!("/api/v1/assets/{asset}"), &[])["place"]["town"]["en"].clone()
}

#[track_caller]
fn named(server: &Server, asset: &str, name: &str) {
    until(&format!("the photo is not said to be in {name}"), || {
        town(server, asset) == name
    });
}

fn the_photo(server: &Server) -> String {
    item_named(server, "there.jpg")["id"].as_str().unwrap().to_owned()
}

#[test]
fn an_upload_does_not_wait_for_place_names() {
    let cli = Cli::new();
    cli.import().ok();
    install(&cli, 1);
    let server = Server::start(&cli);
    let bytes = there();
    let length = bytes.len().to_string();
    let headers = [
        ("Fotela-Name", "there.jpg"),
        ("Upload-Length", length.as_str()),
        ("Upload-Complete", "?1"),
    ];
    let reply = raw(&server, "POST", "/api/v1/libraries/family/uploads", &headers, &bytes);
    assert_eq!(reply.header("fotela-outcome"), Some("imported"), "{}", text(&reply));
    named(&server, &the_photo(&server), "Harbour");
}

#[test]
fn names_come_back_after_a_rebuild() {
    let cli = library();
    install(&cli, 1);
    let server = Server::start(&cli);
    named(&server, &the_photo(&server), "Harbour");
    drop(server);
    for name in ["index.db", "index.db-wal", "index.db-shm"] {
        let _ = std::fs::remove_file(cli.data().join("db").join(name));
    }
    assert!(!cli.data().join("db/index.db").exists());
    let server = Server::start(&cli);
    named(&server, &the_photo(&server), "Harbour");
}

#[test]
fn a_landmark_file_put_there_later_names_what_the_towns_have_already() {
    let cli = library();
    install(&cli, 1);
    let server = Server::start(&cli);
    named(&server, &the_photo(&server), "Harbour");
    drop(server);
    install_landmarks(&cli);
    let server = Server::start(&cli);
    let asset = the_photo(&server);
    until("the landmark is not named", || {
        let place = get_ok(&server, &format!("/api/v1/assets/{asset}"), &[])["place"].clone();
        assert_eq!(place["town"]["en"], "Harbour", "{place}");
        place["landmark"]["en"] == "King's Park"
    });
}

#[test]
fn a_new_file_looks_every_photo_up_again() {
    let cli = library();
    install(&cli, 1);
    let server = Server::start(&cli);
    named(&server, &the_photo(&server), "Harbour");
    drop(server);
    std::fs::remove_file(border_file(&cli, 1)).unwrap();
    install(&cli, 2);
    let server = Server::start(&cli);
    named(&server, &the_photo(&server), "New Harbour");
}

#[cfg(unix)]
#[test]
fn no_name_is_looked_up_while_the_server_is_look_only() {
    let cli = library();
    install(&cli, 1);
    let config = cli.data().join("config.toml");
    // Where the originals are stays.
    let kept = std::fs::read_to_string(&config).unwrap_or_default();
    let kept = kept.find("[originals]").map_or("", |at| &kept[at..]).to_owned();
    let socket = cli.dir.path().join("op.sock");
    let configure = |look_only: bool| {
        let text = format!("[operator]\nsocket = {socket:?}\nlook_only = {look_only}\n{kept}");
        std::fs::write(&config, text).unwrap();
    };
    configure(true);
    let server = Server::start(&cli);
    let asset = the_photo(&server);
    // Longer than the worker waits between two looks.
    std::thread::sleep(Duration::from_secs(5));
    let detail = get_ok(&server, &format!("/api/v1/assets/{asset}"), &[]);
    assert!(detail["gps"].is_object(), "{detail}");
    assert_eq!(detail.get("place"), None, "{detail}");
    let state = get_ok(&server, "/api/admin/places", &[]);
    assert_eq!((&state["on"], state.get("waiting")), (&json!(true), None), "{state}");

    // The control: it is looked up once look only ends.
    configure(false);
    cli.run(&["operator", "reload"]).ok();
    named(&server, &asset, "Harbour");
}

#[test]
fn turning_off_that_was_interrupted_is_finished_at_the_next_start() {
    let cli = library();
    install(&cli, 1);
    let server = Server::start(&cli);
    let asset = the_photo(&server);
    named(&server, &asset, "Harbour");
    until("photos are still waiting", || {
        get_ok(&server, "/api/admin/places", &[])["waiting"] == 0
    });
    let page = get_ok(&server, "/api/v1/libraries/family/changes?limit=500", &[]);
    let position = page["next"].as_str().unwrap().to_owned();
    drop(server);
    std::fs::remove_file(border_file(&cli, 1)).unwrap();

    let server = Server::start(&cli);
    assert_eq!(town(&server, &asset), Value::Null);
    let after = format!("/api/v1/libraries/family/changes?after={position}");
    until("the changes feed does not give the photo again", || {
        let changes = get_ok(&server, &after, &[]);
        let changes = changes["changes"].as_array().unwrap();
        let Some(change) = changes.iter().find(|c| c["id"] == asset.as_str()) else {
            return false;
        };
        assert!(change["asset"]["gps"].is_object(), "{change}");
        assert_eq!(change["asset"].get("place"), None, "{change}");
        true
    });
    until("it is still said to be removing", || {
        get_ok(&server, "/api/admin/places", &[])["removing"] == false
    });
}

/// A member's account, with `level` on `family` when given; the account id and its cookie.
fn member(server: &Server, anna: &str, login: &str, level: Option<&str>) -> (String, String) {
    let cookie = [("Cookie", anna)];
    let body = json!({ "login": login, "name": login, "role": "member", "password": PASSWORD });
    let made = server.post("/api/v1/accounts", &body.to_string(), &cookie);
    assert_eq!(made.status, 201, "{}", text(&made));
    let id = made.json()["account"]["account_id"].as_str().unwrap().to_owned();
    if let Some(level) = level {
        let grants = json!({ "grants": [{ "library": "family", "level": level }] }).to_string();
        let granted = server.post(&format!("/api/v1/accounts/{id}"), &grants, &cookie);
        assert_eq!(granted.status, 200, "{}", text(&granted));
    }
    (id, server.login(login, PASSWORD))
}

#[test]
fn place_names_are_given_to_exactly_those_given_the_position() {
    let cli = library();
    install(&cli, 1);
    install_landmarks(&cli);
    let server = Server::start(&cli);
    let asset = the_photo(&server);
    named(&server, &asset, "Harbour");
    until("the landmark is not named", || {
        get_ok(&server, &format!("/api/v1/assets/{asset}"), &[])["place"]["landmark"]["en"] == "King's Park"
    });
    let anna = server.setup("anna", "Anna", PASSWORD);
    let (_, ben) = member(&server, &anna, "ben", Some("reader"));
    let (cleo_id, cleo) = member(&server, &anna, "cleo", None);
    let (_, dan) = member(&server, &anna, "dan", None);
    for (n, (name, args)) in [
        ("album.create", json!({ "album_id": ALBUM, "title": "Holiday" })),
        ("album.add", json!({ "album_id": ALBUM, "assets": [asset] })),
        ("album.share", json!({ "album_id": ALBUM, "shared": true })),
        (
            "album.grant",
            json!({ "album_id": ALBUM, "account_id": cleo_id, "level": "reader" }),
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let body = json!({ "op_id": format!("01JDXN{:020}", 9_200 + n), "op": name, "args": args });
        let reply = server.post(OPS, &body.to_string(), &[("Cookie", anna.as_str())]);
        assert_eq!(reply.status, 200, "{name}: {}", text(&reply));
    }

    for (who, cookie, reads_the_asset, reads_the_library) in [
        ("the owner", &anna, true, true),
        ("a member with a grant", &ben, true, true),
        ("a person an album is shared with", &cleo, true, false),
        ("a stranger", &dan, false, false),
    ] {
        let headers = [("Cookie", cookie.as_str())];
        let reply = server.request(&format!("/api/v1/assets/{asset}"), &headers);
        assert_eq!(reply.status == 200, reads_the_asset, "{who}: {}", text(&reply));
        let detail = reply.json();
        assert_eq!(detail.get("gps").is_some(), detail.get("place").is_some(), "{who}: {detail}");
        // Whoever reads the library has both, and a stranger neither.
        if reads_the_library || !reads_the_asset {
            assert_eq!(detail.get("place").is_some(), reads_the_library, "{who}: {detail}");
        }

        let reply = server.request("/api/v1/libraries/family/changes?limit=500", &headers);
        assert_eq!(reply.status == 200, reads_the_library, "{who}: {}", text(&reply));
        if !reads_the_library {
            for name in ["Harbour", "King's Park"] {
                assert!(!text(&reply).contains(name), "{who}: {}", text(&reply));
            }
            continue;
        }
        let changes = reply.json();
        let changes = changes["changes"].as_array().unwrap();
        let change = changes.iter().find(|c| c["id"] == asset.as_str()).unwrap();
        assert!(change["asset"]["gps"].is_object(), "{who}: {change}");
        assert_eq!(change["asset"]["place"]["town"]["en"], "Harbour", "{who}: {change}");
        assert_eq!(change["asset"]["place"]["landmark"]["en"], "King's Park", "{who}: {change}");
    }
}

#[test]
fn where_places_is_fixed_the_routes_refuse_and_the_state_is_shown() {
    let cli = library();
    install(&cli, 1);
    let config = cli.data().join("config.toml");
    let text_before = std::fs::read_to_string(&config).unwrap_or_default();
    std::fs::write(&config, format!("[fixed]\nsettings = [\"places\"]\n{text_before}")).unwrap();
    let server = Server::start(&cli);
    let anna = server.setup("anna", "Anna", PASSWORD);
    let cookie = [("Cookie", anna.as_str())];
    for path in [
        "/api/admin/places/on",
        "/api/admin/places/cancel",
        "/api/admin/places/off",
        "/api/admin/places/landmarks/on",
        "/api/admin/places/landmarks/cancel",
        "/api/admin/places/landmarks/off",
    ] {
        let reply = server.post(path, "{}", &cookie);
        assert_eq!(
            (reply.status, reply.header("fotela-code")),
            (403, Some("fixed")),
            "{path}: {}",
            text(&reply)
        );
    }
    assert!(border_file(&cli, 1).exists());
    let reply = server.request("/api/admin/places", &cookie);
    assert_eq!(reply.header("cache-control"), Some("no-store"));
    let state = get_ok(&server, "/api/admin/places", &cookie);
    assert_eq!(state["on"], true, "{state}");
    assert_eq!(state["file"]["id"], "small.1", "{state}");
    assert_eq!(state["update"], true, "{state}");
}

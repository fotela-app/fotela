//! A writer's collect-link routes on an album, and the waiting list, asked of the real `fotela serve`.
//!
//! A guest's file is made by recording `asset.guest` with `debug op` while no server runs: the
//! guest's own routes are another program's business.

use crate::common;

use common::*;
use serde_json::{Value, json};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

const ALBUM: &str = "holiday";
const GUEST: &str = "0123456789abcdef0123456789abcdef";

fn fresh_op_id() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    format!("01JDXN{:020}", NEXT.fetch_add(1, Ordering::Relaxed))
}

fn op(name: &str, args: Value) -> String {
    json!({ "op_id": fresh_op_id(), "op": name, "args": args }).to_string()
}

fn text(reply: &Reply) -> String {
    String::from_utf8_lossy(&reply.body).into_owned()
}

/// Seconds since 1970 of `2027-01-31T00:00:00Z`.
fn unix_of(time: &str) -> i64 {
    let n = |range: std::ops::Range<usize>| time[range].parse::<i64>().unwrap();
    let (y, m, d) = (n(0..4), n(5..7), n(8..10));
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    days * 86_400 + n(11..13) * 3600 + n(14..16) * 60 + n(17..19)
}

fn now_s() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() as i64
}

fn later(seconds: i64) -> String {
    let t = now_s() + seconds;
    let days = t.div_euclid(86_400);
    let rest = t.rem_euclid(86_400);
    // The civil date of a day number.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        rest / 3600,
        rest % 3600 / 60,
        rest % 60
    )
}

struct World {
    cli: Cli,
    server: Server,
    anna: String,
    cleo: String,
    ben: String,
    eve: String,
    /// The ids of the first three assets of `family`.
    assets: Vec<String>,
}

impl World {
    fn ask(&self, method: &str, path: &str, body: &str, cookie: &str) -> Reply {
        let extra: Vec<(&str, &str)> = if cookie.is_empty() { vec![] } else { vec![("Cookie", cookie)] };
        if method == "GET" {
            self.server.request(path, &extra)
        } else {
            self.server.change(method, path, body, &extra)
        }
    }

    /// Cleo, a writer, asks.
    fn writer(&self, method: &str, path: &str, body: Value) -> Reply {
        let body = if body.is_null() { String::new() } else { body.to_string() };
        self.ask(method, path, &body, &self.cleo)
    }

    fn make(&self, body: Value) -> Reply {
        self.writer("POST", &format!("/api/v1/albums/{ALBUM}/collect"), body)
    }

    fn waiting(&self) -> Vec<Value> {
        let reply = self.writer("GET", &format!("/api/v1/albums/{ALBUM}/waiting"), Value::Null);
        assert_eq!(reply.status, 200, "{}", text(&reply));
        reply.json()["assets"].as_array().unwrap().clone()
    }

    fn waiting_ids(&self) -> Vec<String> {
        self.waiting().iter().map(|a| a["id"].as_str().unwrap().to_owned()).collect()
    }

    fn timeline_ids(&self) -> Vec<String> {
        let reply = self.ask("GET", "/api/v1/libraries/family/timeline?limit=100", "", &self.cleo);
        assert_eq!(reply.status, 200, "{}", text(&reply));
        reply.json()["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|i| i["id"].as_str().unwrap().to_owned())
            .collect()
    }

    fn album_ids(&self) -> Vec<String> {
        let reply = self.ask("GET", &format!("/api/v1/albums/{ALBUM}/assets"), "", &self.cleo);
        assert_eq!(reply.status, 200, "{}", text(&reply));
        reply.json()["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|i| i["id"].as_str().unwrap().to_owned())
            .collect()
    }

    fn journal(&self) -> String {
        let root = self.cli.data().join("meta/family/journal");
        self.cli
            .files("meta/family/journal")
            .into_iter()
            .map(|rel| String::from_utf8_lossy(&std::fs::read(root.join(rel)).unwrap()).into_owned())
            .collect()
    }
}

/// `family` with its pictures; anna (administrator), cleo (writer), ben (reader) and eve (no grant)
/// logged in; cleo's album `holiday`. With `link`, a link that reviews is made, and the first
/// `guests` pictures are guests' files waiting in it. Returns the link's id too.
fn world(link: bool, guests: usize) -> (World, String) {
    let cli = Cli::new();
    cli.import().ok();
    let mut ids: Vec<String> = cli.assets().into_iter().map(|(id, _)| id).collect();
    ids.sort();
    ids.truncate(3);
    let mut server = Server::start(&cli);
    let link_id = {
        let anna = server.setup("anna", "Anna", "anna-password-1");
        let make = |name: &str, grant: Option<&str>| {
            let password = format!("{name}-password-1");
            let body = json!({ "login": name, "name": name, "role": "member", "password": password });
            let created = server.post("/api/v1/accounts", &body.to_string(), &[("Cookie", &anna)]);
            assert_eq!(created.status, 201, "{name}: {}", text(&created));
            let id = created.json()["account"]["account_id"].as_str().unwrap().to_owned();
            if let Some(level) = grant {
                let granted = server.post(
                    &format!("/api/v1/accounts/{id}"),
                    &json!({ "grants": [{ "library": "family", "level": level }] }).to_string(),
                    &[("Cookie", &anna)],
                );
                assert_eq!(granted.status, 200, "{}", text(&granted));
            }
            password
        };
        let cleo = make("cleo", Some("writer"));
        make("ben", Some("reader"));
        make("eve", None);
        let cleo_cookie = server.login("cleo", &cleo);
        let created = server.change(
            "POST",
            "/api/v1/libraries/family/ops",
            &op("album.create", json!({ "album_id": ALBUM, "title": "Holiday" })),
            &[("Cookie", &cleo_cookie)],
        );
        assert_eq!(created.status, 200, "{}", text(&created));
        if link {
            let made = server.change(
                "POST",
                &format!("/api/v1/albums/{ALBUM}/collect"),
                "{}",
                &[("Cookie", &cleo_cookie)],
            );
            assert_eq!(made.status, 201, "{}", text(&made));
            made.json()["link"]["link_id"].as_str().unwrap().to_owned()
        } else {
            String::new()
        }
    };
    if guests > 0 {
        drop(server);
        for id in ids.iter().take(guests) {
            let args = json!({
                "asset_id": id, "album_id": ALBUM, "link_id": link_id, "guest_id": GUEST, "name": "Rose", "waiting": true
            });
            cli.run(&["debug", "op", "--library", "family", "asset.guest", &args.to_string()])
                .ok();
        }
        server = Server::start(&cli);
    }
    let (anna, cleo, ben, eve) = (
        server.login("anna", "anna-password-1"),
        server.login("cleo", "cleo-password-1"),
        server.login("ben", "ben-password-1"),
        server.login("eve", "eve-password-1"),
    );
    (
        World {
            cli,
            server,
            anna,
            cleo,
            ben,
            eve,
            assets: ids,
        },
        link_id,
    )
}

#[test]
fn a_writer_makes_a_collect_link_with_an_end_and_reads_it_again_with_its_token() {
    let (w, _) = world(false, 0);
    let ends = later(7 * 86_400);
    let made = w.make(json!({ "ends": ends }));
    assert_eq!(made.status, 201, "{}", text(&made));
    let body = made.json();
    let token = body["token"].as_str().unwrap().to_owned();
    assert!(token.starts_with("fc1_") && token.len() == 4 + 64, "{token}");
    let link = &body["link"];
    assert_eq!(link["album_id"], ALBUM);
    assert_eq!(link["ends"], ends.as_str());
    assert_eq!(
        (link["on"].as_bool(), link["review"].as_bool(), link["guests_see"].as_bool()),
        (Some(true), Some(true), Some(false))
    );
    assert_eq!(link["files"], 0);
    assert!(link["changed"].is_string());
    assert!(link.get("token").is_none());

    let again = w.writer("GET", &format!("/api/v1/albums/{ALBUM}/collect"), Value::Null);
    assert_eq!(again.status, 200);
    assert_eq!(again.header("cache-control"), Some("no-store"));
    let again = again.json();
    assert_eq!(again["token"], token.as_str());
    assert_eq!(again["link"], *link);

    // The journal never holds the token; the links document does, while the link is live.
    assert!(!w.journal().contains(&token));
    let links = std::fs::read_to_string(w.cli.data().join("meta/system/links.json")).unwrap();
    assert!(links.contains(&token));
    assert!(links.contains(link["link_id"].as_str().unwrap()));
}

#[test]
fn a_link_made_without_an_end_ends_thirty_days_later() {
    let (w, _) = world(false, 0);
    let made = w.make(json!({}));
    assert_eq!(made.status, 201, "{}", text(&made));
    let ends = unix_of(made.json()["link"]["ends"].as_str().unwrap());
    assert!((ends - (now_s() + 30 * 86_400)).abs() < 120, "{ends}");
    // "never" is a link with no end; it is not a missing one.
    let (w, _) = world(false, 0);
    let never = w.make(json!({ "ends": null, "review": false, "guests_see": true }));
    assert_eq!(never.status, 201, "{}", text(&never));
    let link = never.json()["link"].clone();
    assert!(link.get("ends").is_none(), "{link}");
    assert_eq!(
        (link["review"].as_bool(), link["guests_see"].as_bool()),
        (Some(false), Some(true))
    );
    let past = w.make(json!({ "ends": "2020-01-01T00:00:00Z" }));
    assert_eq!(past.status, 400, "{}", text(&past));
}

#[test]
fn a_reader_and_an_account_the_album_is_not_shown_to_make_no_link() {
    let (w, _) = world(false, 0);
    let path = format!("/api/v1/albums/{ALBUM}/collect");
    assert_eq!(w.ask("POST", &path, "{}", &w.ben).status, 403);
    assert_eq!(w.ask("POST", &path, "{}", &w.eve).status, 404);
    assert_eq!(w.ask("POST", &path, "{}", "").status, 401);
    assert_eq!(w.writer("GET", &path, Value::Null).status, 404, "nothing was written");
    // An end in the past is refused, and an unknown key too.
    assert_eq!(w.make(json!({ "ends": "2020-01-01T00:00:00Z" })).status, 400);
    assert_eq!(w.make(json!({ "token": "x" })).status, 400);
    assert_eq!(w.make(json!({})).status, 201);
    let again = w.make(json!({}));
    assert_eq!(again.status, 409, "{}", text(&again));
    assert_eq!(w.ask("GET", &path, "", &w.ben).status, 403);
    assert_eq!(w.ask("GET", &path, "", &w.eve).status, 404);
    // An administrator has every library.
    assert_eq!(w.ask("GET", &path, "", &w.anna).status, 200);
}

#[test]
fn a_collect_link_switches_off_and_on_and_changes_its_end_and_keeps_the_rest() {
    let (w, id) = world(true, 0);
    let path = format!("/api/v1/albums/{ALBUM}/collect/{id}");
    let off = w.writer("POST", &path, json!({ "on": false }));
    assert_eq!(off.status, 200, "{}", text(&off));
    let link = off.json()["link"].clone();
    assert_eq!(
        (link["on"].as_bool(), link["review"].as_bool(), link["guests_see"].as_bool()),
        (Some(false), Some(true), Some(false))
    );
    assert!(link["ends"].is_string(), "the end stays when it is not given");
    let on = w.writer("POST", &path, json!({ "on": true, "ends": null, "guests_see": true }));
    assert_eq!(on.status, 200, "{}", text(&on));
    let link = on.json()["link"].clone();
    assert_eq!((link["on"].as_bool(), link["guests_see"].as_bool()), (Some(true), Some(true)));
    assert!(link.get("ends").is_none(), "{link}");
    let end = later(3600);
    let sooner = w.writer("POST", &path, json!({ "ends": end }));
    assert_eq!(sooner.json()["link"]["ends"], end.as_str());
    let read = w
        .writer("GET", &format!("/api/v1/albums/{ALBUM}/collect"), Value::Null)
        .json();
    assert_eq!(read["link"]["ends"], end.as_str());
    assert!(read["token"].is_string(), "the same link, the same token");
    assert_eq!(w.writer("POST", &path, json!({ "on": "yes" })).status, 400);
    assert_eq!(w.ask("POST", &path, "{}", &w.ben).status, 403);
    assert_eq!(
        w.writer(
            "POST",
            &format!("/api/v1/albums/{ALBUM}/collect/01JDXT00000000000000000001"),
            json!({})
        )
        .status,
        404
    );
}

#[test]
fn a_removed_collect_link_is_gone_for_good_and_a_new_one_can_be_made() {
    let (w, id) = world(true, 0);
    let token = w
        .writer("GET", &format!("/api/v1/albums/{ALBUM}/collect"), Value::Null)
        .json()["token"]
        .as_str()
        .unwrap()
        .to_owned();
    let path = format!("/api/v1/albums/{ALBUM}/collect/{id}");
    assert_eq!(w.ask("POST", &format!("{path}/remove"), "{}", &w.ben).status, 403);
    let removed = w.writer("POST", &format!("{path}/remove"), json!({}));
    assert_eq!(removed.status, 200, "{}", text(&removed));
    assert_eq!(
        w.writer("GET", &format!("/api/v1/albums/{ALBUM}/collect"), Value::Null)
            .status,
        404
    );
    assert_eq!(w.writer("POST", &path, json!({ "on": true })).status, 404);
    assert_eq!(w.writer("POST", &format!("{path}/remove"), json!({})).status, 404);
    let links = std::fs::read_to_string(w.cli.data().join("meta/system/links.json")).unwrap();
    assert!(!links.contains(&token), "the server no longer holds it");

    let fresh = w.make(json!({}));
    assert_eq!(fresh.status, 201, "{}", text(&fresh));
    let fresh = fresh.json();
    assert_ne!(fresh["link"]["link_id"], id.as_str());
    assert_ne!(fresh["token"], token.as_str());
    // The old id stays removed.
    assert_eq!(w.writer("POST", &path, json!({ "on": true })).status, 404);
    assert!(!w.journal().contains(fresh["token"].as_str().unwrap()));
}

#[test]
fn a_waiting_file_is_listed_for_writers_only_and_let_in_it_is_in_the_album_and_the_timeline() {
    let (w, id) = world(true, 2);
    let (first, second) = (w.assets[0].clone(), w.assets[1].clone());
    let path = format!("/api/v1/albums/{ALBUM}/waiting");
    let waiting = w.waiting();
    assert_eq!(waiting.len(), 2);
    for item in &waiting {
        assert_eq!(item["guest_name"], "Rose");
        assert!(item["added"].is_string() && item["version"].is_string());
    }
    assert_eq!(w.ask("GET", &path, "", &w.ben).status, 403);
    assert_eq!(w.ask("GET", &path, "", &w.eve).status, 404);
    let reader = w.ask(
        "POST",
        &format!("{path}/let-in"),
        &json!({ "assets": [first] }).to_string(),
        &w.ben,
    );
    assert_eq!(reader.status, 403);
    assert!(!w.timeline_ids().contains(&first), "no other read returns a waiting file");
    assert!(!w.album_ids().contains(&first));
    let link = w
        .writer("GET", &format!("/api/v1/albums/{ALBUM}/collect"), Value::Null)
        .json();
    assert_eq!(link["link"]["link_id"], id.as_str());
    assert_eq!(link["link"]["files"], 2);

    // A file that is not waiting in this album is refused, and nothing of the request is done.
    let outside = w.assets[2].clone();
    let refused = w.writer("POST", &format!("{path}/let-in"), json!({ "assets": [first, outside] }));
    assert_eq!(refused.status, 400, "{}", text(&refused));
    assert_eq!(w.waiting_ids().len(), 2);
    assert_eq!(
        w.writer("POST", &format!("{path}/let-in"), json!({ "assets": [] })).status,
        400
    );

    let let_in = w.writer("POST", &format!("{path}/let-in"), json!({ "assets": [first] }));
    assert_eq!(let_in.status, 200, "{}", text(&let_in));
    assert_eq!(w.waiting_ids(), vec![second.clone()]);
    assert!(w.timeline_ids().contains(&first));
    assert!(w.album_ids().contains(&first));
    assert!(!w.timeline_ids().contains(&second));
}

#[test]
fn a_waiting_file_left_out_is_in_the_trash_and_restoring_it_makes_it_wait_again() {
    let (w, _) = world(true, 1);
    let file = w.assets[0].clone();
    let path = format!("/api/v1/albums/{ALBUM}/waiting/leave-out");
    assert_eq!(
        w.ask("POST", &path, &json!({ "assets": [file] }).to_string(), &w.ben).status,
        403
    );
    let left = w.writer("POST", &path, json!({ "assets": [file] }));
    assert_eq!(left.status, 200, "{}", text(&left));
    assert!(w.waiting_ids().is_empty());
    let trash = w.ask("GET", "/api/v1/libraries/family/trash", "", &w.cleo);
    assert_eq!(trash.status, 200, "{}", text(&trash));
    assert!(
        trash.json()["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|i| i["id"] == file.as_str()),
        "{}",
        text(&trash)
    );

    let restored = w.ask(
        "POST",
        "/api/v1/libraries/family/ops",
        &op("asset.restore", json!({ "assets": [file] })),
        &w.cleo,
    );
    assert_eq!(restored.status, 200, "{}", text(&restored));
    assert_eq!(w.waiting_ids(), vec![file.clone()]);
    assert!(!w.timeline_ids().contains(&file), "waiting, not visible");
}

#[test]
fn the_generic_write_route_refuses_the_four_collect_operations() {
    let (w, id) = world(true, 1);
    let file = w.assets[0].clone();
    let cases = [
        (
            "album.collect",
            json!({ "album_id": ALBUM, "link_id": id, "ends": null, "on": true, "review": false, "guests_see": false }),
        ),
        ("album.collect_remove", json!({ "album_id": ALBUM, "link_id": id })),
        (
            "asset.guest",
            json!({ "asset_id": file, "album_id": ALBUM, "link_id": id, "guest_id": GUEST, "name": "X", "waiting": true }),
        ),
        ("asset.release", json!({ "asset_id": file })),
    ];
    let before = w.journal();
    for (name, args) in cases {
        for route in ["ops", "batch"] {
            let reply = w.ask(
                "POST",
                &format!("/api/v1/libraries/family/{route}"),
                &op(name, args.clone()),
                &w.cleo,
            );
            assert_eq!(reply.status, 400, "{name} through {route}: {}", text(&reply));
            assert!(text(&reply).contains(name), "{}", text(&reply));
        }
    }
    assert_eq!(w.journal(), before, "nothing was written");
    assert_eq!(w.waiting_ids(), vec![file]);
}

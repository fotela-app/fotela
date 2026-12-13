//! What the `accounts` specification promises, asked of the real binary from the outside.

use crate::common;
use common::*;
use fotela_media::testkit::{JpegSpec, MovSpec, mov, photo_jpeg};
use serde_json::{Value, json};
use std::ffi::OsStr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

const ANNA: &str = "anna's long password";
const BEN: &str = "ben's long password";
const CLEO: &str = "cleo's long password";
const DAN: &str = "dan's long password";
const EVE: &str = "eve's long password";

/// An id no asset has.
const GHOST: &str = "01JDXK3M8Q4T7W2N5R9B6C0FHZ";
/// The album of `family` the walk's `{album_id}` names (`walk` makes it).
const WALK_ALBUM: &str = "01ARZ3NDEKTSV4RRFFQ69G5FAV";
/// A well-formed upload id that no upload has.
const NO_UPLOAD: &str = "0123456789abcdef0123456789abcdef";
const ERROR_TEXT: &str = "wrong login name or password";

/// Short waits: three failures delay by 200 ms at most, six lock for 2 s.
const GUESSING: &str = "batch_files=4,durable=0,segment_max_records=3,password_memory_kib=64,password_passes=1,\
                        login_delay_after=3,login_delay_max_ms=200,login_lock_after=6,login_lock_ms=2000";

/// A valid operation id nobody used before in this process.
fn fresh_op_id() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    format!("01JDXN{:020}", NEXT.fetch_add(1, Ordering::Relaxed))
}

fn op(name: &str, args: Value) -> String {
    json!({ "op_id": fresh_op_id(), "op": name, "args": args }).to_string()
}

fn favorite(asset: &str) -> String {
    op("favorite.set", json!({ "assets": [asset], "value": true }))
}

/// A picture that decodes, dated so that it is on the timeline.
fn picture(payload: &[u8], date: &str) -> Vec<u8> {
    photo_jpeg(
        &JpegSpec {
            date_time_original: Some(date),
            payload,
            ..Default::default()
        },
        400,
        200,
    )
}

/// `family`: the usual files, two pictures that decode and a lone video; `trips`: one picture that decodes.
fn family_and_trips() -> Cli {
    let cli = Cli::new();
    cli.run(&["library", "create", "trips"]).ok();
    cli.write("real/upright.jpg", &picture(b"upright", "2021:03:01 10:00:00"));
    cli.write(
        "real/turned.jpg",
        &photo_jpeg(
            &JpegSpec {
                date_time_original: Some("2021:03:02 10:00:00"),
                orientation: Some(6),
                payload: b"turned",
                ..Default::default()
            },
            400,
            200,
        ),
    );
    cli.write(
        "VID_9.MOV",
        &mov(&MovSpec {
            duration_ms: 2500,
            payload: b"lone video",
            ..Default::default()
        }),
    );
    cli.import().ok();
    let trips = cli.dir.path().join("trips-src");
    std::fs::create_dir_all(&trips).unwrap();
    std::fs::write(trips.join("upright.jpg"), picture(b"upright in trips", "2022:05:05 10:00:00")).unwrap();
    cli.run(&["import", trips.to_str().unwrap(), "--library", "trips"]).ok();
    cli
}

/// One person: what they log in with, the cookie of their session, their account id.
struct Person {
    login: &'static str,
    password: &'static str,
    cookie: String,
    id: String,
}

struct People {
    nobody: Person,
    eve: Person,
    ben: Person,
    cleo: Person,
    dan: Person,
    anna: Person,
}

impl People {
    /// In the order the table is read: nobody first, the administrator last.
    fn everyone(&self) -> [&Person; 6] {
        [&self.nobody, &self.eve, &self.ben, &self.cleo, &self.dan, &self.anna]
    }
    fn logged_in_again(&mut self, server: &Server) {
        for person in [&mut self.eve, &mut self.ben, &mut self.cleo, &mut self.dan, &mut self.anna] {
            person.cookie = server.login(person.login, person.password);
        }
    }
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

fn text(reply: &Reply) -> String {
    String::from_utf8_lossy(&reply.body).into_owned()
}

/// Set up administrator `anna`; create `ben` (reader on `family`), `cleo` (writer on `family`),
/// `dan` (owner on `trips` only) and `eve` (no grant); every one of them logged in.
fn people(server: &Server) -> People {
    let anna = server.setup("anna", "Anna", ANNA);
    let listed = server.request("/api/accounts", &with(&anna)).json();
    let anna_id = listed["accounts"][0]["account_id"].as_str().unwrap().to_owned();
    let make = |login: &'static str, password: &'static str, grants: Value| -> Person {
        let body = json!({ "login": login, "name": login, "role": "member", "password": password });
        let created = server.post("/api/accounts", &body.to_string(), &with(&anna));
        assert_eq!(created.status, 201, "creating {login}: {}", text(&created));
        let id = created.json()["account"]["account_id"].as_str().unwrap().to_owned();
        if !grants.as_array().unwrap().is_empty() {
            let granted = server.post(
                &format!("/api/accounts/{id}"),
                &json!({ "grants": grants }).to_string(),
                &with(&anna),
            );
            assert_eq!(granted.status, 200, "granting {login}: {}", text(&granted));
        }
        let cookie = server.login(login, password);
        Person {
            login,
            password,
            cookie,
            id,
        }
    };
    let ben = make("ben", BEN, json!([{ "library": "family", "level": "reader" }]));
    let cleo = make("cleo", CLEO, json!([{ "library": "family", "level": "writer" }]));
    let dan = make("dan", DAN, json!([{ "library": "trips", "level": "owner" }]));
    let eve = make("eve", EVE, json!([]));
    People {
        nobody: Person {
            login: "nobody",
            password: "",
            cookie: String::new(),
            id: String::new(),
        },
        eve,
        ben,
        cleo,
        dan,
        anna: Person {
            login: "anna",
            password: ANNA,
            cookie: anna,
            id: anna_id,
        },
    }
}

/// The id of the decodable picture `upright.jpg` of `slug`, as `cookie` sees the timeline.
fn a_picture(server: &Server, cookie: &str, slug: &str) -> String {
    let reply = ask(
        server,
        "GET",
        &format!("/api/v1/libraries/{slug}/timeline?limit=100"),
        "",
        cookie,
    );
    assert_eq!(reply.status, 200, "{slug}: {}", text(&reply));
    let timeline = reply.json();
    let found: Vec<&Value> = timeline["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|i| i["name"] == "upright.jpg")
        .collect();
    assert_eq!(found.len(), 1, "upright.jpg in {slug}: {timeline}");
    found[0]["id"].as_str().unwrap().to_owned()
}

/// The ids of every asset of `slug` on the dated timeline.
fn asset_ids(server: &Server, cookie: &str, slug: &str) -> Vec<String> {
    let reply = ask(
        server,
        "GET",
        &format!("/api/v1/libraries/{slug}/timeline?limit=100"),
        "",
        cookie,
    );
    assert_eq!(reply.status, 200);
    reply.json()["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["id"].as_str().unwrap().to_owned())
        .collect()
}

fn port(server: &Server) -> &str {
    server.addr.rsplit(':').next().unwrap()
}

fn token_of(cookie: &str) -> &str {
    cookie.split_once('=').unwrap().1
}

fn slugs(server: &Server, cookie: &str) -> Vec<String> {
    let reply = ask(server, "GET", "/api/v1/libraries", "", cookie);
    assert_eq!(reply.status, 200, "{}", text(&reply));
    let mut slugs: Vec<String> = reply.json()["libraries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l["slug"].as_str().unwrap().to_owned())
        .collect();
    slugs.sort();
    slugs
}

fn attempt(server: &Server, login: &str, password: &str) -> Reply {
    let body = json!({ "login": login, "password": password }).to_string();
    server.post("/api/v1/session", &body, &[])
}

#[track_caller]
fn is_wrong_login(reply: &Reply, what: &str) {
    assert_eq!(reply.status, 401, "{what}: {}", text(reply));
    assert_eq!(reply.json(), json!({ "error": ERROR_TEXT, "code": "wrong_login" }), "{what}");
    assert!(reply.header("set-cookie").is_none(), "{what}");
}

#[track_caller]
fn is_told_to_wait(reply: &Reply, what: &str) {
    assert_eq!(reply.status, 429, "{what}: {}", text(reply));
    let seconds: u64 = reply
        .header("retry-after")
        .unwrap_or_else(|| panic!("{what}: no retry-after"))
        .parse()
        .unwrap();
    assert!(seconds >= 1, "{what}: retry-after {seconds}");
}

fn without_date(reply: &Reply) -> Vec<(String, String)> {
    let mut headers: Vec<(String, String)> = reply.headers.iter().filter(|(n, _)| n != "date").cloned().collect();
    headers.sort();
    headers
}

/// Create an account from the command line while no server runs.
fn create_account(cli: &Cli, login: &str, password: &str, admin: bool) {
    let mut args = vec!["account", "create", login];
    if admin {
        args.push("--admin");
    }
    cli.run_with_input(&args, &format!("{password}\n")).ok();
}

fn accounts_file(cli: &Cli) -> Vec<u8> {
    std::fs::read(cli.data().join("meta/system/accounts.json")).unwrap()
}

/// Every file below `sub` with its bytes.
fn contents(cli: &Cli, sub: &str) -> Vec<(String, Vec<u8>)> {
    let root = cli.data().join(sub);
    cli.files(sub)
        .into_iter()
        .map(|rel| {
            let bytes = std::fs::read(root.join(&rel)).unwrap();
            (rel, bytes)
        })
        .collect()
}

/// The journal line of the operation `op_id` in `family`.
fn journal_line(cli: &Cli, op_id: &str) -> String {
    let lines: Vec<String> = contents(cli, "meta/family/journal")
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

fn op_id_of(body: &str) -> String {
    serde_json::from_str::<Value>(body).unwrap()["op_id"]
        .as_str()
        .unwrap()
        .to_owned()
}

/// What one person got for one route.
struct Seen {
    route: String,
    needs: String,
    who: &'static str,
    status: u16,
    reply: Reply,
}

/// Request every route `debug routes` prints, as every kind of person, against `family`.
fn walk(cli: &Cli, server: &Server, people: &People) -> Vec<Seen> {
    let routes = cli.run(&["debug", "routes"]).ok().json();
    let routes = routes.as_array().unwrap();
    assert!(routes.len() >= 20, "{routes:?}");
    let asset = a_picture(server, &people.anna.cookie, "family");
    // An album of `family` that is shown to no one, so that the album routes have one to read.
    let made = ask(
        server,
        "POST",
        "/api/v1/libraries/family/ops",
        &op("album.create", json!({ "album_id": WALK_ALBUM, "title": "Walk" })),
        &people.anna.cookie,
    );
    assert!(
        made.status == 200 || text(&made).contains("already exists"),
        "{}",
        text(&made)
    );
    let mut seen = Vec::new();
    for route in routes {
        let method = route["method"].as_str().unwrap();
        let pattern = route["path"].as_str().unwrap();
        let needs = route["needs"].as_str().unwrap();
        assert!(
            ["nothing", "session", "reader", "reader or shown", "writer", "administrator"].contains(&needs),
            "{method} {pattern} needs {needs:?}: a new kind of route must be added to this test on purpose"
        );
        let path = pattern
            .replace("{slug}", "family")
            .replace("{month}", "2020-01")
            .replace("{asset_id}", &asset)
            .replace("{album_id}", WALK_ALBUM)
            .replace("{person_id}", GHOST)
            .replace("{edge}", "256")
            .replace("{account_id}", &people.ben.id)
            .replace("{device_id}", GHOST)
            .replace("{id}", NO_UPLOAD)
            .replace("{section}", "account")
            .replace("{file}", "no-such-file.js");
        // The two collection reads need a filter; what the walk checks is who may call.
        let path = match pattern {
            "/api/v1/libraries/{slug}/assets" | "/api/v1/libraries/{slug}/assets/ids" => format!("{path}?favorite=1"),
            _ => path,
        };
        assert!(!path.contains('{'), "{method} {pattern}: a placeholder is left");
        for who in people.everyone() {
            let body = match (method, pattern) {
                ("POST", "/api/v1/libraries/{slug}/ops" | "/api/v1/libraries/{slug}/batch") => favorite(&asset),
                ("POST", "/api/libraries/{slug}/time-zone") => json!({ "zone": "Europe/Berlin" }).to_string(),
                _ => "{}".to_owned(),
            };
            // A throwaway session, so that logging out does not end the person's own.
            let cookie = if method == "DELETE" && pattern == "/api/v1/session" && !who.cookie.is_empty() {
                server.login(who.login, who.password)
            } else {
                who.cookie.clone()
            };
            let reply = ask(server, method, &path, &body, &cookie);
            seen.push(Seen {
                route: format!("{method} {pattern}"),
                needs: needs.to_owned(),
                who: who.login,
                status: reply.status,
                reply,
            });
        }
    }
    seen
}

/// Check every answer of a walk against the table. With `no_login`, nobody is `anna`.
fn follows_the_table(seen: &[Seen], no_login: bool) {
    let mut wrong = Vec::new();
    for s in seen {
        let who = if no_login && s.who == "nobody" { "anna" } else { s.who };
        let status = s.status;
        let mut open = !matches!(status, 401 | 403 | 404);
        // The walk's picture is a JPEG, which has no copy: "no copy" is the route's own answer,
        // given only to someone who got past the guard.
        if s.route.ends_with("/api/v1/assets/{asset_id}/jpeg") && status == 404 && text(&s.reply).contains("no copy") {
            open = true;
        }
        let fine = match (s.needs.as_str(), who) {
            ("nothing", _) => !matches!(status, 401 | 403),
            (_, "nobody") => status == 401,
            // No one has a device here: every logged-in person is told there is no such device.
            ("session", _) if s.route == "DELETE /api/v1/devices/{device_id}" => status == 404,
            // No one has an upload here: an upload is found only for the account that made it.
            (_, _) if s.route.ends_with("/api/v1/uploads/{id}") => status == 404,
            ("session", _) => open,
            // No album is shown to anyone in the walk: an album grant admits no one here.
            ("reader" | "reader or shown", "eve" | "dan") => status == 404,
            ("reader" | "reader or shown", _) => open,
            ("writer", "eve" | "dan") => status == 404,
            ("writer", "ben") => status == 403,
            ("writer", _) => open,
            ("administrator", "anna") => !matches!(status, 401 | 403),
            ("administrator", _) => status == 403,
            (other, _) => panic!("{} needs {other:?}", s.route),
        };
        if !fine {
            wrong.push(format!(
                "{} as {} (needs {}): status {status}, body {}",
                s.route,
                s.who,
                s.needs,
                text(&s.reply)
            ));
        }
    }
    assert!(wrong.is_empty(), "the table is not followed:\n{}", wrong.join("\n"));
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty() && haystack.windows(needle.len()).any(|w| w == needle)
}

/// Whether the whole reply, headers included, holds `needle`.
fn reply_holds(reply: &Reply, needle: &str) -> bool {
    let mut all = reply.body.clone();
    for (name, value) in &reply.headers {
        all.extend_from_slice(format!("\n{name}: {value}").as_bytes());
    }
    contains(&all, needle.as_bytes())
}

// ---- Who sees what --------------------------------------------------------------------------

#[test]
fn every_route_answers_each_kind_of_person_as_the_table_says() {
    let cli = family_and_trips();
    let server = Server::start(&cli);
    let people = people(&server);
    let seen = walk(&cli, &server, &people);
    follows_the_table(&seen, false);
    // The walk covered every route and every kind of person.
    let routes: std::collections::BTreeSet<&str> = seen.iter().map(|s| s.route.as_str()).collect();
    assert_eq!(seen.len(), routes.len() * 6, "{routes:?}");
}

#[test]
fn a_library_that_is_not_granted_looks_exactly_like_one_that_does_not_exist() {
    let cli = family_and_trips();
    let server = Server::start(&cli);
    let people = people(&server);
    let asset = a_picture(&server, &people.anna.cookie, "family");
    let eve = &people.eve.cookie;
    let ops = favorite(&asset);
    let zone = json!({ "zone": "Europe/Berlin" }).to_string();
    let cases: [(&str, String, String, &str); 8] = [
        (
            "timeline",
            "/api/v1/libraries/family/timeline".into(),
            "/api/v1/libraries/nosuch/timeline".into(),
            "GET",
        ),
        ("thumbnail", format!("/t/{asset}/256"), format!("/t/{GHOST}/256"), "GET"),
        ("original", format!("/o/{asset}"), format!("/o/{GHOST}"), "GET"),
        (
            "original, live video",
            format!("/o/{asset}?role=live_video"),
            format!("/o/{GHOST}?role=live_video"),
            "GET",
        ),
        (
            "time zone, read",
            "/api/libraries/family/time-zone".into(),
            "/api/libraries/nosuch/time-zone".into(),
            "GET",
        ),
        (
            "time zone, convert",
            "/api/libraries/family/time-zone".into(),
            "/api/libraries/nosuch/time-zone".into(),
            "POST",
        ),
        (
            "ops",
            "/api/v1/libraries/family/ops".into(),
            "/api/v1/libraries/nosuch/ops".into(),
            "POST",
        ),
        (
            "ops, bad body",
            "/api/v1/libraries/family/ops".into(),
            "/api/v1/libraries/nosuch/ops".into(),
            "POST",
        ),
    ];
    for (what, real, ghost, method) in cases {
        let body = match what {
            "time zone, convert" => zone.as_str(),
            "ops" => ops.as_str(),
            _ => "{}",
        };
        let hidden = ask(&server, method, &real, body, eve);
        let absent = ask(&server, method, &ghost, body, eve);
        assert_eq!(hidden.status, 404, "{what}: {}", text(&hidden));
        assert_eq!(hidden.status, absent.status, "{what}");
        assert_eq!(text(&hidden), text(&absent), "{what}: the bodies differ");
        assert_eq!(without_date(&hidden), without_date(&absent), "{what}: the headers differ");
    }
}

#[test]
fn the_id_of_a_merged_asset_is_guarded_like_the_asset_it_was_merged_into() {
    let cli = family_and_trips();
    // A one-file picture that decodes, and the lone video.
    let root = cli.data().join("meta/family/assets");
    let sidecars: Vec<Value> = cli
        .files("meta/family/assets")
        .iter()
        .map(|rel| serde_json::from_slice(&std::fs::read(root.join(rel)).unwrap()).unwrap())
        .collect();
    let only = |v: &Value, wanted: &dyn Fn(&Value) -> bool| {
        let blobs = v["blobs"].as_array().map(Vec::as_slice).unwrap_or_default();
        blobs.len() == 1 && wanted(&blobs[0])
    };
    let kept = sidecars
        .iter()
        .find(|v| {
            only(v, &|b| {
                b["original_name"].as_str().is_some_and(|n| n.ends_with("upright.jpg"))
            })
        })
        .unwrap()["asset_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let absorbed = sidecars
        .iter()
        .find(|v| only(v, &|b| b["mime"] == "video/quicktime"))
        .unwrap()["asset_id"]
        .as_str()
        .unwrap()
        .to_owned();
    cli.run(&["merge", &kept, &absorbed, "--library", "family", "--apply"]).ok();

    let server = Server::start(&cli);
    let people = people(&server);
    for path in [format!("/o/{absorbed}"), format!("/t/{absorbed}/256")] {
        let dan = ask(&server, "GET", &path, "", &people.dan.cookie);
        assert_eq!(dan.status, 404, "{path} as dan: {}", text(&dan));
        let ghost = path.replace(&absorbed, GHOST);
        let unknown = ask(&server, "GET", &ghost, "", &people.dan.cookie);
        assert_eq!(
            text(&dan),
            text(&unknown),
            "{path}: dan can tell it from an id that is nobody's"
        );
        let ben = ask(&server, "GET", &path, "", &people.ben.cookie);
        let direct = ask(&server, "GET", &path.replace(&absorbed, &kept), "", &people.ben.cookie);
        assert_eq!(ben.status, 200, "{path} as ben");
        assert_eq!(ben.status, direct.status, "{path}");
        assert_eq!(ben.body, direct.body, "{path}: the merged id gives what the kept asset gives");
    }
}

#[test]
fn the_list_of_libraries_names_only_what_was_granted() {
    let cli = family_and_trips();
    let server = Server::start(&cli);
    let people = people(&server);
    assert!(slugs(&server, &people.eve.cookie).is_empty());
    assert_eq!(slugs(&server, &people.ben.cookie), ["family"]);
    assert_eq!(slugs(&server, &people.dan.cookie), ["trips"]);
    assert_eq!(slugs(&server, &people.anna.cookie), ["family", "trips"]);
}

#[test]
fn nothing_is_decoded_or_cached_for_someone_who_may_not_see_it() {
    let cli = family_and_trips();
    let server = Server::start(&cli);
    let people = people(&server);
    let asset = a_picture(&server, &people.ben.cookie, "family");
    let path = format!("/t/{asset}/256");
    assert_eq!(ask(&server, "GET", &path, "", &people.eve.cookie).status, 404);
    assert_eq!(ask(&server, "GET", &path, "", "").status, 401);
    assert_eq!(
        cli.files("derived"),
        Vec::<String>::new(),
        "something was made for someone who may not see it"
    );
    // The control: the same request from someone who may see it makes a file.
    let allowed = ask(&server, "GET", &path, "", &people.ben.cookie);
    assert_eq!(allowed.status, 200, "{}", text(&allowed));
    assert!(
        !cli.files("derived").is_empty(),
        "the control made no file: the check above shows nothing"
    );
}

#[test]
fn a_request_naming_two_libraries_shows_only_what_is_granted() {
    let cli = family_and_trips();
    let server = Server::start(&cli);
    let people = people(&server);
    let family = asset_ids(&server, &people.anna.cookie, "family");
    assert!(family.len() > 3);
    for path in [
        "/api/v1/libraries/trips/timeline?library=family",
        "/api/v1/libraries/family/timeline?library=trips",
    ] {
        let reply = ask(&server, "GET", path, "", &people.dan.cookie);
        assert!(reply.status < 500, "{path}: {}", reply.status);
        let said = text(&reply);
        for id in &family {
            assert!(!said.contains(id.as_str()), "{path} as dan shows {id}: {said}");
        }
    }
}

#[test]
fn a_reader_changes_nothing() {
    let cli = family_and_trips();
    let server = Server::start(&cli);
    let people = people(&server);
    let asset = a_picture(&server, &people.ben.cookie, "family");
    let before = contents(&cli, "meta/family");
    let ops = "/api/v1/libraries/family/ops";
    let attempts = [
        (ops, favorite(&asset)),
        (ops, op("tag.add", json!({ "assets": [asset], "tag": "holiday" }))),
        (ops, op("asset.trash", json!({ "assets": [asset] }))),
        (
            "/api/libraries/family/time-zone",
            json!({ "zone": "Europe/Berlin", "apply": true }).to_string(),
        ),
    ];
    for (path, body) in attempts {
        let reply = ask(&server, "POST", path, &body, &people.ben.cookie);
        assert_eq!(reply.status, 403, "{path} {body}: {}", text(&reply));
    }
    assert_eq!(contents(&cli, "meta/family"), before);
}

#[test]
fn a_writers_operation_names_the_writer() {
    let cli = family_and_trips();
    let server = Server::start(&cli);
    let people = people(&server);
    let asset = a_picture(&server, &people.cleo.cookie, "family");
    let body = favorite(&asset);
    let reply = ask(&server, "POST", "/api/v1/libraries/family/ops", &body, &people.cleo.cookie);
    assert_eq!(reply.status, 200, "{}", text(&reply));
    let line = journal_line(&cli, &op_id_of(&body));
    assert!(line.contains(&format!("\"actor\":\"user:{}\"", people.cleo.id)), "{line}");
}

#[test]
fn a_purge_is_refused_for_an_administrator_too() {
    let cli = family_and_trips();
    let server = Server::start(&cli);
    let people = people(&server);
    let asset = a_picture(&server, &people.anna.cookie, "family");
    let sidecar = contents(&cli, "meta/family/assets")
        .into_iter()
        .map(|(_, bytes)| serde_json::from_slice::<Value>(&bytes).unwrap())
        .find(|v| v["asset_id"] == asset.as_str())
        .unwrap();
    let hashes: Vec<&str> = sidecar["blobs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| b["content_hash"].as_str().unwrap())
        .collect();
    let trash = ask(
        &server,
        "POST",
        "/api/v1/libraries/family/ops",
        &op("asset.trash", json!({ "assets": [asset] })),
        &people.anna.cookie,
    );
    assert_eq!(trash.status, 200, "{}", text(&trash));
    let journal = contents(&cli, "meta/family/journal");
    let originals = cli.files("originals");
    let body = op("asset.purge", json!({ "asset": asset, "content_hashes": hashes }));
    let reply = ask(&server, "POST", "/api/v1/libraries/family/ops", &body, &people.anna.cookie);
    assert_eq!(reply.status, 400, "{}", text(&reply));
    assert_eq!(
        reply.json()["error"],
        "asset.purge is not accepted here; purge from the command line"
    );
    assert_eq!(contents(&cli, "meta/family/journal"), journal);
    assert_eq!(cli.files("originals"), originals);
}

// ---- Sessions -------------------------------------------------------------------------------

#[test]
fn a_disabled_account_cannot_log_in_and_gets_the_answer_of_a_wrong_password() {
    let cli = family_and_trips();
    let server = Server::start(&cli);
    let people = people(&server);
    let disabled = server.post(
        &format!("/api/accounts/{}", people.ben.id),
        "{\"disabled\":true}",
        &with(&people.anna.cookie),
    );
    assert_eq!(disabled.status, 200, "{}", text(&disabled));
    let right = attempt(&server, "ben", BEN);
    let wrong = attempt(&server, "ben", "not his password");
    let unknown = attempt(&server, "nobody", "not his password");
    is_wrong_login(&right, "the right password of a disabled account");
    is_wrong_login(&wrong, "a wrong password");
    is_wrong_login(&unknown, "an unknown login");
    assert_eq!(right.body, wrong.body);
    assert_eq!(without_date(&right), without_date(&wrong));
    assert_eq!(without_date(&unknown), without_date(&wrong));
}

#[test]
fn a_session_ends_on_logout_on_disable_on_reset_and_on_restart() {
    let cli = family_and_trips();
    let server = Server::start(&cli);
    let people = people(&server);
    // A second session of the administrator changes the administrator's own password: the first one ends.
    let anna = server.login("anna", ANNA);
    let changed = server.post(
        "/api/account/password",
        &json!({ "current": ANNA, "new": "anna's new password" }).to_string(),
        &with(&anna),
    );
    assert_eq!(changed.status, 204, "{}", text(&changed));
    assert_eq!(ask(&server, "GET", "/api/v1/libraries", "", &people.anna.cookie).status, 401);
    assert_eq!(ask(&server, "GET", "/api/v1/libraries", "", &anna).status, 200);

    for who in [&people.ben, &people.cleo, &people.dan, &people.eve] {
        assert_eq!(
            ask(&server, "GET", "/api/v1/libraries", "", &who.cookie).status,
            200,
            "{}",
            who.login
        );
    }
    // Logout.
    let out = ask(&server, "DELETE", "/api/v1/session", "{}", &people.ben.cookie);
    assert_eq!(out.status, 204, "{}", text(&out));
    // Disabled.
    let disabled = server.post(
        &format!("/api/accounts/{}", people.cleo.id),
        "{\"disabled\":true}",
        &with(&anna),
    );
    assert_eq!(disabled.status, 200);
    // Reset by the administrator.
    let reset = server.post(
        &format!("/api/accounts/{}", people.dan.id),
        &json!({ "password": "dan's reset password" }).to_string(),
        &with(&anna),
    );
    assert_eq!(reset.status, 200, "{}", text(&reset));
    for (how, who) in [("logout", &people.ben), ("disable", &people.cleo), ("reset", &people.dan)] {
        assert_eq!(ask(&server, "GET", "/api/v1/libraries", "", &who.cookie).status, 401, "{how}");
    }
    // Restart: the token of eve, under the new server's cookie name.
    assert_eq!(ask(&server, "GET", "/api/v1/libraries", "", &people.eve.cookie).status, 200);
    let token = token_of(&people.eve.cookie).to_owned();
    drop(server);
    let server = Server::start(&cli);
    let cookie = format!("fotela_session_{}={token}", port(&server));
    assert_eq!(ask(&server, "GET", "/api/v1/libraries", "", &cookie).status, 401, "restart");
}

#[test]
fn a_token_made_up_by_the_client_is_never_a_session() {
    let cli = family_and_trips();
    let server = Server::start(&cli);
    let people = people(&server);
    let name = format!("fotela_session_{}", port(&server));
    let zeros = format!("{name}={}", "0".repeat(64));
    let cleo = token_of(&people.cleo.cookie);
    let last = cleo.chars().last().unwrap();
    let flipped = format!("{name}={}{}", &cleo[..cleo.len() - 1], if last == '0' { '1' } else { '0' });
    for (what, cookie) in [("zeros", zeros), ("one character changed", flipped)] {
        assert_eq!(ask(&server, "GET", "/api/v1/libraries", "", &cookie).status, 401, "{what}");
        assert_eq!(
            ask(&server, "GET", "/api/v1/libraries/family/timeline", "", &cookie).status,
            401,
            "{what}"
        );
    }
    assert_eq!(ask(&server, "GET", "/api/v1/libraries", "", &people.cleo.cookie).status, 200);
    let old = token_of(&people.ben.cookie).to_owned();
    drop(server);
    let server = Server::start(&cli);
    let cookie = format!("fotela_session_{}={old}", port(&server));
    assert_eq!(
        ask(&server, "GET", "/api/v1/libraries", "", &cookie).status,
        401,
        "a token from before a restart"
    );
}

// ---- Nothing secret is kept or said ---------------------------------------------------------

#[test]
fn no_password_and_no_token_is_in_the_data_directory_or_the_servers_output() {
    let cli = family_and_trips();
    let (server, captured) = Server::start_captured(&cli, &[], &[]);
    let mut people = people(&server);
    let mut secrets: Vec<String> = vec![ANNA.into(), BEN.into(), CLEO.into(), DAN.into(), EVE.into()];
    for who in people.everyone() {
        if !who.cookie.is_empty() {
            secrets.push(token_of(&who.cookie).to_owned());
        }
    }
    // A wrong password nobody has.
    let distinctive = "wrong-QX7-distinctive-guess";
    secrets.push(distinctive.into());
    is_wrong_login(&attempt(&server, "ben", distinctive), "the wrong password");
    // Ben changes his; the administrator resets cleo's; ben logs out.
    let new = "ben's brand new password";
    secrets.push(new.into());
    let changed = server.post(
        "/api/account/password",
        &json!({ "current": BEN, "new": new }).to_string(),
        &with(&people.ben.cookie),
    );
    assert_eq!(changed.status, 204, "{}", text(&changed));
    let reset = "cleo's reset password";
    secrets.push(reset.into());
    let done = server.post(
        &format!("/api/accounts/{}", people.cleo.id),
        &json!({ "password": reset }).to_string(),
        &with(&people.anna.cookie),
    );
    assert_eq!(done.status, 200, "{}", text(&done));
    let again = server.login("ben", new);
    secrets.push(token_of(&again).to_owned());
    assert_eq!(ask(&server, "DELETE", "/api/v1/session", "{}", &again).status, 204);
    people.ben.cookie.clear();

    drop(server);
    let output = captured.finish();
    for secret in &secrets {
        assert!(!contains(&output, secret.as_bytes()), "the server's output holds {secret:?}");
    }
    for rel in cli.files("") {
        let bytes = std::fs::read(cli.data().join(&rel)).unwrap();
        for secret in &secrets {
            assert!(!contains(&bytes, secret.as_bytes()), "{rel} holds {secret:?}");
        }
    }
    assert!(contains(&accounts_file(&cli), b"$argon2id$"));
}

#[test]
fn no_answer_to_anyone_contains_a_hash() {
    let cli = family_and_trips();
    let server = Server::start(&cli);
    let people = people(&server);
    let mut replies: Vec<(String, Reply)> = walk(&cli, &server, &people)
        .into_iter()
        .map(|s| (format!("{} as {}", s.route, s.who), s.reply))
        .collect();
    for who in people.everyone() {
        replies.push((
            format!("accounts as {}", who.login),
            ask(&server, "GET", "/api/accounts", "", &who.cookie),
        ));
    }
    assert!(replies.len() > 100);
    for (what, reply) in &replies {
        assert!(!reply_holds(reply, "$argon2"), "{what} carries a hash: {}", text(reply));
    }
}

// ---- Truth files ----------------------------------------------------------------------------

#[test]
fn accounts_and_grants_survive_deleting_the_index() {
    let cli = family_and_trips();
    {
        let server = Server::start(&cli);
        people(&server);
    }
    std::fs::remove_dir_all(cli.data().join("db")).unwrap();
    let server = Server::start(&cli);
    let cookie = server.login("ben", BEN);
    assert_eq!(slugs(&server, &cookie), ["family"]);
    let dan = server.login("dan", DAN);
    assert_eq!(slugs(&server, &dan), ["trips"]);
}

#[test]
fn rebuild_leaves_the_account_document_byte_for_byte() {
    let cli = family_and_trips();
    {
        let server = Server::start(&cli);
        people(&server);
    }
    let before = accounts_file(&cli);
    cli.run(&["rebuild"]).ok();
    assert_eq!(accounts_file(&cli), before);
}

#[test]
fn a_truncated_account_document_is_reported_by_verify_and_stops_the_server() {
    let cli = family_and_trips();
    create_account(&cli, "anna", ANNA, true);
    let path = cli.data().join("meta/system/accounts.json");
    let whole = std::fs::read(&path).unwrap();
    std::fs::write(&path, &whole[..whole.len() / 2]).unwrap();

    let verify = cli.run(&["verify", "--json"]);
    assert_eq!(verify.code, 1, "{}{}", verify.stdout, verify.stderr);
    let report = verify.json();
    let errors = report["errors"]
        .as_array()
        .unwrap_or_else(|| panic!("no errors list: {report}"));
    assert!(errors.iter().any(|e| e["kind"] == "accounts-unreadable"), "{report}");

    let serve = cli.run(&["serve", "--port", "0"]);
    assert_eq!(serve.code, 1, "{}{}", serve.stdout, serve.stderr);
    assert!(!serve.stdout.contains("serving at"), "{}", serve.stdout);
}

// ---- Guessing -------------------------------------------------------------------------------

fn guessed() -> (Cli, Server) {
    let cli = Cli::new();
    create_account(&cli, "anna", ANNA, true);
    create_account(&cli, "ben", BEN, false);
    let (server, _) = Server::start_plain_args(&cli, &[], &[("FOTELA_DEBUG_TUNING", OsStr::new(GUESSING))]);
    (cli, server)
}

#[test]
fn after_the_lock_out_number_of_wrong_passwords_the_right_one_is_refused_until_the_period_ends() {
    let (_cli, server) = guessed();
    for n in 1..=6 {
        // Longer than any delay under this tuning, so that every attempt is checked and counts.
        std::thread::sleep(Duration::from_millis(250));
        is_wrong_login(&attempt(&server, "ben", "wrong password"), &format!("failure {n}"));
    }
    is_told_to_wait(&attempt(&server, "ben", BEN), "the right password, locked");
    std::thread::sleep(Duration::from_millis(2200));
    let reply = attempt(&server, "ben", BEN);
    assert_eq!(reply.status, 200, "{}", text(&reply));
}

#[test]
fn guessing_one_persons_password_does_not_lock_another_person_out() {
    let (_cli, server) = guessed();
    for n in 1..=6 {
        std::thread::sleep(Duration::from_millis(250));
        is_wrong_login(&attempt(&server, "ben", "wrong password"), &format!("failure {n}"));
    }
    is_told_to_wait(&attempt(&server, "ben", BEN), "ben, locked");
    let reply = attempt(&server, "anna", ANNA);
    assert_eq!(reply.status, 200, "anna: {}", text(&reply));
}

// ---- Without accounts, and without login ----------------------------------------------------

#[test]
fn with_no_login_everything_answers_without_a_session_and_a_session_still_counts() {
    let cli = family_and_trips();
    let mut team = {
        let server = Server::start(&cli);
        people(&server)
    };
    let server = Server::start_args(&cli, &["--no-login"]);
    team.logged_in_again(&server);
    let seen = walk(&cli, &server, &team);
    follows_the_table(&seen, true);

    // Nobody is the administrator, and what they record is the web's.
    let asset = a_picture(&server, "", "family");
    let body = favorite(&asset);
    let reply = ask(&server, "POST", "/api/v1/libraries/family/ops", &body, "");
    assert_eq!(reply.status, 200, "{}", text(&reply));
    assert!(journal_line(&cli, &op_id_of(&body)).contains("\"actor\":\"web\""));
    // A session still counts: ben is a reader.
    let refused = ask(
        &server,
        "POST",
        "/api/v1/libraries/family/ops",
        &favorite(&asset),
        &team.ben.cookie,
    );
    assert_eq!(refused.status, 403, "{}", text(&refused));
}

#[test]
fn without_any_account_everything_answers_and_operations_name_the_web() {
    let cli = family_and_trips();
    let server = Server::start(&cli);
    assert_eq!(server.get("/api/v1/session").json()["setup"], true);
    let asset = a_picture(&server, "", "family");
    assert_eq!(server.get(&format!("/t/{asset}/256")).status, 200);
    let body = favorite(&asset);
    assert_eq!(ask(&server, "POST", "/api/v1/libraries/family/ops", &body, "").status, 200);
    assert!(journal_line(&cli, &op_id_of(&body)).contains("\"actor\":\"web\""));

    // The first administrator, once.
    let cookie = server.setup("anna", "Anna", ANNA);
    assert_eq!(server.get("/api/v1/libraries").status, 401);
    let again = server.post(
        "/api/setup",
        &json!({ "login": "bert", "name": "Bert", "password": ANNA }).to_string(),
        &[],
    );
    assert_eq!(again.status, 409, "{}", text(&again));
    let listed = server.request("/api/accounts", &with(&cookie)).json();
    assert_eq!(listed["accounts"].as_array().unwrap().len(), 1, "{listed}");
}

#[test]
fn the_last_administrator_cannot_be_disabled_or_made_a_member() {
    let cli = family_and_trips();
    let server = Server::start(&cli);
    let people = people(&server);
    let before = accounts_file(&cli);
    for body in [json!({ "disabled": true }), json!({ "role": "member" })] {
        let reply = server.post(
            &format!("/api/accounts/{}", people.anna.id),
            &body.to_string(),
            &with(&people.anna.cookie),
        );
        assert_eq!(reply.status, 409, "{body}: {}", text(&reply));
        assert_eq!(accounts_file(&cli), before, "{body}");
    }
}

/// The walk above shows that the server follows its table; this pins the table
/// itself, so that what a route needs cannot be loosened without changing a line here.
#[test]
fn what_each_route_needs_is_exactly_this() {
    let cli = Cli::new();
    let routes = cli.run(&["debug", "routes"]).ok().json();
    let mut listed: Vec<String> = routes
        .as_array()
        .unwrap()
        .iter()
        .map(|r| {
            format!(
                "{} {} {} from {} body {}",
                r["method"].as_str().unwrap(),
                r["path"].as_str().unwrap(),
                r["needs"].as_str().unwrap(),
                r["from"].as_str().unwrap(),
                r["body"].as_str().unwrap()
            )
        })
        .collect();
    listed.sort();
    let mut expected = vec![
        "GET / nothing from page body empty",
        "GET /welcome nothing from page body empty",
        "GET /login nothing from page body empty",
        "GET /more nothing from page body empty",
        "GET /photos/{slug} nothing from page body empty",
        "GET /photos/{slug}/{asset_id} nothing from page body empty",
        "GET /favorites/{slug} nothing from page body empty",
        "GET /favorites/{slug}/{asset_id} nothing from page body empty",
        "GET /tags/{slug} nothing from page body empty",
        "GET /tag/{slug} nothing from page body empty",
        "GET /tag/{slug}/{asset_id} nothing from page body empty",
        "GET /albums/{slug} nothing from page body empty",
        "GET /albums/{slug}/{album_id} nothing from page body empty",
        "GET /albums/{slug}/{album_id}/{asset_id} nothing from page body empty",
        "GET /people/{slug} nothing from page body empty",
        "GET /people/{slug}/{person_id} nothing from page body empty",
        "GET /people/{slug}/{person_id}/{asset_id} nothing from page body empty",
        "GET /faces/{slug} nothing from page body empty",
        "GET /no-date/{slug} nothing from page body empty",
        "GET /no-date/{slug}/{asset_id} nothing from page body empty",
        "GET /trash/{slug} nothing from page body empty",
        "GET /trash/{slug}/{asset_id} nothing from page body empty",
        "GET /settings/{section} nothing from page body empty",
        "GET /shared nothing from page body empty",
        "GET /shared/{album_id} nothing from page body empty",
        "GET /shared/{album_id}/{asset_id} nothing from page body empty",
        "GET /assets/{file} nothing from page body empty",
        "GET /favicon.ico nothing from page body empty",
        "GET /api/v1/session nothing from page body empty",
        "GET /api/v1/server administrator from page body empty",
        "POST /api/v1/session nothing from page body json",
        "POST /api/setup nothing from page body json",
        "DELETE /api/v1/session session from page body json",
        "POST /api/account/password session from page body json",
        "GET /api/v1/libraries session from page body empty",
        "GET /api/time-zones session from page body empty",
        "GET /t/{asset_id}/{edge} reader or shown from page body empty",
        "GET /t/{asset_id}/face reader from page body empty",
        "GET /o/{asset_id} reader or shown from page body empty",
        "GET /api/v1/assets/{asset_id}/jpeg reader or shown from page body empty",
        "GET /api/libraries/{slug}/time-zone reader from page body empty",
        "POST /api/libraries/{slug}/time-zone writer from page body json",
        "POST /api/v1/libraries/{slug}/ops writer from page body json",
        "POST /api/v1/libraries/{slug}/batch writer from page body json",
        "GET /api/watch administrator from page body empty",
        "GET /api/backup administrator from page body empty",
        "POST /api/backup/start administrator from page body json",
        "POST /api/backup/folder administrator from page body json",
        "GET /api/admin/server administrator from page body empty",
        "GET /api/admin/jobs administrator from page body empty",
        "POST /api/admin/watch administrator from page body json",
        "POST /api/admin/watch/change administrator from page body json",
        "POST /api/admin/watch/remove administrator from page body json",
        "POST /api/admin/libraries administrator from page body json",
        "POST /api/admin/libraries/{slug}/scan administrator from page body json",
        "POST /api/admin/libraries/{slug}/faces administrator from page body json",
        "GET /api/admin/folders administrator from page body empty",
        "POST /api/admin/folder-dialog administrator from this computer body json",
        "POST /api/admin/verify administrator from page body json",
        "POST /api/admin/listen administrator from page body json",
        "POST /api/admin/listen/confirm administrator from page body json",
        "GET /api/admin/trash administrator from page body empty",
        "POST /api/admin/trash/empty administrator from page body json",
        "GET /api/accounts administrator from page body empty",
        "POST /api/accounts administrator from page body json",
        "POST /api/accounts/{account_id} administrator from page body json",
        "POST /api/v1/devices nothing from page or device body json",
        "GET /api/v1/devices session from page body empty",
        "DELETE /api/v1/devices/{device_id} session from page body json",
        "OPTIONS /api/v1/libraries/{slug}/uploads nothing from page or device body empty",
        "POST /api/v1/libraries/{slug}/uploads writer from page body file",
        "POST /api/v1/libraries/{slug}/has writer from page body json",
        "GET /api/v1/uploads/{id} writer from page body empty",
        "PATCH /api/v1/uploads/{id} writer from page body file",
        "DELETE /api/v1/uploads/{id} writer from page body empty",
        "GET /api/v1 nothing from page body empty",
        "GET /api/v1/libraries/{slug}/timeline reader from page body empty",
        "GET /api/v1/libraries/{slug}/months reader from page body empty",
        "GET /api/v1/libraries/{slug}/months/{month} reader from page body empty",
        "GET /api/v1/libraries/{slug}/trash reader from page body empty",
        "GET /api/v1/libraries/{slug}/assets reader from page body empty",
        "GET /api/v1/libraries/{slug}/assets/ids reader from page body empty",
        "GET /api/v1/libraries/{slug}/albums reader from page body empty",
        "GET /api/v1/libraries/{slug}/tags reader from page body empty",
        "GET /api/v1/libraries/{slug}/faces reader from page body empty",
        "GET /api/v1/libraries/{slug}/faces/queue reader from page body empty",
        "GET /api/v1/libraries/{slug}/people reader from page body empty",
        "GET /api/v1/assets/{asset_id} reader or shown from page body empty",
        "GET /api/v1/shared session from page body empty",
        "GET /api/v1/people session from page body empty",
        "GET /api/v1/albums/{album_id} reader or shown from page body empty",
        "GET /api/v1/albums/{album_id}/assets reader or shown from page body empty",
        "GET /api/v1/albums/{album_id}/archive reader or shown from page body empty",
        "GET /api/v1/libraries/{slug}/changes reader from page body empty",
    ];
    expected.sort();
    assert_eq!(listed, expected);
}

#[test]
fn routes_that_take_json_still_refuse_anything_else() {
    let cli = family_and_trips();
    let server = Server::start(&cli);
    let people = people(&server);
    let asset = a_picture(&server, &people.cleo.cookie, "family");
    let (token, _) = server.device_login("cleo", CLEO, "phone");
    let journal = contents(&cli, "meta/family/journal");
    let bearer = format!("Bearer {token}");
    for path in ["/api/v1/devices", "/api/v1/libraries/family/ops"] {
        let body = favorite(&asset);
        let reply = server.bare(
            "POST",
            path,
            &[
                ("Authorization", bearer.as_str()),
                ("Content-Type", "application/octet-stream"),
            ],
            Some(&body),
        );
        assert_eq!(reply.status, 415, "{path}: {}", text(&reply));
    }
    assert_eq!(contents(&cli, "meta/family/journal"), journal);
}

#[test]
fn no_answer_carries_a_cross_origin_permission() {
    let cli = family_and_trips();
    let server = Server::start(&cli);
    let people = people(&server);
    let cookie = people.anna.cookie.as_str();
    let evil = ("Origin", "https://evil.example");
    let replies = [
        server.change("OPTIONS", "/api/v1/libraries", "", &[("Cookie", cookie), evil]),
        server.request("/api/v1/libraries", &[("Cookie", cookie), evil]),
    ];
    for reply in replies {
        let names: Vec<&str> = reply.headers.iter().map(|(n, _)| n.as_str()).collect();
        assert!(
            names.iter().all(|n| !n.starts_with("access-control-")),
            "{} {names:?}",
            reply.status
        );
    }
}

/// The way back in that the documentation promises: nobody knows the
/// administrator's password any more.
#[test]
fn a_lost_administrator_password_is_reset_under_no_login_and_holds_after_a_restart() {
    let cli = Cli::new();
    create_account(&cli, "anna", "the forgotten one", true);
    let listed = cli.run(&["account", "list", "--json"]).ok().json();
    let id = listed["accounts"][0]["account_id"].as_str().unwrap().to_owned();
    {
        let server = Server::start_args(&cli, &["--no-login"]);
        let body = json!({ "password": "a new one to keep" }).to_string();
        let reply = server.post(&format!("/api/accounts/{id}"), &body, &[]);
        assert_eq!(reply.status, 200, "{}", text(&reply));
        assert!(!reply_holds(&reply, "$argon2"), "the answer carries a hash");
    }
    // Without the flag everyone logs in again, with the new password only.
    let server = Server::start(&cli);
    assert_eq!(server.get("/api/v1/libraries").status, 401);
    is_wrong_login(&attempt(&server, "anna", "the forgotten one"), "the old password");
    let cookie = server.login("anna", "a new one to keep");
    assert_eq!(ask(&server, "GET", "/api/accounts", "", &cookie).status, 200);
}

// ---- A device token is its person -----------------------------------------------------------

/// A request carrying the device token `token` and nothing else: no `Origin`, no custom header, no cookie.
fn by_token(server: &Server, method: &str, path: &str, body: &str, token: &str) -> Reply {
    let authorization = format!("Bearer {token}");
    let headers = [("Authorization", authorization.as_str())];
    if method == "GET" {
        server.bare(method, path, &headers, None)
    } else {
        server.bare(method, path, &headers, Some(body))
    }
}

/// What a request body for `method pattern` is: the same as `walk` sends, with a fresh operation id each time.
fn body_for(method: &str, pattern: &str, asset: &str) -> String {
    match (method, pattern) {
        ("POST", "/api/v1/libraries/{slug}/ops" | "/api/v1/libraries/{slug}/batch") => favorite(asset),
        ("POST", "/api/libraries/{slug}/time-zone") => json!({ "zone": "Europe/Berlin" }).to_string(),
        _ => "{}".to_owned(),
    }
}

/// Every route `debug routes` prints as `(method, pattern, path)`, its placeholders filled in as `walk` fills them.
fn route_paths(cli: &Cli, asset: &str, account_id: &str) -> Vec<(String, String, String)> {
    let routes = cli.run(&["debug", "routes"]).ok().json();
    routes
        .as_array()
        .unwrap()
        .iter()
        .map(|route| {
            let method = route["method"].as_str().unwrap().to_owned();
            let pattern = route["path"].as_str().unwrap().to_owned();
            let path = pattern
                .replace("{slug}", "family")
                .replace("{month}", "2020-01")
                .replace("{asset_id}", asset)
                .replace("{album_id}", WALK_ALBUM)
                .replace("{person_id}", GHOST)
                .replace("{edge}", "256")
                .replace("{account_id}", account_id)
                .replace("{device_id}", GHOST)
                .replace("{id}", NO_UPLOAD)
                .replace("{section}", "account")
                .replace("{file}", "no-such-file.js");
            let path = match pattern.as_str() {
                "/api/v1/libraries/{slug}/assets" | "/api/v1/libraries/{slug}/assets/ids" => format!("{path}?favorite=1"),
                _ => path,
            };
            assert!(!path.contains('{'), "{method} {pattern}: a placeholder is left");
            (method, pattern, path)
        })
        .collect()
}

/// The body of an answer as JSON when it is, without the time a device was last used (asking
/// with the token is what sets it) and without the operation id and sequence number of a recorded
/// operation (each of the two requests records its own): the two ways of asking differ by those alone.
fn comparable(reply: &Reply) -> Value {
    fn drop_last_used(value: &mut Value) {
        match value {
            Value::Object(map) => {
                for key in ["last_used", "op_id", "seq"] {
                    map.remove(key);
                }
                map.values_mut().for_each(drop_last_used);
            }
            Value::Array(items) => items.iter_mut().for_each(drop_last_used),
            _ => {}
        }
    }
    match serde_json::from_slice::<Value>(&reply.body) {
        Ok(mut value) => {
            drop_last_used(&mut value);
            value
        }
        Err(_) => Value::String(format!("{} bytes of {:x}", reply.body.len(), fingerprint(&reply.body))),
    }
}

/// A cheap fingerprint of bytes that are not JSON (a thumbnail, an original).
fn fingerprint(bytes: &[u8]) -> u64 {
    bytes
        .iter()
        .fold(0xcbf29ce484222325u64, |h, b| (h ^ u64::from(*b)).wrapping_mul(0x100000001b3))
}

#[test]
fn every_route_answers_a_device_token_as_it_answers_that_persons_session() {
    let cli = family_and_trips();
    let server = Server::start(&cli);
    let people = people(&server);
    let asset = a_picture(&server, &people.anna.cookie, "family");
    let routes = route_paths(&cli, &asset, &people.ben.id);
    assert!(routes.len() >= 20, "{} routes", routes.len());
    let mut compared = 0;
    let mut skipped = 0;
    for who in [&people.eve, &people.ben, &people.cleo, &people.dan, &people.anna] {
        let (token, _) = server.device_login(who.login, who.password, "the walk");
        skipped = 0;
        for (method, pattern, path) in &routes {
            // These two are asserted on their own below and in the password test.
            if (method == "DELETE" && pattern == "/api/v1/session") || (method == "POST" && pattern == "/api/account/password") {
                skipped += 1;
                continue;
            }
            let what = format!("{method} {pattern} as {}", who.login);
            let by_cookie = ask(&server, method, path, &body_for(method, pattern, &asset), &who.cookie);
            let by_device = by_token(&server, method, path, &body_for(method, pattern, &asset), &token);
            assert_eq!(by_cookie.status, by_device.status, "{what}: status");
            assert_eq!(comparable(&by_cookie), comparable(&by_device), "{what}: body");
            compared += 1;
        }
    }
    assert_eq!(skipped, 2);
    assert_eq!(compared, (routes.len() - skipped) * 5);

    // Logging out with a token ends no token: there is no session to end.
    for who in [&people.eve, &people.ben, &people.cleo, &people.dan, &people.anna] {
        let (token, _) = server.device_login(who.login, who.password, "the logout");
        let out = by_token(&server, "DELETE", "/api/v1/session", "{}", &token);
        assert_eq!(out.status, 204, "logging out as {}: {}", who.login, text(&out));
        assert_eq!(
            by_token(&server, "GET", "/api/v1/libraries", "", &token).status,
            200,
            "the token of {} after logging out",
            who.login
        );
        assert_eq!(
            ask(&server, "GET", "/api/v1/libraries", "", &who.cookie).status,
            200,
            "the session of {} after a token logged out",
            who.login
        );
    }
}

#[test]
fn a_library_that_is_not_granted_looks_the_same_to_a_token_as_one_that_does_not_exist() {
    let cli = family_and_trips();
    let server = Server::start(&cli);
    let people = people(&server);
    let asset = a_picture(&server, &people.anna.cookie, "family");
    let (token, _) = server.device_login("eve", EVE, "phone");
    let cases: [(&str, &str, String, String); 4] = [
        (
            "timeline",
            "GET",
            "/api/v1/libraries/family/timeline".into(),
            "/api/v1/libraries/nosuch/timeline".into(),
        ),
        ("thumbnail", "GET", format!("/t/{asset}/256"), format!("/t/{GHOST}/256")),
        ("original", "GET", format!("/o/{asset}"), format!("/o/{GHOST}")),
        (
            "write route",
            "POST",
            "/api/v1/libraries/family/ops".into(),
            "/api/v1/libraries/nosuch/ops".into(),
        ),
    ];
    for (what, method, real, ghost) in cases {
        let body = if method == "POST" { favorite(&asset) } else { "{}".to_owned() };
        let hidden = by_token(&server, method, &real, &body, &token);
        let absent = by_token(&server, method, &ghost, &body, &token);
        assert_eq!(hidden.status, 404, "{what}: {}", text(&hidden));
        assert_eq!(hidden.status, absent.status, "{what}");
        assert_eq!(text(&hidden), text(&absent), "{what}: the bodies differ");
        assert_eq!(without_date(&hidden), without_date(&absent), "{what}: the headers differ");
    }
}

#[test]
fn a_writers_token_records_the_writer_as_the_actor() {
    let cli = family_and_trips();
    let server = Server::start(&cli);
    let people = people(&server);
    let asset = a_picture(&server, &people.cleo.cookie, "family");
    let (token, _) = server.device_login("cleo", CLEO, "phone");
    let body = favorite(&asset);
    let reply = by_token(&server, "POST", "/api/v1/libraries/family/ops", &body, &token);
    assert_eq!(reply.status, 200, "{}", text(&reply));
    let line = journal_line(&cli, &op_id_of(&body));
    assert!(line.contains(&format!("\"actor\":\"user:{}\"", people.cleo.id)), "{line}");
}

#[test]
fn a_readers_token_changes_nothing() {
    let cli = family_and_trips();
    let server = Server::start(&cli);
    let people = people(&server);
    let asset = a_picture(&server, &people.ben.cookie, "family");
    let (token, _) = server.device_login("ben", BEN, "phone");
    let before = contents(&cli, "meta/family");
    let ops = "/api/v1/libraries/family/ops";
    let attempts = [
        (ops, favorite(&asset)),
        (ops, op("tag.add", json!({ "assets": [asset], "tag": "holiday" }))),
        (ops, op("asset.trash", json!({ "assets": [asset] }))),
        (
            "/api/libraries/family/time-zone",
            json!({ "zone": "Europe/Berlin", "apply": true }).to_string(),
        ),
    ];
    for (path, body) in attempts {
        let reply = by_token(&server, "POST", path, &body, &token);
        assert_eq!(reply.status, 403, "{path}: {}", text(&reply));
    }
    assert_eq!(contents(&cli, "meta/family"), before);
}

#[test]
fn a_purge_is_refused_for_an_administrators_token_too() {
    let cli = family_and_trips();
    let server = Server::start(&cli);
    let people = people(&server);
    let asset = a_picture(&server, &people.anna.cookie, "family");
    let (token, _) = server.device_login("anna", ANNA, "phone");
    let sidecar = contents(&cli, "meta/family/assets")
        .into_iter()
        .map(|(_, bytes)| serde_json::from_slice::<Value>(&bytes).unwrap())
        .find(|v| v["asset_id"] == asset.as_str())
        .unwrap();
    let hashes: Vec<&str> = sidecar["blobs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| b["content_hash"].as_str().unwrap())
        .collect();
    let ops = "/api/v1/libraries/family/ops";
    let trash = by_token(&server, "POST", ops, &op("asset.trash", json!({ "assets": [asset] })), &token);
    assert_eq!(trash.status, 200, "{}", text(&trash));
    let journal = contents(&cli, "meta/family/journal");
    let originals = cli.files("originals");
    let body = op("asset.purge", json!({ "asset": asset, "content_hashes": hashes }));
    let reply = by_token(&server, "POST", ops, &body, &token);
    assert_eq!(reply.status, 400, "{}", text(&reply));
    assert_eq!(
        reply.json()["error"],
        "asset.purge is not accepted here; purge from the command line"
    );
    assert_eq!(contents(&cli, "meta/family/journal"), journal);
    assert_eq!(cli.files("originals"), originals);
}

#[test]
fn a_token_and_a_cookie_together_are_refused_on_every_route() {
    let cli = family_and_trips();
    let server = Server::start(&cli);
    let people = people(&server);
    let asset = a_picture(&server, &people.anna.cookie, "family");
    let (token, _) = server.device_login("anna", ANNA, "phone");
    let authorization = format!("Bearer {token}");
    let headers = [
        ("Cookie", people.anna.cookie.as_str()),
        ("Authorization", authorization.as_str()),
    ];
    let routes = route_paths(&cli, &asset, &people.ben.id);
    let journals = (contents(&cli, "meta/family/journal"), contents(&cli, "meta/trips/journal"));
    let accounts = accounts_file(&cli);
    for (method, pattern, path) in &routes {
        let reply = if method == "GET" {
            server.bare(method, path, &headers, None)
        } else {
            server.bare(method, path, &headers, Some(&body_for(method, pattern, &asset)))
        };
        assert_eq!(reply.status, 400, "{method} {pattern}: {}", text(&reply));
    }
    assert_eq!(
        (contents(&cli, "meta/family/journal"), contents(&cli, "meta/trips/journal")),
        journals
    );
    assert_eq!(accounts_file(&cli), accounts);
}

#[test]
fn a_made_up_token_is_401_on_every_route() {
    let cli = family_and_trips();
    let (asset, routes) = {
        let server = Server::start(&cli);
        let people = people(&server);
        let asset = a_picture(&server, &people.anna.cookie, "family");
        let routes = route_paths(&cli, &asset, &people.ben.id);
        (asset, routes)
    };
    let made_up = format!("fd1_{}", "a".repeat(64));
    for (how, args) in [("with accounts", vec![]), ("with --no-login", vec!["--no-login"])] {
        let server = Server::start_args(&cli, &args);
        for (method, pattern, path) in &routes {
            let reply = by_token(&server, method, path, &body_for(method, pattern, &asset), &made_up);
            assert_eq!(reply.status, 401, "{method} {pattern} {how}: {}", text(&reply));
        }
    }
}

#[test]
fn changing_the_password_with_a_token_ends_that_token_and_the_other_devices() {
    let cli = family_and_trips();
    let server = Server::start(&cli);
    people(&server);
    let (one, _) = server.device_login("anna", ANNA, "phone");
    let (two, _) = server.device_login("anna", ANNA, "tablet");
    let (ben, _) = server.device_login("ben", BEN, "phone");
    let new = "anna's brand new password";
    let body = json!({ "current": ANNA, "new": new }).to_string();
    let changed = by_token(&server, "POST", "/api/account/password", &body, &one);
    assert_eq!(changed.status, 204, "{}", text(&changed));
    for (which, token) in [("the token that asked", &one), ("the other device", &two)] {
        assert_eq!(
            by_token(&server, "GET", "/api/v1/libraries", "", token).status,
            401,
            "{which}"
        );
    }
    assert_eq!(
        by_token(&server, "GET", "/api/v1/libraries", "", &ben).status,
        200,
        "another account"
    );
    assert_eq!(attempt(&server, "anna", ANNA).status, 401, "the old password");
    let (fresh, _) = server.device_login("anna", new, "phone");
    assert_eq!(
        by_token(&server, "GET", "/api/v1/libraries", "", &fresh).status,
        200,
        "the new one"
    );
}

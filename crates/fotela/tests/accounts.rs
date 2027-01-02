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
const FRAN: &str = "fran's long password";
const GUS: &str = "gus's long password";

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
    /// Owner of `family`, and a member.
    fran: Person,
    /// Reader of `family` only through a group.
    gus: Person,
    anna: Person,
}

impl People {
    /// In the order the table is read: nobody first, the administrator last.
    fn everyone(&self) -> [&Person; 8] {
        [
            &self.nobody,
            &self.eve,
            &self.ben,
            &self.cleo,
            &self.dan,
            &self.fran,
            &self.gus,
            &self.anna,
        ]
    }
    fn logged_in_again(&mut self, server: &Server) {
        for person in [
            &mut self.eve,
            &mut self.ben,
            &mut self.cleo,
            &mut self.dan,
            &mut self.fran,
            &mut self.gus,
            &mut self.anna,
        ] {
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
/// `dan` (owner on `trips` only), `eve` (no grant), `fran` (owner on `family`) and `gus` (reader on
/// `family` only through the group `kin`); every one of them logged in.
fn people(server: &Server) -> People {
    let anna = server.setup("anna", "Anna", ANNA);
    let listed = server.request("/api/v1/accounts", &with(&anna)).json();
    let anna_id = listed["accounts"][0]["account_id"].as_str().unwrap().to_owned();
    let make = |login: &'static str, password: &'static str, grants: Value| -> Person {
        let body = json!({ "login": login, "name": login, "role": "member", "password": password });
        let created = server.post("/api/v1/accounts", &body.to_string(), &with(&anna));
        assert_eq!(created.status, 201, "creating {login}: {}", text(&created));
        let id = created.json()["account"]["account_id"].as_str().unwrap().to_owned();
        if !grants.as_array().unwrap().is_empty() {
            let granted = server.post(
                &format!("/api/v1/accounts/{id}"),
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
    let fran = make("fran", FRAN, json!([{ "library": "family", "level": "owner" }]));
    let gus = make("gus", GUS, json!([]));
    let group = server.post(
        "/api/admin/groups",
        &json!({ "name": "kin", "members": [gus.id] }).to_string(),
        &with(&anna),
    );
    assert_eq!(group.status, 200, "making the group: {}", text(&group));
    let group_id = group.json()["group"]["group_id"].as_str().unwrap().to_owned();
    let given = server.post(
        "/api/v1/libraries/family/access",
        &json!({ "group_id": group_id, "level": "reader" }).to_string(),
        &with(&anna),
    );
    assert_eq!(given.status, 200, "giving the group family: {}", text(&given));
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
        fran,
        gus,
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
    assert!(reply.header("set-cookie").is_none(), "{what}");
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
            [
                "nothing",
                "session",
                "reader",
                "reader or shown",
                "writer",
                "owner",
                "administrator",
                "guest",
                "guest's upload"
            ]
            .contains(&needs),
            "{method} {pattern} needs {needs:?}: a new kind of route must be added to this test on purpose"
        );
        let path = pattern
            .replace("{slug}", "family")
            .replace("{library}", "family")
            .replace("{month}", "2020-01")
            .replace("{asset_id}", &asset)
            .replace("{album_id}", WALK_ALBUM)
            .replace("{person_id}", GHOST)
            .replace("{edge}", "256")
            .replace("{account_id}", &people.ben.id)
            .replace("{link_id}", GHOST)
            .replace("{group_id}", GHOST)
            .replace("{member_id}", GHOST)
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
            let body = body_for(method, pattern, &asset);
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
            // No one has a family member here: the guard lets every logged-in person through and the route says there is none.
            ("session", _) if s.route.starts_with("POST /api/v1/family/members/{member_id}") => status == 404,
            // The same for the picture of a member: there is none to show.
            ("session", _) if s.route == "GET /api/v1/members/{member_id}/picture" => status == 404,
            // The album has no collect link here: whoever got past the guard is told there is none.
            ("writer", "eve" | "dan") if s.route.starts_with("POST /api/v1/albums/{album_id}/collect/{link_id}") => status == 404,
            ("writer", "ben" | "gus") if s.route.starts_with("POST /api/v1/albums/{album_id}/collect/{link_id}") => status == 403,
            ("writer", _) if s.route.starts_with("POST /api/v1/albums/{album_id}/collect/{link_id}") => status == 404,
            // A guest's routes are for a guest of a live link alone: every account, a session or not, is none.
            ("guest" | "guest's upload", _) => status == 401,
            // No one has an upload here: an upload is found only for the account that made it.
            (_, _) if s.route.ends_with("/api/v1/uploads/{id}") => status == 404,
            ("session", _) => open,
            // No album is shown to anyone in the walk: an album grant admits no one here.
            ("reader" | "reader or shown", "eve" | "dan") => status == 404,
            ("reader" | "reader or shown", _) => open,
            ("writer", "eve" | "dan") => status == 404,
            ("writer", "ben" | "gus") => status == 403,
            ("writer", _) => open,
            // An owner of the library alone: dan owns another, eve none, and the rest only read or write.
            ("owner", "eve" | "dan") => status == 404,
            ("owner", "ben" | "cleo" | "gus") => status == 403,
            ("owner", _) => open,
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
    assert_eq!(seen.len(), routes.len() * 8, "{routes:?}");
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
        &format!("/api/v1/accounts/{}", people.ben.id),
        "{\"disabled\":true}",
        &with(&people.anna.cookie),
    );
    assert_eq!(disabled.status, 200, "{}", text(&disabled));
    assert_eq!(disabled.json()["account"]["disabled"], true);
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
fn a_session_ends_on_logout_on_disable_and_on_reset_but_not_on_restart() {
    let cli = family_and_trips();
    let server = Server::start(&cli);
    let people = people(&server);
    // A second session of the administrator changes the administrator's own password: the first one ends.
    let anna = server.login("anna", ANNA);
    let changed = server.post(
        "/api/v1/account/password",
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
    // Logout, of one of two sessions.
    let bens_other = server.login("ben", BEN);
    let out = ask(&server, "DELETE", "/api/v1/session", "{}", &people.ben.cookie);
    assert_eq!(out.status, 204, "{}", text(&out));
    // Disabled.
    let disabled = server.post(
        &format!("/api/v1/accounts/{}", people.cleo.id),
        "{\"disabled\":true}",
        &with(&anna),
    );
    assert_eq!(disabled.status, 200);
    // Reset by the administrator.
    let reset = server.post(
        &format!("/api/v1/accounts/{}", people.dan.id),
        &json!({ "password": "dan's reset password", "current": "anna's new password" }).to_string(),
        &with(&anna),
    );
    assert_eq!(reset.status, 200, "{}", text(&reset));
    for (how, who) in [("logout", &people.ben), ("disable", &people.cleo), ("reset", &people.dan)] {
        assert_eq!(ask(&server, "GET", "/api/v1/libraries", "", &who.cookie).status, 401, "{how}");
    }
    let still = ask(&server, "GET", "/api/v1/libraries", "", &bens_other).status;
    assert_eq!(still, 200, "the other session of the one who logged out");
    // Restart: the tokens, under the new server's cookie name. A restart ends no session, and
    // brings back none that had ended.
    assert_eq!(ask(&server, "GET", "/api/v1/libraries", "", &people.eve.cookie).status, 200);
    let tokens: Vec<(&str, u16, String)> = [
        ("logout", 401, &people.ben.cookie),
        ("the other session of the one who logged out", 200, &bens_other),
        ("disable", 401, &people.cleo.cookie),
        ("reset", 401, &people.dan.cookie),
        ("restart", 200, &people.eve.cookie),
    ]
    .into_iter()
    .map(|(how, expected, cookie)| (how, expected, token_of(cookie).to_owned()))
    .collect();
    drop(server);
    let server = Server::start(&cli);
    for (how, expected, token) in tokens {
        let cookie = format!("fotela_session_{}={token}", port(&server));
        assert_eq!(
            ask(&server, "GET", "/api/v1/libraries", "", &cookie).status,
            expected,
            "{how}"
        );
    }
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
    // Made-up tokens are no session after a restart either, which brings back only real ones.
    let zeros = "0".repeat(64);
    let flipped = format!("{}{}", &cleo[..cleo.len() - 1], if last == '0' { '1' } else { '0' });
    drop(server);
    let server = Server::start(&cli);
    let name = format!("fotela_session_{}", port(&server));
    for (what, token) in [("zeros", zeros), ("one character changed", flipped)] {
        let cookie = format!("{name}={token}");
        assert_eq!(
            ask(&server, "GET", "/api/v1/libraries", "", &cookie).status,
            401,
            "{what} after a restart"
        );
    }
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
        "/api/v1/account/password",
        &json!({ "current": BEN, "new": new }).to_string(),
        &with(&people.ben.cookie),
    );
    assert_eq!(changed.status, 204, "{}", text(&changed));
    let reset = "cleo's reset password";
    secrets.push(reset.into());
    let done = server.post(
        &format!("/api/v1/accounts/{}", people.cleo.id),
        &json!({ "password": reset, "current": ANNA }).to_string(),
        &with(&people.anna.cookie),
    );
    assert_eq!(done.status, 200, "{}", text(&done));
    // Her own password again, right and wrong, with a reset link and an invitation for an administrator.
    let wrong = "wrong-RV4-distinctive-current";
    secrets.push(wrong.into());
    for (path, body) in [
        (format!("/api/v1/accounts/{}/reset", people.cleo.id), json!({})),
        (
            "/api/v1/invitations".to_owned(),
            json!({ "name": "Hal", "role": "administrator" }),
        ),
    ] {
        for (current, status) in [(wrong, 403), (ANNA, 201)] {
            let reply = server.post(&path, &with_current(&body, current), &with(&people.anna.cookie));
            assert_eq!(reply.status, status, "{path}: {}", text(&reply));
        }
    }
    let again = server.login("ben", new);
    secrets.push(token_of(&again).to_owned());
    assert_eq!(ask(&server, "DELETE", "/api/v1/session", "{}", &again).status, 204);
    people.ben.cookie.clear();

    // A restart: the administrator's session is kept in the data directory, and used again.
    drop(server);
    let mut output = captured.finish();
    let (server, captured) = Server::start_captured(&cli, &[], &[]);
    let port = server.addr.rsplit(':').next().unwrap();
    let anna = format!("fotela_session_{port}={}", token_of(&people.anna.cookie));
    let kept = ask(&server, "GET", "/api/v1/session", "", &anna);
    assert_eq!(kept.status, 200, "{}", text(&kept));
    assert!(
        cli.files("").iter().any(|rel| rel.ends_with("sessions.json")),
        "no kept sessions file"
    );
    drop(server);
    output.extend(captured.finish());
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
            ask(&server, "GET", "/api/v1/accounts", "", &who.cookie),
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
fn after_the_lock_out_number_of_wrong_passwords_the_right_one_is_refused_until_the_period_ends_and_nobody_else_is() {
    let (_cli, server) = guessed();
    for n in 1..=6 {
        // Longer than any delay under this tuning, so that every attempt is checked and counts.
        std::thread::sleep(Duration::from_millis(250));
        is_wrong_login(&attempt(&server, "ben", "wrong password"), &format!("failure {n}"));
    }
    is_told_to_wait(&attempt(&server, "ben", BEN), "the right password, locked");
    let other = attempt(&server, "anna", ANNA);
    assert_eq!(other.status, 200, "anna, while ben is locked: {}", text(&other));
    std::thread::sleep(Duration::from_millis(2200));
    let reply = attempt(&server, "ben", BEN);
    assert_eq!(reply.status, 200, "{}", text(&reply));
}

// ---- An administrator's password is asked again before giving power away ----------------------

/// Cheap hashes, and wrong passwords never slowed.
const PATIENT: &str = "password_memory_kib=64,password_passes=1,login_delay_after=1000,login_lock_after=1000";

/// `anna`, an administrator, and `ben`, a member, served with `tuning`; their account ids.
fn anna_and_ben(tuning: &str, args: &[&str]) -> (Cli, Server, String, String) {
    let cli = Cli::new();
    create_account(&cli, "anna", ANNA, true);
    create_account(&cli, "ben", BEN, false);
    let listed = cli.run(&["account", "list", "--json"]).ok().json();
    let id_of = |login: &str| {
        let accounts = listed["accounts"].as_array().unwrap();
        let found = accounts.iter().find(|a| a["login"] == login).unwrap();
        found["account_id"].as_str().unwrap().to_owned()
    };
    let (anna, ben) = (id_of("anna"), id_of("ben"));
    let (server, _) = Server::start_plain_args(&cli, args, &[("FOTELA_DEBUG_TUNING", OsStr::new(tuning))]);
    (cli, server, anna, ben)
}

/// `body` with `current` in it.
fn with_current(body: &Value, current: impl Into<Value>) -> String {
    let mut body = body.clone();
    body["current"] = current.into();
    body.to_string()
}

fn status_and_code(reply: &Reply) -> (u16, String) {
    (reply.status, reply.json()["code"].as_str().unwrap_or_default().to_owned())
}

#[test]
fn setting_a_password_and_making_an_administrator_need_the_administrators_own_password_from_a_page_and_from_a_phone() {
    for door in ["a session", "a device token"] {
        let (cli, server, anna, ben) = anna_and_ben(PATIENT, &[]);
        let (token, _) = server.device_login("anna", ANNA, "phone");
        let cookie = server.login("anna", ANNA);
        let send = |path: &str, body: &str| {
            if door == "a session" {
                ask(&server, "POST", path, body, &cookie)
            } else {
                by_token(&server, "POST", path, body, &token)
            }
        };
        let (new_ben, new_anna) = ("ben's password from anna", "anna's password from her open browser");
        // One's own password last: it ends the session and the token that ask.
        let actions = [
            (
                "making an account that is an administrator",
                "/api/v1/accounts".to_owned(),
                json!({ "login": "cleo", "name": "Cleo", "role": "administrator", "password": CLEO }),
                201,
            ),
            (
                "making a member an administrator",
                format!("/api/v1/accounts/{ben}"),
                json!({ "role": "administrator" }),
                200,
            ),
            (
                "setting someone's password",
                format!("/api/v1/accounts/{ben}"),
                json!({ "password": new_ben }),
                200,
            ),
            (
                "setting one's own password",
                format!("/api/v1/accounts/{anna}"),
                json!({ "password": new_anna }),
                200,
            ),
        ];
        let before = accounts_file(&cli);
        for (what, path, body, _) in &actions {
            let what = format!("{what}, by {door}");
            let without = send(path, &body.to_string());
            assert_eq!(
                status_and_code(&without),
                (400, "current_needed".into()),
                "{what}: {}",
                text(&without)
            );
            let odd = send(path, &with_current(body, 7));
            assert_eq!(status_and_code(&odd), (400, "bad_request".into()), "{what}: {}", text(&odd));
            for wrong in ["not it", "", BEN] {
                let refused = send(path, &with_current(body, wrong));
                assert_eq!(
                    status_and_code(&refused),
                    (403, "wrong_current".into()),
                    "{what}: {}",
                    text(&refused)
                );
            }
            assert_eq!(accounts_file(&cli), before, "{what}: something was written");
        }
        for (login, password) in [("ben", BEN), ("anna", ANNA)] {
            assert_eq!(
                attempt(&server, login, password).status,
                200,
                "{login}'s old password, {door}"
            );
        }
        for (what, path, body, status) in &actions {
            let done = send(path, &with_current(body, ANNA));
            assert_eq!(done.status, *status, "{what}, by {door}: {}", text(&done));
            assert!(!reply_holds(&done, ANNA), "{what}: the answer holds the password");
        }
        for (login, password) in [("ben", new_ben), ("anna", new_anna), ("cleo", CLEO)] {
            let cookie = server.login(login, password);
            assert_eq!(
                ask(&server, "GET", "/api/v1/accounts", "", &cookie).status,
                200,
                "{login}, {door}"
            );
        }
    }
}

#[test]
fn everyday_changes_to_an_account_ask_for_no_password_and_do_not_look_at_one() {
    let (_cli, server, anna, ben) = anna_and_ben(GUESSING, &[]);
    let cookie = server.login("anna", ANNA);
    let (anna, ben) = (format!("/api/v1/accounts/{anna}"), format!("/api/v1/accounts/{ben}"));
    let (anna, ben) = (anna.as_str(), ben.as_str());
    let everyday = [
        (
            "/api/v1/accounts",
            json!({ "login": "cleo", "name": "Cleo", "role": "member", "password": CLEO }),
            201,
        ),
        (ben, json!({ "name": "Benjamin" }), 200),
        (ben, json!({ "ends": from_now(3600) }), 200),
        (ben, json!({ "ends": null }), 200),
        (ben, json!({ "grants": [{ "library": "family", "level": "reader" }] }), 200),
        (ben, json!({ "role": "member" }), 200),
        (ben, json!({ "disabled": true }), 200),
        (ben, json!({ "disabled": false }), 200),
        // An administrator already: nothing is given away.
        (anna, json!({ "role": "administrator" }), 200),
    ];
    // Seven wrong ones would lock anna out under this tuning, if they were looked at.
    for (path, body, status) in &everyday {
        let odd = server.post(path, &with_current(body, 7), &with(&cookie));
        assert_eq!(odd.status, 400, "{body}: {}", text(&odd));
        let reply = server.post(path, &with_current(body, "not it"), &with(&cookie));
        assert_eq!(reply.status, *status, "{body}: {}", text(&reply));
    }
    for (path, body, _) in everyday.iter().skip(1) {
        let reply = server.post(path, &body.to_string(), &with(&cookie));
        assert_eq!(reply.status, 200, "{body}: {}", text(&reply));
    }
    assert_eq!(attempt(&server, "anna", ANNA).status, 200);
}

#[test]
fn a_wrong_own_password_is_counted_as_a_failed_login_of_that_administrator() {
    let (_cli, server, _, ben) = anna_and_ben(GUESSING, &[]);
    let cookie = server.login("anna", ANNA);
    let path = format!("/api/v1/accounts/{ben}");
    let body = json!({ "password": "ben's password from anna" });
    for n in 1..=6 {
        // Longer than any delay under this tuning, so that every attempt is checked and counts.
        std::thread::sleep(Duration::from_millis(250));
        let refused = server.post(&path, &with_current(&body, "not it"), &with(&cookie));
        assert_eq!(
            status_and_code(&refused),
            (403, "wrong_current".into()),
            "failure {n}: {}",
            text(&refused)
        );
    }
    let locked = server.post(&path, &with_current(&body, ANNA), &with(&cookie));
    is_told_to_wait(&locked, "the right password, locked");
    is_told_to_wait(&attempt(&server, "anna", ANNA), "anna's login, locked");
    assert_eq!(attempt(&server, "ben", BEN).status, 200, "ben's password was not changed");
}

#[test]
fn with_no_account_and_with_no_login_giving_power_away_asks_for_no_password() {
    let administrator = |login: &str| json!({ "login": login, "name": login, "role": "administrator", "password": CLEO });
    {
        let cli = Cli::new();
        let server = Server::start(&cli);
        let made = server.post("/api/v1/accounts", &administrator("cleo").to_string(), &[]);
        assert_eq!(made.status, 201, "no account: {}", text(&made));
    }
    let (_cli, server, anna, ben) = anna_and_ben(PATIENT, &["--no-login"]);
    // Nobody, and anna by a session and by a device token: there is no password to ask any of them for. Each round ends
    // by setting anna's password, which ends her session and tokens, so she logs in at the start of her own.
    for who in ["nobody", "session", "device"] {
        let (cookie, bearer) = match who {
            "session" => (server.login("anna", ANNA), String::new()),
            "device" => (
                String::new(),
                format!("Bearer {}", server.device_login("anna", ANNA, "phone").0),
            ),
            _ => (String::new(), String::new()),
        };
        let headers = if bearer.is_empty() {
            with(&cookie)
        } else {
            vec![("Authorization", bearer.as_str())]
        };
        let seen = server.request("/api/v1/session", &headers).json();
        assert_eq!(
            seen["account"]["login"].as_str(),
            (who != "nobody").then_some("anna"),
            "{who}: {seen}"
        );
        let made = server.post("/api/v1/accounts", &administrator(&format!("by-{who}")).to_string(), &headers);
        assert_eq!(made.status, 201, "{who}: {}", text(&made));
        let actions = [
            (format!("/api/v1/accounts/{ben}"), json!({ "role": "administrator" }), 200),
            (
                format!("/api/v1/accounts/{ben}"),
                json!({ "role": "member", "password": "ben's third" }),
                200,
            ),
            (format!("/api/v1/accounts/{ben}/reset"), json!({}), 201),
            (
                "/api/v1/invitations".to_owned(),
                json!({ "name": "Dan", "role": "administrator" }),
                201,
            ),
            (format!("/api/v1/accounts/{anna}"), json!({ "password": ANNA }), 200),
        ];
        for (path, body, status) in actions {
            let reply = server.post(&path, &body.to_string(), &headers);
            assert_eq!(reply.status, status, "{who}, {body}: {}", text(&reply));
        }
    }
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
    let listed = server.request("/api/v1/accounts", &with(&cookie)).json();
    assert_eq!(listed["accounts"].as_array().unwrap().len(), 1, "{listed}");
}

// ---- Ends, removal and one's own name -------------------------------------------------------

/// Seconds since 1970 by the system clock, as the server reads it.
fn unix_now() -> i64 {
    let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap();
    i64::try_from(since.as_secs()).unwrap()
}

/// A time `seconds` from now, as the account routes take it.
fn from_now(seconds: i64) -> String {
    fotela_protocol::Timestamp::from_unix_seconds(unix_now() + seconds).to_string()
}

/// `POST /api/v1/accounts/{id}` with `body`, from `cookie`.
fn change_account(server: &Server, id: &str, body: Value, cookie: &str) -> Reply {
    server.post(&format!("/api/v1/accounts/{id}"), &body.to_string(), &with(cookie))
}

/// `POST /api/v1/accounts/{id}/remove` with `body`, from `cookie`.
fn remove_account(server: &Server, id: &str, body: Value, cookie: &str) -> Reply {
    server.post(&format!("/api/v1/accounts/{id}/remove"), &body.to_string(), &with(cookie))
}

/// The account `id` as `GET /api/v1/accounts` lists it to `cookie`.
fn listed_account(server: &Server, id: &str, cookie: &str) -> Value {
    let reply = server.request("/api/v1/accounts", &with(cookie));
    assert_eq!(reply.status, 200, "{}", text(&reply));
    let accounts = reply.json()["accounts"].as_array().unwrap().clone();
    accounts
        .into_iter()
        .find(|a| a["account_id"] == id)
        .unwrap_or_else(|| panic!("{id} is not listed"))
}

/// A device login as an app sends it, answered whatever the status.
fn device_attempt(server: &Server, login: &str, password: &str) -> Reply {
    let body = json!({ "login": login, "password": password, "name": "phone" }).to_string();
    server.bare("POST", "/api/v1/devices", &[], Some(&body))
}

#[test]
fn an_end_that_passes_refuses_the_session_device_and_login_and_moving_it_lets_the_account_log_in_but_not_what_was_open() {
    let cli = family_and_trips();
    let server = Server::start(&cli);
    let people = people(&server);
    let (token, _) = server.device_login("ben", BEN, "phone");
    let end = unix_now() + 3;
    let ends = fotela_protocol::Timestamp::from_unix_seconds(end).to_string();
    let set = change_account(&server, &people.ben.id, json!({ "ends": ends }), &people.anna.cookie);
    assert_eq!(set.status, 200, "{}", text(&set));
    assert_eq!(set.json()["account"]["ends"], ends.as_str());
    // Before the end, everything works as before.
    assert_eq!(ask(&server, "GET", "/api/v1/libraries", "", &people.ben.cookie).status, 200);
    assert_eq!(by_token(&server, "GET", "/api/v1/libraries", "", &token).status, 200);
    let before = accounts_file(&cli);

    // The time passes, with no request in between.
    while unix_now() <= end {
        std::thread::sleep(Duration::from_millis(250));
    }
    assert_eq!(
        ask(&server, "GET", "/api/v1/libraries", "", &people.ben.cookie).status,
        401,
        "the session"
    );
    assert_eq!(
        by_token(&server, "GET", "/api/v1/libraries", "", &token).status,
        401,
        "the device"
    );
    is_wrong_login(&attempt(&server, "ben", BEN), "the right password of an ended account");
    is_wrong_login(&device_attempt(&server, "ben", BEN), "a device login of an ended account");
    assert_eq!(accounts_file(&cli), before, "the end passing wrote something");

    // The end passed on its own, so nothing ended the session when it was set. It is moved a day
    // ahead: what was open before the end stays shut.
    let moved = change_account(
        &server,
        &people.ben.id,
        json!({ "ends": from_now(86_400) }),
        &people.anna.cookie,
    );
    assert_eq!(moved.status, 200, "{}", text(&moved));
    assert_eq!(
        ask(&server, "GET", "/api/v1/libraries", "", &people.ben.cookie).status,
        401,
        "the session from before the end"
    );
    assert_eq!(
        by_token(&server, "GET", "/api/v1/libraries", "", &token).status,
        401,
        "the device from before the end"
    );
    let cookie = server.login("ben", BEN);
    assert_eq!(slugs(&server, &cookie), ["family"]);

    // Taking the end away does the same.
    let end = unix_now() + 3;
    let set = change_account(
        &server,
        &people.ben.id,
        json!({ "ends": fotela_protocol::Timestamp::from_unix_seconds(end).to_string() }),
        &people.anna.cookie,
    );
    assert_eq!(set.status, 200, "{}", text(&set));
    while unix_now() <= end {
        std::thread::sleep(Duration::from_millis(250));
    }
    let none = change_account(&server, &people.ben.id, json!({ "ends": null }), &people.anna.cookie);
    assert_eq!(none.status, 200, "{}", text(&none));
    assert_eq!(
        ask(&server, "GET", "/api/v1/libraries", "", &cookie).status,
        401,
        "the session from before the end that was taken away"
    );
    let fresh = server.login("ben", BEN);
    assert_eq!(slugs(&server, &fresh), ["family"]);
    // Nobody else is touched.
    assert_eq!(ask(&server, "GET", "/api/v1/libraries", "", &people.cleo.cookie).status, 200);
}

#[test]
fn an_end_already_past_ends_the_sessions_at_once_and_moving_it_into_the_future_lets_the_account_log_in_again() {
    let cli = family_and_trips();
    let server = Server::start(&cli);
    let people = people(&server);
    let (token, _) = server.device_login("ben", BEN, "phone");
    let past = change_account(&server, &people.ben.id, json!({ "ends": from_now(-60) }), &people.anna.cookie);
    assert_eq!(past.status, 200, "{}", text(&past));
    assert_eq!(ask(&server, "GET", "/api/v1/libraries", "", &people.ben.cookie).status, 401);
    assert_eq!(by_token(&server, "GET", "/api/v1/libraries", "", &token).status, 401);
    is_wrong_login(&attempt(&server, "ben", BEN), "an account whose end has passed");

    // The end is moved a day ahead: ben logs in again, and still has his grant.
    let later = from_now(86_400);
    let moved = change_account(&server, &people.ben.id, json!({ "ends": later }), &people.anna.cookie);
    assert_eq!(moved.status, 200, "{}", text(&moved));
    assert_eq!(
        listed_account(&server, &people.ben.id, &people.anna.cookie)["ends"],
        later.as_str()
    );
    let cookie = server.login("ben", BEN);
    assert_eq!(slugs(&server, &cookie), ["family"]);

    // `null` takes the end away.
    let none = change_account(&server, &people.ben.id, json!({ "ends": null }), &people.anna.cookie);
    assert_eq!(none.status, 200, "{}", text(&none));
    assert!(none.json()["account"].get("ends").is_none(), "{}", text(&none));
    assert_eq!(ask(&server, "GET", "/api/v1/libraries", "", &cookie).status, 200);

    // Anything else is not an end.
    let before = accounts_file(&cli);
    for wrong in [
        json!("tomorrow"),
        json!("2027-01-31T00:00:00"),
        json!(1_800_000_000),
        json!(true),
    ] {
        let reply = change_account(&server, &people.ben.id, json!({ "ends": wrong }), &people.anna.cookie);
        assert_eq!(reply.status, 400, "{wrong}: {}", text(&reply));
    }
    assert_eq!(accounts_file(&cli), before);
}

#[test]
fn an_end_on_the_only_administrator_is_refused_even_in_the_future() {
    let cli = family_and_trips();
    let server = Server::start(&cli);
    let people = people(&server);
    let before = accounts_file(&cli);
    for ends in [from_now(86_400), from_now(-60)] {
        let reply = change_account(&server, &people.anna.id, json!({ "ends": ends }), &people.anna.cookie);
        assert_eq!(reply.status, 409, "{ends}: {}", text(&reply));
        assert_eq!(accounts_file(&cli), before, "{ends}");
    }
    assert_eq!(ask(&server, "GET", "/api/v1/accounts", "", &people.anna.cookie).status, 200);
}

#[test]
fn a_removed_account_loses_its_session_and_device_and_is_listed_as_removed_with_its_name() {
    let cli = family_and_trips();
    let server = Server::start(&cli);
    let people = people(&server);
    let (token, _) = server.device_login("ben", BEN, "phone");
    let removed = remove_account(&server, &people.ben.id, json!({}), &people.anna.cookie);
    assert_eq!(removed.status, 200, "{}", text(&removed));
    let view = &removed.json()["account"];
    assert_eq!(view["account_id"], people.ben.id.as_str());
    assert_eq!(view["removed"], true);
    assert_eq!(view["name"], "ben");
    assert!(!reply_holds(&removed, "$argon2"), "the answer carries a hash");

    assert_eq!(
        ask(&server, "GET", "/api/v1/libraries", "", &people.ben.cookie).status,
        401,
        "the session"
    );
    assert_eq!(
        by_token(&server, "GET", "/api/v1/libraries", "", &token).status,
        401,
        "the device"
    );
    is_wrong_login(&attempt(&server, "ben", BEN), "the password of a removed account");
    let listed = listed_account(&server, &people.ben.id, &people.anna.cookie);
    assert_eq!(listed["removed"], true);
    assert_eq!(listed["name"], "ben");
    assert_eq!(listed["grants"], json!([]));
    assert_ne!(listed["login"], "ben", "the login is still taken: {listed}");

    // Removed twice, or an id nobody has.
    let again = remove_account(&server, &people.ben.id, json!({}), &people.anna.cookie);
    assert_eq!(again.status, 409, "{}", text(&again));
    let ghost = remove_account(&server, GHOST, json!({}), &people.anna.cookie);
    assert_eq!(ghost.status, 404, "{}", text(&ghost));
}

#[test]
fn a_removed_accounts_login_is_free_for_a_new_account_with_another_id() {
    let cli = family_and_trips();
    let server = Server::start(&cli);
    let people = people(&server);
    let removed = remove_account(&server, &people.ben.id, json!({}), &people.anna.cookie);
    assert_eq!(removed.status, 200, "{}", text(&removed));
    let body = json!({ "login": "ben", "name": "Ben again", "role": "member", "password": "ben's second password" });
    let created = server.post("/api/v1/accounts", &body.to_string(), &with(&people.anna.cookie));
    assert_eq!(created.status, 201, "{}", text(&created));
    let id = created.json()["account"]["account_id"].as_str().unwrap().to_owned();
    assert_ne!(id, people.ben.id);
    is_wrong_login(&attempt(&server, "ben", BEN), "the old password");
    let cookie = server.login("ben", "ben's second password");
    let who = ask(&server, "GET", "/api/v1/session", "", &cookie).json();
    assert_eq!(who["account"]["account_id"], id.as_str());
    // The new account has nothing of the old one's.
    assert!(slugs(&server, &cookie).is_empty());
    assert_eq!(listed_account(&server, &people.ben.id, &people.anna.cookie)["removed"], true);
}

#[test]
fn removing_the_only_owner_of_a_library_without_naming_a_new_owner_is_refused() {
    let cli = family_and_trips();
    let server = Server::start(&cli);
    let people = people(&server);
    let before = accounts_file(&cli);
    let reply = remove_account(&server, &people.dan.id, json!({}), &people.anna.cookie);
    assert_eq!(reply.status, 409, "{}", text(&reply));
    assert!(
        text(&reply).contains("trips"),
        "the answer names the library: {}",
        text(&reply)
    );
    let empty = remove_account(&server, &people.dan.id, json!({ "new_owners": [] }), &people.anna.cookie);
    assert_eq!(empty.status, 409, "{}", text(&empty));
    assert_eq!(accounts_file(&cli), before);
    assert_eq!(slugs(&server, &people.dan.cookie), ["trips"]);
}

#[test]
fn removing_the_only_owner_of_a_library_makes_the_account_named_its_owner() {
    let cli = family_and_trips();
    let server = Server::start(&cli);
    let people = people(&server);
    let before = accounts_file(&cli);
    // The new owner must be another account that can be used, and the library must exist.
    // A library left without an owner is named first, before the libraries named are looked at.
    for (wrong, status) in [
        (json!([{ "library": "trips", "account_id": people.dan.id }]), 400),
        (json!([{ "library": "trips", "account_id": GHOST }]), 400),
        (
            json!([
                { "library": "trips", "account_id": people.cleo.id },
                { "library": "nosuch", "account_id": people.cleo.id },
            ]),
            400,
        ),
        (json!([{ "library": "nosuch", "account_id": people.cleo.id }]), 409),
    ] {
        let reply = remove_account(&server, &people.dan.id, json!({ "new_owners": wrong }), &people.anna.cookie);
        assert_eq!(reply.status, status, "{wrong}: {}", text(&reply));
        assert_eq!(accounts_file(&cli), before, "{wrong}");
    }
    let library = contents(&cli, "meta/trips");
    let body = json!({ "new_owners": [{ "library": "trips", "account_id": people.cleo.id }] });
    let removed = remove_account(&server, &people.dan.id, body, &people.anna.cookie);
    assert_eq!(removed.status, 200, "{}", text(&removed));
    assert_eq!(contents(&cli, "meta/trips"), library, "the library changed");
    let cleo = listed_account(&server, &people.cleo.id, &people.anna.cookie);
    let grants = cleo["grants"].as_array().unwrap();
    assert!(grants.contains(&json!({ "library": "trips", "level": "owner" })), "{cleo}");
    assert!(grants.contains(&json!({ "library": "family", "level": "writer" })), "{cleo}");
    assert_eq!(slugs(&server, &people.cleo.cookie), ["family", "trips"]);
    assert_eq!(ask(&server, "GET", "/api/v1/libraries", "", &people.dan.cookie).status, 401);
}

#[test]
fn an_administrator_cannot_remove_themselves_nor_anyone_the_last_administrator() {
    let cli = family_and_trips();
    {
        let server = Server::start(&cli);
        let people = people(&server);
        let before = accounts_file(&cli);
        let reply = remove_account(&server, &people.anna.id, json!({}), &people.anna.cookie);
        assert_eq!(reply.status, 409, "{}", text(&reply));
        assert_eq!(accounts_file(&cli), before);
        assert_eq!(ask(&server, "GET", "/api/v1/accounts", "", &people.anna.cookie).status, 200);
    }
    // Without login nobody is asking: the only administrator is still not removed.
    let id = cli.run(&["account", "list", "--json"]).ok().json()["accounts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["login"] == "anna")
        .unwrap()["account_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let before = accounts_file(&cli);
    let server = Server::start_args(&cli, &["--no-login"]);
    let reply = remove_account(&server, &id, json!({}), "");
    assert_eq!(reply.status, 409, "{}", text(&reply));
    assert_eq!(accounts_file(&cli), before);
}

#[test]
fn a_member_changes_their_own_name_and_the_session_reads_it_back_but_not_their_role() {
    let cli = family_and_trips();
    let server = Server::start(&cli);
    let people = people(&server);
    let body = json!({ "name": "Benjamin" }).to_string();
    let changed = server.post("/api/v1/account/name", &body, &with(&people.ben.cookie));
    assert_eq!(changed.status, 200, "{}", text(&changed));
    assert_eq!(changed.json()["account"]["name"], "Benjamin");
    assert_eq!(changed.json()["account"]["role"], "member");
    let who = ask(&server, "GET", "/api/v1/session", "", &people.ben.cookie).json();
    assert_eq!(who["account"]["name"], "Benjamin");
    // The session goes on, and so does the grant.
    assert_eq!(slugs(&server, &people.ben.cookie), ["family"]);

    // Only a name: anything else in the body is refused, and nothing is written.
    let before = accounts_file(&cli);
    for wrong in [
        json!({ "name": "" }),
        json!({ "name": 7 }),
        json!({}),
        json!({ "name": "Ben", "role": "administrator" }),
    ] {
        let reply = server.post("/api/v1/account/name", &wrong.to_string(), &with(&people.ben.cookie));
        assert_eq!(reply.status, 400, "{wrong}: {}", text(&reply));
    }
    // His role, login, grants and end are the administrator's to change, on a route that is not his.
    for own in [
        json!({ "role": "administrator" }),
        json!({ "login": "benjamin" }),
        json!({ "grants": [{ "library": "trips", "level": "owner" }] }),
        json!({ "ends": null }),
    ] {
        let reply = change_account(&server, &people.ben.id, own.clone(), &people.ben.cookie);
        assert_eq!(reply.status, 403, "{own}: {}", text(&reply));
    }
    assert_eq!(accounts_file(&cli), before);
}

#[test]
fn an_administrators_device_token_lists_changes_and_removes_accounts() {
    let cli = family_and_trips();
    let server = Server::start(&cli);
    let people = people(&server);
    let (token, _) = server.device_login("anna", ANNA, "phone");
    let listed = by_token(&server, "GET", "/api/v1/accounts", "", &token);
    assert_eq!(listed.status, 200, "{}", text(&listed));
    assert_eq!(listed.json()["accounts"].as_array().unwrap().len(), 7);
    let path = format!("/api/v1/accounts/{}", people.ben.id);
    let changed = by_token(&server, "POST", &path, &json!({ "name": "Ben B." }).to_string(), &token);
    assert_eq!(changed.status, 200, "{}", text(&changed));
    assert_eq!(changed.json()["account"]["name"], "Ben B.");
    let removed = by_token(
        &server,
        "POST",
        &format!("/api/v1/accounts/{}/remove", people.eve.id),
        "{}",
        &token,
    );
    assert_eq!(removed.status, 200, "{}", text(&removed));
    assert_eq!(removed.json()["account"]["removed"], true);
    assert_eq!(ask(&server, "GET", "/api/v1/libraries", "", &people.eve.cookie).status, 401);
}

#[test]
fn the_old_account_addresses_are_gone() {
    let cli = family_and_trips();
    let server = Server::start(&cli);
    let people = people(&server);
    let anna = &people.anna.cookie;
    assert_eq!(ask(&server, "GET", "/api/accounts", "", anna).status, 404);
    let body = json!({ "login": "zoe", "name": "Zoe", "role": "member", "password": "zoe's long password" });
    let before = accounts_file(&cli);
    for (path, body) in [
        ("/api/accounts".to_owned(), body),
        (format!("/api/accounts/{}", people.ben.id), json!({ "disabled": true })),
        (
            "/api/account/password".to_owned(),
            json!({ "current": ANNA, "new": "anna's new password" }),
        ),
    ] {
        let reply = ask(&server, "POST", &path, &body.to_string(), anna);
        assert_eq!(reply.status, 404, "{path}: {}", text(&reply));
    }
    assert_eq!(accounts_file(&cli), before);
}

/// The guests' door serves the guest routes of the table and nothing else: no other route is
/// answered at the share address, and every route that needs a guest is under `/c/`.
#[test]
fn a_route_answered_at_the_guest_door_without_being_a_guest_route_of_the_table_fails_here() {
    let cli = family_and_trips();
    let doors = crate::guest_door::start_doors(&cli, &[], &[]);
    let routes = cli.run(&["debug", "routes"]).ok().json();
    // The guests' page and its files, and the request that makes a guest, need nothing; every other
    // guest route needs a guest.
    let is_guest = |route: &Value| {
        matches!(route["needs"].as_str().unwrap(), "guest" | "guest's upload")
            || (route["method"] == "POST" && route["path"] == "/c/guest")
            || (route["method"] == "GET" && (route["path"] == "/c" || route["path"] == "/c/assets/{file}"))
    };
    let mut asked = 0;
    let mut answered_at_main = 0;
    for ((method, pattern, path), route) in route_paths(&cli, GHOST, GHOST).into_iter().zip(routes.as_array().unwrap()) {
        assert_eq!(route["path"], pattern.as_str(), "the same order");
        // The door's list is the table's guest routes: a route is /c or under /c/ if and only if it is one.
        assert_eq!(
            is_guest(route),
            pattern == "/c" || pattern.starts_with("/c/"),
            "{method} {pattern}"
        );
        if is_guest(route) {
            continue;
        }
        let at = |server: &Server| match method.as_str() {
            "GET" => server.request(&path, &[]),
            "HEAD" => server.head(&path, &[]),
            _ => server.change(&method, &path, "{}", &[]),
        };
        let reply = at(&doors.share);
        assert_eq!(
            reply.status,
            404,
            "{method} {pattern} answers at the guest door: {}",
            String::from_utf8_lossy(&reply.body)
        );
        asked += 1;
        if method == "GET" && at(&doors.main).status != 404 {
            answered_at_main += 1;
        }
    }
    assert!(asked > 100, "{asked}");
    assert!(
        answered_at_main > 20,
        "the walk found {answered_at_main} routes answering at the server's own address"
    );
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
            let fixed = r["fixed_by"].as_str().map(|by| format!(" fixed by {by}")).unwrap_or_default();
            let goes_on = if r["goes_on"] == true {
                ", goes on while look only"
            } else {
                ""
            };
            format!(
                "{} {} {} from {} body {}{fixed}{goes_on}",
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
        "GET /duplicates/{slug} nothing from page body empty",
        "GET /duplicates/{slug}/kept nothing from page body empty",
        "GET /trash/{slug} nothing from page body empty",
        "GET /trash/{slug}/{asset_id} nothing from page body empty",
        "GET /settings/{section} nothing from page body empty",
        "GET /admin nothing from page body empty",
        "GET /admin/{section} nothing from page body empty",
        "GET /admin/libraries/{library} nothing from page body empty",
        "GET /admin/imports/last nothing from page body empty",
        "GET /shared nothing from page body empty",
        "GET /shared/{album_id} nothing from page body empty",
        "GET /shared/{album_id}/{asset_id} nothing from page body empty",
        "GET /family nothing from page body empty",
        "GET /family/{account_id} nothing from page body empty",
        "GET /join nothing from page body empty",
        "GET /reset nothing from page body empty",
        "GET /assets/{file} nothing from page body empty",
        "GET /favicon.ico nothing from page body empty",
        "GET /api/v1/session nothing from page body empty",
        "GET /api/v1/server administrator from page body empty",
        "POST /api/v1/session nothing from page body json, goes on while look only",
        "POST /api/setup nothing from page body json",
        "DELETE /api/v1/session session from page body json, goes on while look only",
        "POST /api/v1/account/password session from page body json, goes on while look only",
        "POST /api/v1/account/name session from page body json",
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
        "POST /api/backup/start administrator from page body json, goes on while look only",
        "POST /api/backup/folder administrator from page body json fixed by backup",
        "GET /api/backup/backups administrator from page body empty",
        "POST /api/backup/copy administrator from page body json fixed by folders, goes on while look only",
        "GET /api/backup/look administrator from page body empty",
        "POST /api/backup/look administrator from page body json, goes on while look only",
        "POST /api/backup/put-back administrator from page body json",
        "GET /api/admin/server administrator from page body empty",
        "GET /api/admin/jobs administrator from page body empty",
        "GET /api/admin/migrate administrator from page body empty",
        "POST /api/admin/migrate administrator from page body json fixed by folders",
        "POST /api/admin/migrate/stop administrator from page body json",
        "POST /api/admin/watch administrator from page body json fixed by folders",
        "POST /api/admin/watch/change administrator from page body json fixed by folders",
        "POST /api/admin/watch/remove administrator from page body json fixed by folders",
        "POST /api/admin/libraries administrator from page body json fixed by libraries",
        "POST /api/admin/libraries/{slug}/scan administrator from page body json",
        "POST /api/admin/libraries/{slug}/faces administrator from page body json",
        "GET /api/admin/folders administrator from page body empty fixed by folders",
        "POST /api/admin/folder-dialog administrator from this computer body json fixed by folders",
        "POST /api/admin/verify administrator from page body json, goes on while look only",
        "GET /api/admin/search/model administrator from page body empty",
        "POST /api/admin/search/model administrator from page body json fixed by search",
        "POST /api/admin/search/packs/remove administrator from page body json fixed by search",
        "POST /api/admin/search/download/cancel administrator from page body json fixed by search",
        "POST /api/admin/search/helper administrator from page body json fixed by search",
        "POST /api/admin/search/indexing administrator from page body json",
        "GET /api/admin/faces administrator from page body empty",
        "POST /api/admin/faces/model administrator from page body json fixed by faces",
        "POST /api/admin/faces/download/cancel administrator from page body json fixed by faces",
        "POST /api/admin/faces/models/remove administrator from page body json fixed by faces",
        "GET /api/admin/similar administrator from page body empty",
        "POST /api/admin/similar administrator from page body json",
        "GET /api/admin/places administrator from page body empty",
        "POST /api/admin/places/on administrator from page body json fixed by places",
        "POST /api/admin/places/cancel administrator from page body json fixed by places",
        "POST /api/admin/places/off administrator from page body json fixed by places",
        "POST /api/admin/places/landmarks/on administrator from page body json fixed by places",
        "POST /api/admin/places/landmarks/cancel administrator from page body json fixed by places",
        "POST /api/admin/places/landmarks/off administrator from page body json fixed by places",
        "POST /api/admin/listen administrator from page body json fixed by listen",
        "POST /api/admin/listen/confirm administrator from page body json fixed by listen",
        "GET /api/admin/trash administrator from page body empty",
        "POST /api/admin/trash/empty administrator from page body json",
        "GET /api/v1/accounts administrator from page body empty",
        "POST /api/v1/accounts administrator from page body json",
        "POST /api/v1/accounts/{account_id} administrator from page body json, goes on while look only",
        "POST /api/v1/accounts/{account_id}/remove administrator from page body json",
        "POST /api/v1/accounts/{account_id}/reset administrator from page body json, goes on while look only",
        "GET /api/v1/accounts/{account_id}/devices administrator from page body empty",
        "POST /api/v1/accounts/{account_id}/devices/{device_id}/remove administrator from page body json, goes on while look only",
        "GET /api/v1/invitations administrator from page body empty",
        "POST /api/v1/invitations administrator from page body json",
        "GET /api/v1/invitations/{link_id} administrator from page body empty",
        "POST /api/v1/invitations/{link_id}/remove administrator from page body json",
        "POST /api/join/look nothing from page body json, goes on while look only",
        "POST /api/join nothing from page body json",
        "POST /api/reset/look nothing from page body json, goes on while look only",
        "POST /api/reset nothing from page body json, goes on while look only",
        "GET /sign-in/start nothing from page body empty",
        "POST /sign-in/back nothing from sign-in service body form, goes on while look only",
        "POST /sign-in/ended nothing from sign-in service's message body form, goes on while look only",
        "POST /api/v1/sign-in nothing from page body json, goes on while look only",
        "POST /api/v1/sign-in/wait nothing from page body json, goes on while look only",
        "POST /api/v1/sign-in/cancel nothing from page body json, goes on while look only",
        "POST /api/v1/sign-in/look session from page body json, goes on while look only",
        "POST /api/v1/sign-in/approve session from page body json, goes on while look only",
        "POST /api/v1/devices nothing from page or device body json, goes on while look only",
        "GET /api/v1/devices session from page body empty",
        "DELETE /api/v1/devices/{device_id} session from page body json, goes on while look only",
        "POST /api/v1/devices/code session from page body json, goes on while look only",
        "POST /api/v1/devices/code/cancel session from page body json, goes on while look only",
        "OPTIONS /api/v1/libraries/{slug}/uploads nothing from page or device body empty, goes on while look only",
        "POST /api/v1/libraries/{slug}/uploads writer from page body file",
        "POST /api/v1/libraries/{slug}/has writer from page body json, goes on while look only",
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
        "GET /api/v1/libraries/{slug}/search reader from page body empty",
        "GET /api/v1/libraries/{slug}/search/state reader from page body empty",
        "GET /api/v1/libraries/{slug}/similar writer from page body empty",
        "GET /api/v1/libraries/{slug}/similar/state writer from page body empty",
        "POST /api/v1/libraries/{slug}/similar/keep writer from page body json",
        "GET /api/v1/libraries/{slug}/similar/kept writer from page body empty",
        "POST /api/v1/libraries/{slug}/similar/kept/clear writer from page body json",
        "GET /api/v1/assets/{asset_id} reader or shown from page body empty",
        "GET /api/v1/shared session from page body empty",
        "POST /api/v1/shared/seen session from page body json, goes on while look only",
        "GET /api/v1/groups session from page body empty",
        "POST /api/admin/groups administrator from page body json",
        "POST /api/admin/groups/{group_id} administrator from page body json",
        "POST /api/admin/groups/{group_id}/remove administrator from page body json",
        "GET /api/v1/libraries/{slug}/access owner from page body empty",
        "POST /api/v1/libraries/{slug}/access owner from page body json",
        "POST /api/v1/libraries/{slug}/leave reader from page body json",
        "POST /api/v1/albums/{album_id}/leave reader or shown from page body json",
        "POST /api/v1/albums/{album_id}/collect writer from page body json",
        "GET /api/v1/albums/{album_id}/collect writer from page body empty",
        "POST /api/v1/albums/{album_id}/collect/{link_id} writer from page body json",
        "POST /api/v1/albums/{album_id}/collect/{link_id}/remove writer from page body json",
        "GET /api/v1/albums/{album_id}/waiting writer from page body empty",
        "POST /api/v1/albums/{album_id}/waiting/let-in writer from page body json",
        "POST /api/v1/albums/{album_id}/waiting/leave-out writer from page body json",
        "GET /api/v1/family session from page body empty",
        "POST /api/v1/family/members session from page body json",
        "POST /api/v1/family/members/{member_id} session from page body json",
        "POST /api/v1/family/members/{member_id}/remove session from page body json",
        "POST /api/v1/family/relations session from page body json",
        "POST /api/v1/family/me session from page body json",
        "GET /api/v1/members/{member_id}/picture session from page body empty",
        "GET /api/v1/people session from page body empty",
        "GET /api/v1/albums/{album_id} reader or shown from page body empty",
        "GET /api/v1/albums/{album_id}/assets reader or shown from page body empty",
        "GET /api/v1/albums/{album_id}/archive reader or shown from page body empty",
        "GET /api/v1/libraries/{slug}/changes reader from page body empty",
        "GET /c nothing from page body empty",
        "GET /c/assets/{file} nothing from page body empty",
        "POST /c/guest nothing from page body json, goes on while look only",
        "OPTIONS /c/uploads guest from page body empty, goes on while look only",
        "POST /c/uploads guest from page body file",
        "GET /c/uploads/{id} guest's upload from page body empty",
        "PATCH /c/uploads/{id} guest's upload from page body file",
        "DELETE /c/uploads/{id} guest's upload from page body empty",
        "GET /c/mine guest from page body empty",
        "GET /c/album guest from page body empty",
        "GET /c/t/{asset_id}/{edge} guest from page body empty",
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
        let reply = server.post(&format!("/api/v1/accounts/{id}"), &body, &[]);
        assert_eq!(reply.status, 200, "{}", text(&reply));
        assert!(!reply_holds(&reply, "$argon2"), "the answer carries a hash");
    }
    // Without the flag everyone logs in again, with the new password only.
    let server = Server::start(&cli);
    assert_eq!(server.get("/api/v1/libraries").status, 401);
    is_wrong_login(&attempt(&server, "anna", "the forgotten one"), "the old password");
    let cookie = server.login("anna", "a new one to keep");
    assert_eq!(ask(&server, "GET", "/api/v1/accounts", "", &cookie).status, 200);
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

/// What a request body for `method pattern` is in a walk, with a fresh operation id each time.
/// Removing an account gets a body it refuses before anything is written, so that a walk
/// removes no one and every later request finds the same people; so does making a reset link,
/// whose answer would otherwise hold a new token each time.
fn body_for(method: &str, pattern: &str, asset: &str) -> String {
    match (method, pattern) {
        ("POST", "/api/v1/libraries/{slug}/ops" | "/api/v1/libraries/{slug}/batch") => favorite(asset),
        ("POST", "/api/libraries/{slug}/time-zone") => json!({ "zone": "Europe/Berlin" }).to_string(),
        ("POST", "/api/v1/accounts/{account_id}/remove") => json!({ "new_owners": 0 }).to_string(),
        ("POST", "/api/v1/accounts/{account_id}/reset") => json!({ "walk": 0 }).to_string(),
        // A start answers a new code each time, so the walk sends one that is refused alike.
        ("POST", "/api/v1/sign-in") => json!({ "walk": 0 }).to_string(),
        // Turning place names on downloads a file from the network: refused before it begins.
        ("POST", "/api/admin/places/on" | "/api/admin/places/landmarks/on") => json!({ "walk": 0 }).to_string(),
        // Leaving would take the walker's own access away from the routes after it.
        ("POST", "/api/v1/libraries/{slug}/leave" | "/api/v1/albums/{album_id}/leave") => json!({ "walk": 0 }).to_string(),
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
                .replace("{library}", "family")
                .replace("{month}", "2020-01")
                .replace("{asset_id}", asset)
                .replace("{album_id}", WALK_ALBUM)
                .replace("{person_id}", GHOST)
                .replace("{edge}", "256")
                .replace("{account_id}", account_id)
                .replace("{link_id}", GHOST)
                .replace("{group_id}", GHOST)
                .replace("{member_id}", GHOST)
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
/// operation (each of the two requests records its own), and without what anything running beside
/// changes or is measured anew now and then (the disk's free space, the computer's load and memory,
/// the size of the caches, whether the names of places are still being removed after they were
/// turned off): the two ways of asking differ by those alone.
fn comparable(reply: &Reply) -> Value {
    fn drop_what_changes(value: &mut Value) {
        match value {
            Value::Object(map) => {
                for key in [
                    "last_used",
                    "op_id",
                    "seq",
                    "free",
                    "disk_available",
                    "load_average",
                    "memory_available",
                    "process_cpu_percent",
                    "process_memory",
                    "index_bytes",
                    "thumbnails_bytes",
                    "uptime_seconds",
                    "removing",
                ] {
                    map.remove(key);
                }
                map.values_mut().for_each(drop_what_changes);
            }
            Value::Array(items) => items.iter_mut().for_each(drop_what_changes),
            _ => {}
        }
    }
    match serde_json::from_slice::<Value>(&reply.body) {
        Ok(mut value) => {
            drop_what_changes(&mut value);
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
            if (method == "DELETE" && pattern == "/api/v1/session") || (method == "POST" && pattern == "/api/v1/account/password")
            {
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
fn changing_the_password_with_a_token_keeps_that_token_and_ends_the_other_devices() {
    let cli = family_and_trips();
    let server = Server::start(&cli);
    people(&server);
    let (one, _) = server.device_login("anna", ANNA, "phone");
    let (two, _) = server.device_login("anna", ANNA, "tablet");
    let (ben, _) = server.device_login("ben", BEN, "phone");
    let new = "anna's brand new password";
    let body = json!({ "current": ANNA, "new": new }).to_string();
    let changed = by_token(&server, "POST", "/api/v1/account/password", &body, &one);
    assert_eq!(changed.status, 204, "{}", text(&changed));
    for (which, token, status) in [("the token that asked", &one, 200), ("the other device", &two, 401)] {
        assert_eq!(
            by_token(&server, "GET", "/api/v1/libraries", "", token).status,
            status,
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

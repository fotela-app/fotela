//! Collecting through a link, asked of the real `fotela serve` over real sockets: a guest names
//! themselves, uploads, lists and sees, and what a writer decides about the files that wait. A
//! writer's own routes (`/api/v1/albums/{id}/collect`, `/waiting`) are `collect_links.rs`'s.
//!
//! Task 4.11, that a build from before this change accepts nothing through a collect link, is not
//! tested by running an older build. It rests on three properties, each pinned somewhere:
//! 1. such a build skips a journal operation it does not know (`unknown_op_is_not_an_error` in
//!    `fotela-protocol`), so `album.collect` and `asset.guest` change nothing it serves;
//! 2. it keeps a link of a kind it does not know, unchanged, in `meta/system/links.json`
//!    (`a_link_of_a_kind_this_build_does_not_know_is_kept`), so the newer build finds it again;
//! 3. its route table has nothing under `/c/`, so every guest route is a 404 and nothing is
//!    stored; `every_guest_route_answers_404_for_a_link_that_is_gone_or_unknown_and_stores_nothing`
//!    here pins the same answer and the same emptiness for this build.
//!
//! The guest limits (a link's 500 files and 20 GB, the disk floor, 4 uploads at once, 120 an hour)
//! cannot be reached from here: `FOTELA_DEBUG_TUNING` in `main.rs` takes no `guest_*` key.

use crate::common;

use common::*;
use fotela_media::testkit::{JpegSpec, MovSpec, mov, photo_jpeg};
use serde_json::{Value, json};
use std::ffi::OsStr;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const ALBUM: &str = "holiday";
/// What `Cli` sets for every command; a test that sets the variable itself repeats it.
const TUNING: &str = "batch_files=4,durable=0,segment_max_records=3,password_memory_kib=64,password_passes=1";
/// Many failed guesses at a link are not what these tests are about.
const LENIENT: &str = "login_delay_after=1000,login_lock_after=1000";

fn fresh_op_id() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    format!("01JDXN{:020}", NEXT.fetch_add(1, Ordering::Relaxed) + 5_000_000)
}

fn op(name: &str, args: Value) -> String {
    json!({ "op_id": fresh_op_id(), "op": name, "args": args }).to_string()
}

fn text(reply: &Reply) -> String {
    String::from_utf8_lossy(&reply.body).into_owned()
}

fn now_s() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() as i64
}

/// The time `seconds` from now, as `2027-01-31T00:00:00Z`.
fn later(seconds: i64) -> String {
    let t = now_s() + seconds;
    let days = t.div_euclid(86_400);
    let rest = t.rem_euclid(86_400);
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

fn percent(name: &str) -> String {
    let mut out = String::new();
    for b in name.bytes() {
        if b.is_ascii_alphanumeric() || b == b'.' || b == b'-' || b == b'_' {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

pub(crate) fn photo(label: &str) -> Vec<u8> {
    let spec = JpegSpec {
        date_time_original: Some("2022:05:06 07:08:09"),
        payload: label.as_bytes(),
        ..Default::default()
    };
    photo_jpeg(&spec, 480, 360)
}

fn clip(label: &str) -> Vec<u8> {
    mov(&MovSpec {
        duration_ms: 2500,
        payload: label.as_bytes(),
        ..Default::default()
    })
}

fn until(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(30);
    while !done() {
        assert!(Instant::now() < deadline, "gave up waiting for {what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// One request on its own connection, as the page sends a change (its own Origin, the
/// `X-Fotela-Request` header), with the interim `104` answers skipped.
pub(crate) fn raw(server: &Server, method: &str, path: &str, extra: &[(&str, &str)], body: &[u8]) -> Reply {
    let mut text = format!(
        "{method} {path} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\nOrigin: http://{}\r\nX-Fotela-Request: 1\r\n",
        server.addr, server.addr
    );
    for (name, value) in extra {
        text.push_str(&format!("{name}: {value}\r\n"));
    }
    if matches!(method, "POST" | "PATCH") {
        text.push_str(&format!("Content-Length: {}\r\n", body.len()));
    }
    text.push_str("\r\n");
    let mut request = text.into_bytes();
    request.extend_from_slice(body);
    let mut stream = TcpStream::connect(&server.addr).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
    // A refusal may come before the body is read, and close the connection on the sender.
    let _ = stream.write_all(&request);
    let mut bytes = Vec::new();
    let _ = stream.read_to_end(&mut bytes);
    loop {
        let split = bytes
            .windows(4)
            .position(|w| w == b"\r\n\r\n")
            .unwrap_or_else(|| panic!("no answer to {method} {path}"));
        let head = String::from_utf8_lossy(&bytes[..split]).into_owned();
        let mut lines = head.split("\r\n");
        let status: u16 = lines.next().unwrap().split(' ').nth(1).unwrap().parse().unwrap();
        if (100..200).contains(&status) {
            bytes.drain(..split + 4);
            continue;
        }
        let headers = lines
            .filter_map(|l| l.split_once(':'))
            .map(|(n, v)| (n.to_ascii_lowercase(), v.trim().to_owned()))
            .collect();
        return Reply {
            status,
            headers,
            body: bytes[split + 4..].to_vec(),
        };
    }
}

fn path_of(location: &str) -> String {
    let at = location.find("/c/uploads/").expect("a /c/uploads/ Location");
    location[at..].to_owned()
}

struct World {
    cli: Cli,
    server: Server,
    keys: String,
    anna: String,
    cleo: String,
    ben: String,
    token: String,
    link_id: String,
    /// Everything the server has written to its standard output and error since it started.
    said: Option<Captured>,
}

fn serve(cli: &Cli, keys: &str) -> (Server, Captured) {
    let tuning = format!("{TUNING},{LENIENT},{keys}");
    Server::start_captured(cli, &[], &[("FOTELA_DEBUG_TUNING", OsStr::new(&tuning))])
}

/// `family` (with its twelve pictures when `import`), anna (administrator), cleo (writer) and ben
/// (reader), cleo's album `holiday` and a collect link on it made with `link`.
fn world(import: bool, keys: &str, link: Value) -> World {
    world_with(import, keys, link, |_| {})
}

fn world_with(import: bool, keys: &str, link: Value, prepare: impl FnOnce(&Cli)) -> World {
    let cli = Cli::new();
    if import {
        cli.import().ok();
    }
    prepare(&cli);
    let (server, said) = serve(&cli, keys);
    let anna = server.setup("anna", "Anna", "anna-password-1");
    for (name, level) in [("cleo", "writer"), ("ben", "reader")] {
        let body = json!({ "login": name, "name": name, "role": "member", "password": format!("{name}-password-1") });
        let created = server.post("/api/v1/accounts", &body.to_string(), &[("Cookie", &anna)]);
        assert_eq!(created.status, 201, "{name}: {}", text(&created));
        let id = created.json()["account"]["account_id"].as_str().unwrap().to_owned();
        let granted = server.post(
            &format!("/api/v1/accounts/{id}"),
            &json!({ "grants": [{ "library": "family", "level": level }] }).to_string(),
            &[("Cookie", &anna)],
        );
        assert_eq!(granted.status, 200, "{}", text(&granted));
    }
    let cleo = server.login("cleo", "cleo-password-1");
    let ben = server.login("ben", "ben-password-1");
    let created = server.post(
        "/api/v1/libraries/family/ops",
        &op("album.create", json!({ "album_id": ALBUM, "title": "Holiday" })),
        &[("Cookie", &cleo)],
    );
    assert_eq!(created.status, 200, "{}", text(&created));
    let mut world = World {
        cli,
        server,
        keys: keys.to_owned(),
        anna,
        cleo,
        ben,
        token: String::new(),
        link_id: String::new(),
        said: Some(said),
    };
    world.make_link(link);
    world
}

impl World {
    fn make_link(&mut self, link: Value) {
        let made = self.writer("POST", &format!("/api/v1/albums/{ALBUM}/collect"), link);
        assert_eq!(made.status, 201, "{}", text(&made));
        let made = made.json();
        self.token = made["token"].as_str().unwrap().to_owned();
        self.link_id = made["link"]["link_id"].as_str().unwrap().to_owned();
    }

    /// Cleo, a writer, asks.
    fn writer(&self, method: &str, path: &str, body: Value) -> Reply {
        let body = if body.is_null() { String::new() } else { body.to_string() };
        self.as_cookie(&self.cleo, method, path, &body)
    }

    fn as_cookie(&self, cookie: &str, method: &str, path: &str, body: &str) -> Reply {
        if method == "GET" {
            self.server.request(path, &[("Cookie", cookie)])
        } else {
            self.server.change(method, path, body, &[("Cookie", cookie)])
        }
    }

    fn change_link(&self, body: Value) {
        let reply = self.writer("POST", &format!("/api/v1/albums/{ALBUM}/collect/{}", self.link_id), body);
        assert_eq!(reply.status, 200, "{}", text(&reply));
    }

    fn ops(&self, name: &str, args: Value) {
        let reply = self
            .server
            .post("/api/v1/libraries/family/ops", &op(name, args), &[("Cookie", &self.cleo)]);
        assert_eq!(reply.status, 200, "{name}: {}", text(&reply));
    }

    fn waiting_ids(&self) -> Vec<String> {
        let reply = self.writer("GET", &format!("/api/v1/albums/{ALBUM}/waiting"), Value::Null);
        assert_eq!(reply.status, 200, "{}", text(&reply));
        reply.json()["assets"]
            .as_array()
            .unwrap()
            .iter()
            .map(|a| a["id"].as_str().unwrap().to_owned())
            .collect()
    }

    fn ids_of(&self, path: &str) -> Vec<String> {
        let reply = self.writer("GET", path, Value::Null);
        assert_eq!(reply.status, 200, "{path}: {}", text(&reply));
        reply.json()["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|i| i["id"].as_str().unwrap().to_owned())
            .collect()
    }

    fn timeline_ids(&self) -> Vec<String> {
        self.ids_of("/api/v1/libraries/family/timeline?limit=100")
    }

    fn album_ids(&self) -> Vec<String> {
        self.ids_of(&format!("/api/v1/albums/{ALBUM}/assets"))
    }

    fn trash_ids(&self) -> Vec<String> {
        self.ids_of("/api/v1/libraries/family/trash")
    }

    fn journal(&self) -> String {
        let root = self.cli.data().join("meta/family/journal");
        self.cli
            .files("meta/family/journal")
            .into_iter()
            .map(|rel| String::from_utf8_lossy(&std::fs::read(root.join(rel)).unwrap()).into_owned())
            .collect()
    }

    fn sidecars(&self) -> usize {
        self.cli.files("meta/family/assets").len()
    }

    /// The files of an upload left in a staging folder.
    fn staged(&self) -> Vec<String> {
        self.cli
            .files("originals")
            .into_iter()
            .filter(|f| f.contains("/.staging/u-"))
            .collect()
    }

    /// What is stored: the journal, the sidecars and the staged uploads.
    fn stored(&self) -> (String, usize, Vec<String>) {
        (self.journal(), self.sidecars(), self.staged())
    }

    fn restart(&mut self, rebuild: bool) {
        let _ = self.server.child.kill();
        let _ = self.server.child.wait();
        if rebuild {
            self.cli.run(&["rebuild"]).ok();
        }
        let (server, said) = serve(&self.cli, &self.keys);
        self.server = server;
        self.said = Some(said);
        self.anna = self.server.login("anna", "anna-password-1");
        self.cleo = self.server.login("cleo", "cleo-password-1");
        self.ben = self.server.login("ben", "ben-password-1");
    }

    // The guest's side.

    fn enter_with(&self, token: &str, name: &str) -> Reply {
        self.server
            .post("/c/guest", &json!({ "name": name }).to_string(), &[("X-Fotela-Link", token)])
    }

    /// A new guest of this link; returns its cookie.
    fn guest(&self, name: &str) -> String {
        let reply = self.enter_with(&self.token, name);
        assert_eq!(reply.status, 200, "{}", text(&reply));
        cookie_of(&reply)
    }

    fn get_c(&self, cookie: &str, path: &str) -> Reply {
        let extra: Vec<(&str, &str)> = if cookie.is_empty() { vec![] } else { vec![("Cookie", cookie)] };
        self.server.request(path, &extra)
    }

    fn mine(&self, cookie: &str) -> Vec<Value> {
        let reply = self.get_c(cookie, "/c/mine");
        assert_eq!(reply.status, 200, "{}", text(&reply));
        reply.json().as_array().unwrap().clone()
    }

    /// A whole file in one request.
    fn upload(&self, cookie: &str, file: &str, name: &str, bytes: &[u8], extra: &[(&str, &str)]) -> Reply {
        let (file, name, length) = (percent(file), percent(name), bytes.len().to_string());
        let mut headers = vec![
            ("Cookie", cookie),
            ("Fotela-Name", file.as_str()),
            ("Fotela-Guest-Name", name.as_str()),
            ("Upload-Length", length.as_str()),
        ];
        headers.extend_from_slice(extra);
        raw(&self.server, "POST", "/c/uploads", &headers, bytes)
    }

    /// The first `send` bytes of a file that is `bytes.len()` long.
    fn begin(&self, cookie: &str, file: &str, name: &str, bytes: &[u8], send: usize) -> Reply {
        let (file, name, length) = (percent(file), percent(name), bytes.len().to_string());
        let headers = [
            ("Cookie", cookie),
            ("Fotela-Name", file.as_str()),
            ("Fotela-Guest-Name", name.as_str()),
            ("Upload-Length", length.as_str()),
            ("Upload-Complete", "?0"),
        ];
        raw(&self.server, "POST", "/c/uploads", &headers, &bytes[..send])
    }

    fn patch(&self, cookie: &str, path: &str, at: usize, rest: &[u8]) -> Reply {
        let at = at.to_string();
        raw(
            &self.server,
            "PATCH",
            path,
            &[
                ("Cookie", cookie),
                ("Upload-Offset", &at),
                ("Content-Type", "application/partial-upload"),
            ],
            rest,
        )
    }
}

/// What a `set-cookie` of a guest holds before its first `;`.
fn cookie_of(reply: &Reply) -> String {
    reply
        .header("set-cookie")
        .expect("a set-cookie")
        .split(';')
        .next()
        .unwrap()
        .to_owned()
}

fn outcome(reply: &Reply) -> &str {
    reply.header("fotela-outcome").unwrap_or("")
}

/// The guest's answer to an upload never names an asset.
fn names_no_asset(reply: &Reply) {
    assert!(reply.header("fotela-asset").is_none(), "{:?}", reply.headers);
    assert!(!text(reply).contains("\"asset\""), "{}", text(reply));
}

#[test]
fn a_guest_names_themselves_and_gets_a_cookie_for_the_guest_paths_only() {
    let w = world(false, "", json!({}));
    let reply = w.enter_with(&w.token, "Aunt May");
    assert_eq!(reply.status, 200, "{}", text(&reply));
    assert_eq!(reply.header("cache-control"), Some("no-store"));
    assert_eq!(
        reply.json(),
        json!({ "album": "Holiday", "guests_see": false, "name": "Aunt May" })
    );
    let set = reply.header("set-cookie").unwrap();
    assert!(set.starts_with("fotela_guest="), "{set}");
    for part in ["HttpOnly", "SameSite=Strict", "Path=/c"] {
        assert!(set.contains(part), "{set}");
    }
    assert!(!set.contains(&w.token) && !text(&reply).contains(&w.token));
    // Asking again makes another guest.
    let again = w.enter_with(&w.token, "Aunt May");
    assert_ne!(cookie_of(&again), cookie_of(&reply));
    // No name, a name too long or with a control character, and no link in the header.
    for name in ["", "   ", &"x".repeat(65), "a\nb"] {
        let refused = w.enter_with(&w.token, name);
        assert_eq!(refused.status, 400, "{name:?}: {}", text(&refused));
        assert!(refused.header("set-cookie").is_none());
    }
    let none = w.server.post("/c/guest", &json!({ "name": "May" }).to_string(), &[]);
    assert_eq!(none.status, 400, "{}", text(&none));
    assert!(none.header("set-cookie").is_none());
}

#[test]
fn a_guests_photo_through_a_link_that_does_not_review_is_in_the_album_and_recorded_with_the_name_and_link() {
    let w = world(false, "", json!({ "review": false }));
    let cookie = w.guest("Zoë");
    let bytes = photo("zoe one");
    let reply = w.upload(&cookie, "rose.jpg", "Zoë 李", &bytes, &[]);
    assert_eq!(reply.status, 201, "{}", text(&reply));
    assert_eq!(outcome(&reply), "imported");
    assert!(reply.header("location").unwrap().contains("/c/uploads/"));
    names_no_asset(&reply);

    let mine = w.mine(&cookie);
    assert_eq!(mine.len(), 1);
    assert_eq!(mine[0]["waiting"], false);
    let id = mine[0]["id"].as_str().unwrap().to_owned();
    assert!(w.timeline_ids().contains(&id));
    assert!(w.album_ids().contains(&id));
    assert!(w.waiting_ids().is_empty());
    let link = w
        .writer("GET", &format!("/api/v1/albums/{ALBUM}/collect"), Value::Null)
        .json();
    assert_eq!(link["link"]["files"], 1);
    // The journal says who added it, and through which link, and never the token.
    let journal = w.journal();
    let record = journal
        .lines()
        .find(|l| l.contains("asset.guest"))
        .unwrap_or_else(|| panic!("no asset.guest in {journal}"));
    assert!(
        record.contains("Zoë 李") && record.contains(&w.link_id) && record.contains(&id),
        "{record}"
    );
    assert!(!journal.contains(&w.token));
}

#[test]
fn the_two_halves_of_a_live_photo_a_guest_uploads_become_one_asset() {
    let w = world(false, "", json!({ "review": false }));
    let cookie = w.guest("Rose");
    let group = [("Fotela-Group", "pair-a"), ("Fotela-Parts", "2")];
    let still = w.upload(&cookie, "A.HEIC", "Rose", &photo("still a"), &group);
    assert_eq!((still.status, outcome(&still)), (201, "held"), "{}", text(&still));
    names_no_asset(&still);
    assert!(w.mine(&cookie).is_empty(), "one half is not an asset yet");
    let video = w.upload(&cookie, "A.MOV", "Rose", &clip("video a"), &group);
    assert_eq!((video.status, outcome(&video)), (201, "imported"), "{}", text(&video));
    let mine = w.mine(&cookie);
    assert_eq!(mine.len(), 1, "{mine:?}");
    let timeline = w
        .writer("GET", "/api/v1/libraries/family/timeline?limit=100", Value::Null)
        .json();
    let items = timeline["items"].as_array().unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0]["name"], "A.HEIC");
    assert_eq!(items[0]["live_video"], true);
    assert!(w.album_ids().contains(&mine[0]["id"].as_str().unwrap().to_owned()));
}

#[test]
fn a_file_the_library_cannot_import_and_a_file_without_a_name_or_a_length_are_refused_and_nothing_is_kept() {
    let w = world(false, "", json!({ "review": false }));
    let cookie = w.guest("Rose");
    let before = w.stored();
    let good = photo("fine");
    // Not a type the importer knows.
    for file in ["notes.txt", "run.exe", "noextension"] {
        let reply = w.upload(&cookie, file, "Rose", b"some bytes", &[]);
        assert_eq!(reply.status, 415, "{file}: {}", text(&reply));
    }
    // A name missing, too long, or with a control character.
    let length = good.len().to_string();
    let file = percent("a.jpg");
    let headers = [
        ("Cookie", cookie.as_str()),
        ("Fotela-Name", file.as_str()),
        ("Upload-Length", &length),
    ];
    assert_eq!(raw(&w.server, "POST", "/c/uploads", &headers, &good).status, 400);
    for name in ["", &"x".repeat(65), "a\nb"] {
        let reply = w.upload(&cookie, "a.jpg", name, &good, &[]);
        assert_eq!(reply.status, 400, "{name:?}: {}", text(&reply));
    }
    // A guest says the whole length: an open-ended upload without `Upload-Length` is refused.
    let (file, name) = (percent("a.jpg"), percent("Rose"));
    let headers = [
        ("Cookie", cookie.as_str()),
        ("Fotela-Name", file.as_str()),
        ("Fotela-Guest-Name", name.as_str()),
    ];
    let open = raw(
        &w.server,
        "POST",
        "/c/uploads",
        &[headers[0], headers[1], headers[2], ("Upload-Complete", "?0")],
        &good[..100],
    );
    assert_eq!(open.status, 400, "{}", text(&open));
    // A name with a type the importer takes, but bytes that are not that type.
    let broken = w.upload(&cookie, "broken.jpg", "Rose", b"this is not a picture at all", &[]);
    assert!(
        !(200..300).contains(&broken.status) || outcome(&broken) == "skipped",
        "{}",
        text(&broken)
    );
    assert!(w.mine(&cookie).is_empty());
    assert!(w.waiting_ids().is_empty());
    assert_eq!(w.stored(), before, "nothing was kept");
}

#[test]
fn a_reviewing_links_file_waits_is_let_in_or_left_out_and_waits_again_when_restored_and_after_a_rebuild() {
    let mut w = world(false, "", json!({}));
    let cookie = w.guest("Rose");
    let first = w.upload(&cookie, "one.jpg", "Rose", &photo("wait one"), &[]);
    assert_eq!((first.status, outcome(&first)), (201, "imported"), "{}", text(&first));
    names_no_asset(&first);
    let second = w.upload(&cookie, "two.jpg", "Rose", &photo("wait two"), &[]);
    assert_eq!(second.status, 201, "{}", text(&second));
    let mine = w.mine(&cookie);
    assert_eq!(mine.len(), 2);
    assert!(mine.iter().all(|m| m["waiting"] == true));
    let waiting = w
        .writer("GET", &format!("/api/v1/albums/{ALBUM}/waiting"), Value::Null)
        .json();
    let assets = waiting["assets"].as_array().unwrap();
    assert_eq!(assets.len(), 2);
    assert!(assets.iter().all(|a| a["guest_name"] == "Rose"));
    let (one, two) = (
        assets[0]["id"].as_str().unwrap().to_owned(),
        assets[1]["id"].as_str().unwrap().to_owned(),
    );
    // Only writers.
    let list = format!("/api/v1/albums/{ALBUM}/waiting");
    assert_eq!(w.as_cookie(&w.ben, "GET", &list, "").status, 403);
    let body = json!({ "assets": [one] }).to_string();
    assert_eq!(w.as_cookie(&w.ben, "POST", &format!("{list}/let-in"), &body).status, 403);
    assert!(!w.timeline_ids().contains(&one) && !w.album_ids().contains(&one));

    // Rebuilding keeps them waiting.
    w.restart(true);
    assert_eq!(w.waiting_ids(), vec![one.clone(), two.clone()]);
    assert!(!w.timeline_ids().contains(&one));

    // Let in: in the album and the timeline.
    let let_in = w.writer("POST", &format!("{list}/let-in"), json!({ "assets": [one] }));
    assert_eq!(let_in.status, 200, "{}", text(&let_in));
    assert!(w.timeline_ids().contains(&one) && w.album_ids().contains(&one));
    assert_eq!(w.waiting_ids(), vec![two.clone()]);
    assert_eq!(w.mine(&cookie).iter().filter(|m| m["waiting"] == false).count(), 1);

    // Left out: in the trash; restored, it waits again and is not visible.
    let left = w.writer("POST", &format!("{list}/leave-out"), json!({ "assets": [two] }));
    assert_eq!(left.status, 200, "{}", text(&left));
    assert!(w.waiting_ids().is_empty());
    assert!(w.trash_ids().contains(&two));
    assert!(!w.timeline_ids().contains(&two) && !w.album_ids().contains(&two));
    w.ops("asset.restore", json!({ "assets": [two] }));
    assert_eq!(w.waiting_ids(), vec![two.clone()]);
    assert!(!w.timeline_ids().contains(&two) && !w.album_ids().contains(&two));
    assert!(!w.trash_ids().contains(&two));
    w.restart(true);
    assert_eq!(w.waiting_ids(), vec![two]);
}

#[test]
fn the_trash_count_a_writer_is_shown_counts_a_guests_file_left_out_and_a_readers_does_not() {
    let w = world(true, "", json!({}));
    let cookie = w.guest("Visitor");
    let sent = w.upload(&cookie, "left.jpg", "Visitor", &photo("left out"), &[]);
    assert_eq!(sent.status, 201, "{}", text(&sent));
    let list = format!("/api/v1/albums/{ALBUM}/waiting");
    let waiting = w.writer("GET", &list, Value::Null).json();
    let id = waiting["assets"][0]["id"].as_str().unwrap().to_owned();
    let trashed = |who: &str| -> u64 {
        let reply = w.as_cookie(who, "GET", "/api/v1/libraries", "");
        assert_eq!(reply.status, 200, "{}", text(&reply));
        let libraries = reply.json()["libraries"].as_array().unwrap().clone();
        let family = libraries.iter().find(|l| l["slug"] == "family").unwrap();
        family["trashed"].as_u64().unwrap()
    };
    assert_eq!((trashed(&w.cleo), trashed(&w.ben)), (0, 0));

    let left = w.writer("POST", &format!("{list}/leave-out"), json!({ "assets": [id] }));
    assert_eq!(left.status, 200, "{}", text(&left));
    // The writer's count is what the writer's trash lists.
    assert_eq!(trashed(&w.cleo), 1);
    assert_eq!(w.trash_ids(), vec![id.clone()]);
    // A reader is never shown a guest's file left out.
    assert_eq!(trashed(&w.ben), 0);
    let readers = w.as_cookie(&w.ben, "GET", "/api/v1/libraries/family/trash", "");
    assert_eq!(readers.status, 200, "{}", text(&readers));
    assert!(readers.json()["items"].as_array().unwrap().is_empty());

    // A file of the library put in the trash counts for both.
    let own = w
        .writer("GET", "/api/v1/libraries/family/timeline?limit=1", Value::Null)
        .json()["items"][0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    w.ops("asset.trash", json!({ "assets": [own] }));
    assert_eq!((trashed(&w.cleo), trashed(&w.ben)), (2, 1));
}

/// Every read route of the library, with what to ask of each.
const READS: &[&str] = &[
    "/api/v1/libraries",
    "/api/v1/libraries/family/timeline?limit=100",
    "/api/v1/libraries/family/timeline?undated=1&limit=100",
    "/api/v1/libraries/family/months",
    "/api/v1/libraries/family/months/2022-05",
    "/api/v1/libraries/family/trash",
    "/api/v1/libraries/family/assets?limit=100",
    "/api/v1/libraries/family/assets?album=holiday",
    "/api/v1/libraries/family/assets?favorite=1",
    "/api/v1/libraries/family/assets/ids",
    "/api/v1/libraries/family/albums",
    "/api/v1/libraries/family/tags",
    "/api/v1/libraries/family/faces",
    "/api/v1/libraries/family/faces/queue",
    "/api/v1/libraries/family/people",
    "/api/v1/libraries/family/changes?limit=1000",
    "/api/v1/people",
    "/api/v1/shared",
    "/api/v1/albums/holiday",
    "/api/v1/albums/holiday/assets",
];

#[test]
fn a_waiting_file_is_found_by_no_read_of_the_library_but_the_albums_waiting_list() {
    let w = world(true, "", json!({}));
    let cookie = w.guest("Rose");
    let mut before = Vec::new();
    for who in [&w.cleo, &w.ben, &w.anna] {
        for path in READS {
            before.push(w.as_cookie(who, "GET", path, "").status);
        }
    }
    let counts = w.writer("GET", "/api/v1/libraries", Value::Null).body;
    let bytes = photo("the waiting one");
    let sent = w.upload(&cookie, "waiting-rose.jpg", "Rose", &bytes, &[]);
    assert_eq!(sent.status, 201, "{}", text(&sent));
    let ids = w.waiting_ids();
    assert_eq!(ids.len(), 1, "it is in the waiting list");
    let id = &ids[0];
    let hash = blake3::hash(&bytes).to_hex().to_string();

    let mut after = Vec::new();
    for (who, label) in [(&w.cleo, "writer"), (&w.ben, "reader"), (&w.anna, "administrator")] {
        for path in READS {
            let reply = w.as_cookie(who, "GET", path, "");
            after.push(reply.status);
            let body = text(&reply);
            for needle in [id.as_str(), "waiting-rose", hash.as_str(), "Rose"] {
                assert!(!body.contains(needle), "{label} {path} has {needle:?}: {body}");
            }
        }
    }
    assert_eq!(before, after, "the same routes answer the same way");
    assert_eq!(
        w.writer("GET", "/api/v1/libraries", Value::Null).body,
        counts,
        "the counts have not moved"
    );
    // Nothing of it in the feed, and its detail, original and thumbnails.
    for (who, label) in [(&w.ben, "reader")] {
        for path in [
            format!("/api/v1/assets/{id}"),
            format!("/api/v1/assets/{id}/jpeg"),
            format!("/o/{id}"),
        ] {
            let reply = w.as_cookie(who, "GET", &path, "");
            assert_eq!(reply.status, 404, "{label} {path}: {}", text(&reply));
        }
    }
    assert_eq!(w.as_cookie(&w.ben, "GET", &format!("/t/{id}/256"), "").status, 404);
    assert_eq!(w.writer("GET", &format!("/api/v1/assets/{id}"), Value::Null).status, 404);
    // The waiting list's own thumbnail is the writer's.
    let thumb = w.writer("GET", &format!("/t/{id}/256"), Value::Null);
    assert_eq!(thumb.status, 200);
    // Let in, it is found everywhere an asset is.
    let let_in = w.writer(
        "POST",
        &format!("/api/v1/albums/{ALBUM}/waiting/let-in"),
        json!({ "assets": [id] }),
    );
    assert_eq!(let_in.status, 200, "{}", text(&let_in));
    assert!(text(&w.as_cookie(&w.ben, "GET", "/api/v1/libraries/family/timeline?limit=100", "")).contains(id.as_str()));
    assert_eq!(w.as_cookie(&w.ben, "GET", &format!("/api/v1/assets/{id}"), "").status, 200);
}

#[test]
fn a_link_switched_off_refuses_a_guest_and_on_again_it_works_and_what_was_added_stays() {
    let w = world(false, "", json!({ "review": false }));
    let cookie = w.guest("Rose");
    let kept = w.upload(&cookie, "kept.jpg", "Rose", &photo("kept"), &[]);
    assert_eq!(kept.status, 201, "{}", text(&kept));
    let mine = w.mine(&cookie);

    w.change_link(json!({ "on": false }));
    let before = w.stored();
    let entered = w.enter_with(&w.token, "Rose");
    assert_eq!(entered.status, 403, "{}", text(&entered));
    assert!(text(&entered).contains("link_off"), "{}", text(&entered));
    let refused = w.upload(&cookie, "off.jpg", "Rose", &photo("off"), &[]);
    assert_eq!(refused.status, 403, "{}", text(&refused));
    assert!(text(&refused).contains("link_off"), "{}", text(&refused));
    for path in ["/c/mine", "/c/album"] {
        assert_eq!(w.get_c(&cookie, path).status, 403, "{path}");
    }
    assert_eq!(w.stored(), before, "nothing was kept while it was off");

    w.change_link(json!({ "on": true }));
    let again = w.upload(&cookie, "again.jpg", "Rose", &photo("again"), &[]);
    assert_eq!(again.status, 201, "{}", text(&again));
    let now = w.mine(&cookie);
    assert_eq!(now.len(), 2);
    assert!(now.contains(&mine[0]), "what was added before is unchanged");
    assert_eq!(w.enter_with(&w.token, "Rose").status, 200);
}

#[test]
fn a_link_switched_off_while_a_file_is_half_received_refuses_the_rest_and_its_bytes_go() {
    let w = world(
        false,
        "upload_sweep_every_ms=200,upload_abandon_ms=4000",
        json!({ "review": false }),
    );
    let cookie = w.guest("Rose");
    let bytes = photo("half and half");
    let half = bytes.len() / 2;
    let begun = w.begin(&cookie, "half.jpg", "Rose", &bytes, half);
    assert_eq!(begun.status, 201, "{}", text(&begun));
    let path = path_of(begun.header("location").unwrap());
    assert!(!w.staged().is_empty(), "the half is staged");
    let sidecars = w.sidecars();

    w.change_link(json!({ "on": false }));
    let journal = w.journal();
    let rest = w.patch(&cookie, &path, half, &bytes[half..]);
    assert_eq!(rest.status, 403, "{}", text(&rest));
    assert!(text(&rest).contains("link_off"), "{}", text(&rest));
    assert_eq!(w.sidecars(), sidecars, "no asset");
    assert_eq!(w.journal(), journal);
    until("the sweep to remove the staged bytes", || w.staged().is_empty());
    assert_eq!(w.sidecars(), sidecars);
    assert_eq!(w.journal(), journal);
    // Switched on again, the upload is not there to finish.
    w.change_link(json!({ "on": true }));
    let late = w.patch(&cookie, &path, half, &bytes[half..]);
    assert_eq!(late.status, 404, "{}", text(&late));
    assert!(w.mine(&cookie).is_empty());
}

#[test]
fn a_link_past_its_end_is_refused_with_nothing_written_when_the_time_passed() {
    let w = world(false, "", json!({ "review": false }));
    let cookie = w.guest("Rose");
    let kept = w.upload(&cookie, "kept.jpg", "Rose", &photo("before the end"), &[]);
    assert_eq!(kept.status, 201, "{}", text(&kept));
    // Only now: on a slow computer the start of the server outlasts a short life.
    w.change_link(json!({ "ends": later(3) }));
    let before = w.stored();
    until("the link's end", || w.get_c(&cookie, "/c/mine").status == 403);
    let mine = w.get_c(&cookie, "/c/mine");
    assert!(text(&mine).contains("link_ended"), "{}", text(&mine));
    let entered = w.enter_with(&w.token, "Rose");
    assert_eq!(entered.status, 403, "{}", text(&entered));
    assert!(text(&entered).contains("link_ended"), "{}", text(&entered));
    let refused = w.upload(&cookie, "late.jpg", "Rose", &photo("after the end"), &[]);
    assert_eq!(refused.status, 403, "{}", text(&refused));
    assert!(text(&refused).contains("link_ended"), "{}", text(&refused));
    assert_eq!(w.stored(), before);
    // A writer who moves the end makes the same link work again.
    w.change_link(json!({ "ends": null }));
    assert_eq!(w.get_c(&cookie, "/c/mine").status, 200);
}

#[test]
fn a_removed_link_answers_404_for_good_and_a_new_one_on_the_same_album_works() {
    let mut w = world(false, "", json!({ "review": false }));
    let cookie = w.guest("Rose");
    let old = w.token.clone();
    let removed = w.writer(
        "POST",
        &format!("/api/v1/albums/{ALBUM}/collect/{}/remove", w.link_id),
        json!({}),
    );
    assert_eq!(removed.status, 200, "{}", text(&removed));
    let before = w.stored();
    assert_eq!(w.enter_with(&old, "Rose").status, 404);
    assert_eq!(w.upload(&cookie, "x.jpg", "Rose", &photo("removed"), &[]).status, 404);
    assert_eq!(w.get_c(&cookie, "/c/mine").status, 404);
    assert_eq!(w.stored(), before);

    w.make_link(json!({ "review": false }));
    assert_ne!(w.token, old);
    let fresh = w.guest("Rose");
    assert_eq!(w.upload(&fresh, "y.jpg", "Rose", &photo("new link"), &[]).status, 201);
    // The old link and the old cookie stay dead.
    assert_eq!(w.enter_with(&old, "Rose").status, 404);
    assert_eq!(w.get_c(&cookie, "/c/mine").status, 404);
    assert_eq!(w.mine(&fresh).len(), 1);
}

#[test]
fn a_link_of_a_deleted_album_answers_404_and_adds_nothing_to_a_new_album_of_the_same_id() {
    let w = world(false, "", json!({ "review": false }));
    let cookie = w.guest("Rose");
    w.ops("album.delete", json!({ "album_id": ALBUM }));
    assert_eq!(w.enter_with(&w.token, "Rose").status, 404);
    assert_eq!(w.get_c(&cookie, "/c/mine").status, 404);
    w.ops("album.create", json!({ "album_id": ALBUM, "title": "Holiday again" }));
    let before = w.stored();
    assert_eq!(w.enter_with(&w.token, "Rose").status, 404);
    assert_eq!(w.upload(&cookie, "z.jpg", "Rose", &photo("deleted album"), &[]).status, 404);
    assert_eq!(w.get_c(&cookie, "/c/mine").status, 404);
    assert_eq!(w.stored(), before);
    assert!(w.album_ids().is_empty());
}

/// The bytes of a file of `Cli::new`'s source folder.
fn source(w: &World, name: &str) -> Vec<u8> {
    std::fs::read(w.cli.src().join(name)).unwrap()
}

#[test]
fn a_guests_file_the_library_already_has_is_not_imported_again() {
    let w = world(true, "", json!({ "review": false }));
    let cookie = w.guest("Rose");
    let assets = w.sidecars();
    let known = w.timeline_ids();
    let bytes = source(&w, "d0/p0.jpg");
    let reply = w.upload(&cookie, "again.jpg", "Rose", &bytes, &[]);
    assert!(reply.status == 200 || reply.status == 201, "{}", text(&reply));
    assert_eq!(outcome(&reply), "duplicate", "{}", text(&reply));
    names_no_asset(&reply);
    assert_eq!(w.sidecars(), assets, "no new asset");
    assert_eq!(w.timeline_ids(), known);
    // The existing asset is in the album.
    let album = w.album_ids();
    assert_eq!(album.len(), 1, "{album:?}");
    assert!(known.contains(&album[0]));
}

#[test]
fn a_guests_file_the_library_already_has_through_a_reviewing_link_changes_nothing_and_is_said_to_be_there() {
    let w = world(true, "", json!({}));
    let cookie = w.guest("Rose");
    let before = w.stored();
    let reply = w.upload(&cookie, "again.jpg", "Rose", &source(&w, "d0/p0.jpg"), &[]);
    assert_eq!(reply.status, 200, "{}", text(&reply));
    assert!(text(&reply).contains("already_there"), "{}", text(&reply));
    names_no_asset(&reply);
    assert_eq!(w.stored(), before, "nothing changed");
    assert!(w.waiting_ids().is_empty() && w.album_ids().is_empty());
    assert!(w.mine(&cookie).is_empty());
}

#[test]
fn a_guest_does_not_bring_back_what_is_in_the_trash() {
    let w = world(true, "", json!({ "review": false }));
    let cookie = w.guest("Rose");
    let id = w.timeline_ids()[0].clone();
    let timeline = w.timeline_ids();
    w.ops("asset.trash", json!({ "assets": [id] }));
    assert!(w.trash_ids().contains(&id));
    let files = w.cli.files("originals").len();
    for review in [false, true] {
        w.change_link(json!({ "review": review }));
        // Every source photo, one of which is the trashed asset's bytes.
        for n in 0..10 {
            let bytes = source(&w, &format!("d{}/p{n}.jpg", n % 2));
            let reply = w.upload(&cookie, "back.jpg", "Rose", &bytes, &[]);
            names_no_asset(&reply);
        }
    }
    assert!(w.trash_ids().contains(&id), "still in the trash");
    assert!(!w.timeline_ids().contains(&id));
    assert_eq!(w.timeline_ids().len(), timeline.len() - 1);
    assert_eq!(w.cli.files("originals").len(), files, "no new original");
    assert!(w.waiting_ids().is_empty());
    assert!(!w.album_ids().contains(&id));
}

#[test]
fn content_that_was_purged_is_refused_to_a_guest_as_to_an_account() {
    let w = world_with(true, "", json!({ "review": false }), |cli| {
        let root = cli.data().join("meta/family/assets");
        for rel in list(&root) {
            let sidecar: Value = serde_json::from_slice(&std::fs::read(root.join(&rel)).unwrap()).unwrap();
            if sidecar["blobs"][0]["original_name"] == "shot.png" {
                let args = json!({ "asset": sidecar["asset_id"] }).to_string();
                cli.run(&["debug", "op", "--library", "family", "asset.purge", &args]).ok();
            }
        }
    });
    let cookie = w.guest("Rose");
    let before = w.stored();
    let reply = w.upload(&cookie, "shot.png", "Rose", &source(&w, "shot.png"), &[]);
    assert_eq!(reply.status, 422, "{}", text(&reply));
    assert_eq!(outcome(&reply), "skipped");
    names_no_asset(&reply);
    assert_eq!(w.stored(), before);
    assert!(w.mine(&cookie).is_empty());
}

#[test]
fn guests_list_and_see_only_what_the_link_allows() {
    let w = world(false, "", json!({}));
    let (rose, tom) = (w.guest("Rose"), w.guest("Tom"));
    assert_eq!(w.upload(&rose, "r.jpg", "Rose", &photo("rose's"), &[]).status, 201);
    assert_eq!(w.upload(&tom, "t.jpg", "Tom", &photo("tom's"), &[]).status, 201);
    let (mine_r, mine_t) = (w.mine(&rose), w.mine(&tom));
    assert_eq!((mine_r.len(), mine_t.len()), (1, 1));
    assert_ne!(mine_r[0]["id"], mine_t[0]["id"]);
    let (id_r, id_t) = (mine_r[0]["id"].as_str().unwrap(), mine_t[0]["id"].as_str().unwrap());
    // Their own thumbnail, never kept by a shared cache; not another's; no album.
    let thumb = w.get_c(&rose, &format!("/c/t/{id_r}/256"));
    assert_eq!(thumb.status, 200);
    assert_eq!(thumb.header("cache-control"), Some("private, no-store"));
    assert_eq!(&thumb.body[..2], [0xFF, 0xD8]);
    assert_eq!(w.get_c(&rose, &format!("/c/t/{id_r}/1440")).status, 200);
    assert_eq!(w.get_c(&rose, &format!("/c/t/{id_t}/256")).status, 404);
    assert_eq!(w.get_c(&rose, &format!("/c/t/{id_r}/512")).status, 404);
    assert_eq!(w.get_c(&rose, "/c/album").status, 404);
    for reply in [w.get_c(&rose, "/c/mine"), w.get_c(&rose, "/c/album")] {
        assert_eq!(reply.header("cache-control"), Some("no-store"));
    }
    // A writer or a reader asks the guest routes with a session: no one.
    assert_eq!(w.get_c(&w.cleo, "/c/mine").status, 401);
    assert_eq!(w.get_c("", "/c/mine").status, 401);
}

#[test]
fn a_link_that_shows_the_album_lists_what_is_in_it_and_never_what_waits_or_the_original() {
    let w = world(false, "", json!({ "guests_see": true }));
    let (rose, tom) = (w.guest("Rose"), w.guest("Tom"));
    assert_eq!(w.upload(&rose, "r.jpg", "Rose", &photo("rose's"), &[]).status, 201);
    assert_eq!(w.upload(&tom, "t.jpg", "Tom", &photo("tom's"), &[]).status, 201);
    let listed = w.get_c(&rose, "/c/album");
    assert_eq!(listed.status, 200);
    assert_eq!(listed.json(), json!([]), "nothing waiting is listed");
    let (id_r, id_t) = (
        w.mine(&rose)[0]["id"].as_str().unwrap().to_owned(),
        w.mine(&tom)[0]["id"].as_str().unwrap().to_owned(),
    );
    assert_eq!(
        w.get_c(&rose, &format!("/c/t/{id_t}/256")).status,
        404,
        "another's waiting file"
    );
    let let_in = w.writer(
        "POST",
        &format!("/api/v1/albums/{ALBUM}/waiting/let-in"),
        json!({ "assets": [id_t] }),
    );
    assert_eq!(let_in.status, 200, "{}", text(&let_in));
    let listed = w.get_c(&rose, "/c/album");
    assert_eq!(listed.status, 200);
    assert_eq!(listed.header("cache-control"), Some("no-store"));
    let listed = listed.json();
    let items = listed.as_array().unwrap();
    assert_eq!(items.len(), 1, "{items:?}");
    assert_eq!(items[0]["id"], id_t.as_str());
    assert!(items[0]["version"].is_string());
    let thumb = w.get_c(&rose, &format!("/c/t/{id_t}/256"));
    assert_eq!(thumb.status, 200);
    assert_eq!(thumb.header("cache-control"), Some("private, no-store"));
    assert_eq!(
        w.get_c(&rose, &format!("/c/t/{id_r}/256")).status,
        200,
        "their own, though it waits"
    );
    // In the trash it is no longer shown.
    w.ops("asset.trash", json!({ "assets": [id_t] }));
    assert_eq!(w.get_c(&rose, "/c/album").json(), json!([]));
    assert_eq!(w.get_c(&rose, &format!("/c/t/{id_t}/256")).status, 404);
    // No original, no detail.
    for path in [format!("/c/o/{id_t}"), format!("/c/a/{id_t}"), format!("/c/original/{id_t}")] {
        assert_eq!(w.get_c(&rose, &path).status, 404, "{path}");
    }
}

#[test]
fn a_guests_cookie_on_any_route_that_is_not_a_guest_route_is_no_credential() {
    let w = world(true, "", json!({ "guests_see": true, "review": false }));
    let cookie = w.guest("Rose");
    assert_eq!(w.upload(&cookie, "r.jpg", "Rose", &photo("rose's"), &[]).status, 201);
    let id = w.mine(&cookie)[0]["id"].as_str().unwrap().to_owned();
    let before = w.stored();
    let mut paths: Vec<String> = READS.iter().map(|p| (*p).to_owned()).collect();
    paths.extend([
        format!("/o/{id}"),
        format!("/t/{id}/256"),
        format!("/api/v1/assets/{id}"),
        format!("/api/v1/assets/{id}/jpeg"),
        format!("/api/v1/albums/{ALBUM}/waiting"),
        format!("/api/v1/albums/{ALBUM}/collect"),
        "/api/v1/accounts".to_owned(),
        "/api/v1/session".to_owned(),
    ]);
    for path in &paths {
        let with = w.get_c(&cookie, path);
        let without = w.get_c("", path);
        assert_eq!(with.status, without.status, "{path}");
        assert_eq!(with.body, without.body, "{path}");
        assert!(with.header("set-cookie").is_none(), "{path}");
    }
    assert_eq!(w.get_c(&cookie, &format!("/o/{id}")).status, 401);
    // No change either: not an upload as an account, not an operation, not a link.
    let length = photo("x").len().to_string();
    let file = percent("x.jpg");
    let upload = raw(
        &w.server,
        "POST",
        "/api/v1/libraries/family/uploads",
        &[("Cookie", &cookie), ("Fotela-Name", &file), ("Upload-Length", &length)],
        &photo("x"),
    );
    assert_eq!(upload.status, 401, "{}", text(&upload));
    let ops = w.server.post(
        "/api/v1/libraries/family/ops",
        &op("tag.add", json!({ "assets": [id], "tag": "mine" })),
        &[("Cookie", &cookie)],
    );
    assert_eq!(ops.status, 401, "{}", text(&ops));
    assert_eq!(w.stored(), before);
}

#[test]
fn a_guests_upload_is_that_guests_alone_and_never_an_accounts() {
    let w = world(false, "", json!({ "review": false }));
    let (rose, tom) = (w.guest("Rose"), w.guest("Tom"));
    let bytes = photo("resumable");
    let half = bytes.len() / 3;
    let begun = w.begin(&rose, "r.jpg", "Rose", &bytes, half);
    assert_eq!(begun.status, 201, "{}", text(&begun));
    let location = begun.header("location").unwrap();
    assert!(location.contains("/c/uploads/") && !location.contains("/api/"), "{location}");
    let path = path_of(location);
    // Another guest of the same link, an account on either path, nobody.
    assert_eq!(w.get_c(&tom, &path).status, 404);
    assert_eq!(raw(&w.server, "DELETE", &path, &[("Cookie", &tom)], b"").status, 404);
    assert_eq!(w.patch(&tom, &path, half, &bytes[half..]).status, 404);
    assert_eq!(w.get_c(&w.cleo, &path).status, 401, "an account is no one on a guest route");
    assert_eq!(w.get_c("", &path).status, 401);
    let account_path = path.replace("/c/uploads/", "/api/v1/uploads/");
    assert_eq!(
        w.get_c(&w.cleo, &account_path).status,
        404,
        "a writer does not reach a guest's upload"
    );
    assert_eq!(
        w.get_c(&rose, &account_path).status,
        401,
        "a guest is no one off the guest routes"
    );
    // Its owner continues from where it stopped.
    let seen = raw(&w.server, "HEAD", &path, &[("Cookie", &rose)], b"");
    assert_eq!(seen.status, 204);
    assert_eq!(seen.header("upload-offset"), Some(half.to_string().as_str()));
    let done = w.patch(&rose, &path, half, &bytes[half..]);
    assert_eq!((done.status, outcome(&done)), (200, "imported"), "{}", text(&done));
    names_no_asset(&done);
    assert_eq!(w.mine(&rose).len(), 1);
    assert!(w.mine(&tom).is_empty());
    // An upload that is cancelled goes.
    let second = w.begin(&rose, "s.jpg", "Rose", &photo("cancelled"), 100);
    let path = path_of(second.header("location").unwrap());
    assert_eq!(raw(&w.server, "DELETE", &path, &[("Cookie", &rose)], b"").status, 204);
    until("the staged bytes to go", || w.staged().is_empty());
}

/// A cookie that names `link` with a secret nobody was given.
fn invented(link: &str) -> String {
    format!("fotela_guest={link}.{}", "ab".repeat(32))
}

#[test]
fn every_guest_route_answers_404_for_a_link_that_is_gone_or_unknown_and_stores_nothing() {
    let w = world(false, "", json!({ "review": false }));
    let gone_cookie = w.guest("Rose");
    let gone_token = w.token.clone();
    let removed = w.writer(
        "POST",
        &format!("/api/v1/albums/{ALBUM}/collect/{}/remove", w.link_id),
        json!({}),
    );
    assert_eq!(removed.status, 200, "{}", text(&removed));
    let cases = [
        ("removed", gone_token, gone_cookie),
        (
            "unknown",
            format!("fc1_{}", "cd".repeat(32)),
            invented("01JDXT00000000000000000099"),
        ),
    ];
    let before = w.stored();
    let upload = "/c/uploads/0123456789abcdef0123456789abcdef";
    let thumb = "/c/t/01JDXA00000000000000000001/256";
    let photo = photo("never kept");
    for (what, token, cookie) in &cases {
        let answers = [
            ("POST /c/guest", w.enter_with(token, "Rose")),
            ("POST /c/uploads", w.upload(cookie, "x.jpg", "Rose", &photo, &[])),
            (
                "OPTIONS /c/uploads",
                raw(&w.server, "OPTIONS", "/c/uploads", &[("Cookie", cookie)], b""),
            ),
            ("HEAD upload", raw(&w.server, "HEAD", upload, &[("Cookie", cookie)], b"")),
            ("PATCH upload", w.patch(cookie, upload, 0, &photo)),
            ("DELETE upload", raw(&w.server, "DELETE", upload, &[("Cookie", cookie)], b"")),
            ("GET /c/mine", w.get_c(cookie, "/c/mine")),
            ("GET /c/album", w.get_c(cookie, "/c/album")),
            ("GET /c/t", w.get_c(cookie, thumb)),
        ];
        for (route, reply) in answers {
            assert_eq!(reply.status, 404, "{what}: {route}: {}", text(&reply));
            assert!(reply.header("set-cookie").is_none(), "{what}: {route}");
        }
    }
    // Nothing presented at all: no cookie is 401, no link in the header is 400.
    for (route, reply) in [
        ("POST /c/uploads", w.upload("", "x.jpg", "Rose", &photo, &[])),
        ("HEAD upload", raw(&w.server, "HEAD", upload, &[], b"")),
        ("GET /c/mine", w.get_c("", "/c/mine")),
        ("GET /c/album", w.get_c("", "/c/album")),
        ("GET /c/t", w.get_c("", thumb)),
    ] {
        assert_eq!(reply.status, 401, "no link: {route}: {}", text(&reply));
    }
    let none = w.server.post("/c/guest", &json!({ "name": "Rose" }).to_string(), &[]);
    assert_eq!(none.status, 400, "{}", text(&none));
    // A token that is not even a token's shape is as unknown as one that is.
    assert_eq!(w.enter_with("not a token", "Rose").status, 404);
    assert_eq!(w.stored(), before, "nothing was stored for any of them");
}

#[test]
fn a_links_token_is_in_no_answer_to_a_guest_and_no_journal_record() {
    let w = world(false, "", json!({ "review": false }));
    let cookie = w.guest("Rose");
    let reply = w.upload(&cookie, "r.jpg", "Rose", &photo("no token"), &[]);
    assert!(!text(&reply).contains(&w.token));
    assert!(reply.headers.iter().all(|(_, v)| !v.contains(&w.token)));
    assert!(!w.journal().contains(&w.token));
    assert!(!cookie.contains(&w.token));
}

#[test]
fn a_guests_token_and_secret_are_in_no_output_of_the_server_and_no_file_but_the_links_document() {
    let mut w = world(false, "", json!({ "review": false }));
    let cookie = w.guest("Rose");
    let secret = cookie.split_once('.').unwrap().1.split(';').next().unwrap().to_owned();
    assert_eq!(secret.len(), 64, "{cookie}");
    let sent = w.upload(&cookie, "r.jpg", "Rose", &photo("no leak"), &[]);
    assert_eq!(sent.status, 201, "{}", text(&sent));
    // Refusals say their reasons too: a wrong link, a wrong cookie, a file of a kind not taken.
    assert_eq!(w.enter_with(&format!("fc1_{}", "0".repeat(64)), "Rose").status, 404);
    assert_eq!(
        w.upload(&invented("01JDXN0000000000000000XXXX"), "x.jpg", "Rose", &photo("x"), &[])
            .status,
        404
    );
    assert_eq!(w.upload(&cookie, "x.txt", "Rose", b"text", &[]).status, 415);
    let _ = w.mine(&cookie);
    for (what, kept) in [("token", &w.token), ("secret", &secret)] {
        assert!(!w.journal().contains(kept.as_str()), "the journal holds the {what}");
    }
    // Nothing in the data directory but the links document may hold the token, and nothing the secret.
    let root = w.cli.data();
    for rel in w.cli.files("") {
        if rel.starts_with("originals/") || rel.starts_with("db/") || rel.starts_with("derived/") {
            continue;
        }
        let Ok(bytes) = std::fs::read(root.join(&rel)) else { continue };
        let text = String::from_utf8_lossy(&bytes);
        assert!(!text.contains(&secret), "{rel} holds the guest's secret");
        if rel != "meta/system/links.json" {
            assert!(!text.contains(&w.token), "{rel} holds the link's token");
        }
    }
    let said = w.said.take().unwrap();
    let _ = w.server.child.kill();
    let _ = w.server.child.wait();
    let said = String::from_utf8_lossy(&said.finish()).into_owned();
    assert!(said.contains("upload "), "the server said nothing of the upload: {said}");
    assert!(!said.contains(&w.token), "the server's output holds the link's token: {said}");
    assert!(
        !said.contains(&secret),
        "the server's output holds the guest's secret: {said}"
    );
}

#[test]
fn a_guests_body_longer_than_the_length_it_stated_is_refused_and_nothing_is_kept() {
    let bytes = photo("stated short");
    let w = world(false, "", json!({ "review": false }));
    let cookie = w.guest("Rose");
    let before = w.stored();
    let (file, name, stated) = (percent("s.jpg"), percent("Rose"), (bytes.len() / 2).to_string());
    let reply = raw(
        &w.server,
        "POST",
        "/c/uploads",
        &[
            ("Cookie", &cookie),
            ("Fotela-Name", &file),
            ("Fotela-Guest-Name", &name),
            ("Upload-Length", &stated),
            ("Upload-Complete", "?0"),
        ],
        &bytes,
    );
    assert_eq!(reply.status, 400, "{}", text(&reply));
    assert_eq!(w.stored(), before);
    assert!(w.staged().is_empty());
}

#[test]
fn uploads_a_link_has_room_for_one_of_cannot_all_begin_at_once() {
    let bytes = photo("one place");
    let w = world(
        false,
        "guest_files_per_link=1,guest_uploads_at_once=50",
        json!({ "review": false }),
    );
    let cookies: Vec<String> = (0..8).map(|i| w.guest(&format!("Guest {i}"))).collect();
    let statuses: Vec<u16> = std::thread::scope(|scope| {
        let begun: Vec<_> = cookies
            .iter()
            .enumerate()
            .map(|(i, cookie)| {
                let (w, bytes) = (&w, &bytes);
                // Begun and left unfinished, so that none is imported while the rest are judged.
                scope.spawn(move || w.begin(cookie, &format!("c{i}.jpg"), "Rose", bytes, 10).status)
            })
            .collect();
        begun.into_iter().map(|h| h.join().unwrap()).collect()
    });
    assert_eq!(statuses.iter().filter(|s| **s == 201).count(), 1, "{statuses:?}");
    assert!(statuses.iter().all(|s| *s == 201 || *s == 403), "{statuses:?}");
    assert_eq!(w.staged().len(), 2, "one upload: its bytes and its state");
}

#[test]
fn a_link_that_has_taken_all_its_files_refuses_the_next_and_keeps_nothing() {
    let w = world(false, "guest_files_per_link=1", json!({ "review": false }));
    let cookie = w.guest("Rose");
    assert_eq!(w.upload(&cookie, "one.jpg", "Rose", &photo("first"), &[]).status, 201);
    let before = w.stored();
    let full = w.upload(&cookie, "two.jpg", "Rose", &photo("second"), &[]);
    assert_eq!(full.status, 403, "{}", text(&full));
    assert!(text(&full).contains("all the files"), "{}", text(&full));
    assert_eq!(w.stored(), before);
    assert_eq!(w.staged(), Vec::<String>::new());
    assert_eq!(w.mine(&cookie).len(), 1);
}

#[test]
fn a_link_that_would_pass_its_bytes_refuses_the_file_and_keeps_nothing() {
    let bytes = photo("too big for the link");
    let keys = format!("guest_bytes_per_link={}", bytes.len() - 1);
    let w = world(false, &keys, json!({ "review": false }));
    let cookie = w.guest("Rose");
    let before = w.stored();
    let refused = w.upload(&cookie, "big.jpg", "Rose", &bytes, &[]);
    assert_eq!(refused.status, 403, "{}", text(&refused));
    assert!(text(&refused).contains("bytes"), "{}", text(&refused));
    assert_eq!(w.stored(), before);
    assert!(w.staged().is_empty());
}

// The free space is known on Unix only (`UploadArea::space`).
#[cfg(unix)]
#[test]
fn with_little_space_left_a_guests_file_is_refused_before_any_byte_and_an_accounts_is_taken() {
    let w = world(false, &format!("guest_floor_bytes={}", u64::MAX), json!({ "review": false }));
    let cookie = w.guest("Rose");
    let before = w.stored();
    let refused = w.upload(&cookie, "a.jpg", "Rose", &photo("no room"), &[]);
    assert_eq!(refused.status, 507, "{}", text(&refused));
    assert_eq!(w.stored(), before);
    assert!(w.staged().is_empty());
    // A member's upload goes on being accepted.
    let name = percent("member.jpg");
    let account = raw(
        &w.server,
        "POST",
        "/api/v1/libraries/family/uploads",
        &[("Cookie", &w.cleo), ("Fotela-Name", &name)],
        &photo("a member's"),
    );
    assert_eq!(account.status, 201, "{}", text(&account));
    assert_eq!(outcome(&account), "imported");
}

#[test]
fn an_address_that_has_begun_its_hours_files_is_told_to_wait_and_nothing_is_staged() {
    let w = world(false, "guest_files_per_hour=1", json!({ "review": false }));
    let cookie = w.guest("Rose");
    assert_eq!(w.upload(&cookie, "one.jpg", "Rose", &photo("hour one"), &[]).status, 201);
    let before = w.stored();
    let slow = w.upload(&cookie, "two.jpg", "Rose", &photo("hour two"), &[]);
    assert_eq!(slow.status, 429, "{}", text(&slow));
    let wait: u64 = slow.header("retry-after").expect("a Retry-After").parse().unwrap();
    assert!(wait > 0);
    assert_eq!(w.stored(), before);
    assert!(w.staged().is_empty());
}

#[test]
fn a_guest_upload_being_received_holds_the_addresss_place_until_its_body_is_in() {
    let w = world(false, "guest_uploads_at_once=1", json!({ "review": false }));
    let cookie = w.guest("Rose");
    let bytes = photo("held open");
    let half = bytes.len() / 2;
    let (file, name, length) = (percent("slow.jpg"), percent("Rose"), bytes.len());
    // The head says the whole length; only half the body is written, and the connection stays open.
    let head = format!(
        "POST /c/uploads HTTP/1.1\r\nHost: {0}\r\nConnection: close\r\nOrigin: http://{0}\r\nX-Fotela-Request: 1\r\n\
         Cookie: {cookie}\r\nFotela-Name: {file}\r\nFotela-Guest-Name: {name}\r\nUpload-Length: {length}\r\n\
         Content-Length: {length}\r\n\r\n",
        w.server.addr
    );
    let mut slow = TcpStream::connect(&w.server.addr).unwrap();
    slow.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
    slow.write_all(head.as_bytes()).unwrap();
    slow.write_all(&bytes[..half]).unwrap();
    // Only once it is being received is the place its own: sent sooner, the second could take it.
    until("the first upload to be received", || !w.staged().is_empty());
    let other = photo("the second");
    let mut told = None;
    until("the second upload to be told to wait", || {
        let reply = w.upload(&cookie, "fast.jpg", "Rose", &other, &[]);
        if reply.status == 429 {
            told = Some(reply);
            true
        } else {
            false
        }
    });
    let told = told.unwrap();
    assert!(told.header("retry-after").is_some(), "{:?}", told.headers);
    // The first finishes, and the place is free again.
    slow.write_all(&bytes[half..]).unwrap();
    let mut answer = Vec::new();
    let _ = slow.read_to_end(&mut answer);
    assert!(
        String::from_utf8_lossy(&answer).starts_with("HTTP/1.1 201"),
        "{}",
        String::from_utf8_lossy(&answer)
    );
    until("the place to be free", || {
        w.upload(&cookie, "fast.jpg", "Rose", &other, &[]).status == 201
    });
    assert_eq!(w.mine(&cookie).len(), 2);
}

#[test]
fn a_guests_upload_left_too_long_is_over_holds_no_room_and_cannot_be_taken_up_again() {
    let bytes = photo("left and taken up");
    // The link takes the bytes of one such file and no more.
    let tuning = format!(
        "guest_idle_ms=1500,upload_sweep_every_ms=3600000,guest_bytes_per_link={}",
        bytes.len() + bytes.len() / 2
    );
    let w = world(false, &tuning, json!({ "review": false }));
    let cookie = w.guest("Rose");
    let half = bytes.len() / 2;
    let begun = w.begin(&cookie, "left.jpg", "Rose", &bytes, half);
    assert_eq!(begun.status, 201, "{}", text(&begun));
    let path = path_of(begun.header("location").unwrap());
    // While it is under way it holds the room it said it needs.
    let other = photo("another one");
    let refused = w.upload(&cookie, "other.jpg", "Rose", &other, &[]);
    assert_eq!(refused.status, 403, "{}", text(&refused));

    // No sweep runs in this test: what follows is the upload being over, not being gone.
    std::thread::sleep(std::time::Duration::from_millis(2000));
    let staged = w.staged();
    assert!(!staged.is_empty(), "still staged");
    let late = w.patch(&cookie, &path, half, &bytes[half..]);
    assert_eq!(late.status, 404, "{}", text(&late));
    assert_eq!(w.staged(), staged, "the late bytes were not taken");
    let sent = w.upload(&cookie, "other.jpg", "Rose", &other, &[]);
    assert_eq!(sent.status, 201, "{}", text(&sent));
}

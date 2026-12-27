//! The guest door, asked of the real `fotela serve` over two sockets: without `--share-listen` the
//! guest routes (`/c/...`) answer at the server's own address; with it they answer at the share
//! address alone, which answers nothing else, takes changes from the share origin only, and has
//! limits of its own.

use crate::common;

use common::*;
use fotela_media::testkit::{JpegSpec, photo_jpeg};
use serde_json::{Value, json};
use std::ffi::OsStr;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::sync::atomic::{AtomicU64, Ordering};

const ALBUM: &str = "holiday";
const SHARE_ORIGIN: &str = "http://share.test:8443";
/// The password of the administrator `world` makes.
const ANNA: &str = "anna-password-1";
/// Short waits: three failures delay by 200 ms at most, six lock for 2 s.
const GUESSING: &str = "batch_files=4,durable=0,segment_max_records=3,password_memory_kib=64,password_passes=1,\
                        login_delay_after=3,login_delay_max_ms=200,login_lock_after=6,login_lock_ms=2000";

fn fresh_op_id() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    format!("01JDXN{:020}", NEXT.fetch_add(1, Ordering::Relaxed) + 9_000_000)
}

fn text(reply: &Reply) -> String {
    String::from_utf8_lossy(&reply.body).into_owned()
}

/// The two addresses of a server started with a share address.
pub(crate) struct Doors {
    /// The server's own address.
    pub(crate) main: Server,
    /// The share address: its `addr` is where the guests go.
    pub(crate) share: Server,
}

/// Start `fotela serve --port 0 --share-listen 127.0.0.1:0 ...args` and read where both listen.
pub(crate) fn start_doors(cli: &Cli, args: &[&str], env: &[(&str, &OsStr)]) -> Doors {
    let mut command = vec!["serve", "--port", "0", "--json", "--share-listen", "127.0.0.1:0"];
    command.extend_from_slice(args);
    let mut main = Server {
        child: cli.spawn_with(&command, env),
        addr: String::new(),
        lock: lock_of(cli),
    };
    let mut out = BufReader::new(main.child.stdout.take().unwrap());
    // The announcement is pretty-printed JSON; read up to its last line.
    let mut announced = String::new();
    while !announced.trim_end().ends_with('}') {
        if out.read_line(&mut announced).unwrap() == 0 {
            let mut err = String::new();
            main.child.stderr.take().unwrap().read_to_string(&mut err).unwrap();
            panic!("the server exited before announcing itself: {announced}{err}");
        }
    }
    let said: Value = serde_json::from_str(&announced).unwrap();
    main.addr = said["url"].as_str().unwrap().strip_prefix("http://").unwrap().to_owned();
    let at: std::net::SocketAddr = said["share"]["listen"].as_str().expect("a share address").parse().unwrap();
    // The share address has no process of its own: this one ends at once, and is reaped on drop.
    let share = Server {
        child: cli.spawn(&["debug", "routes"]),
        addr: format!("127.0.0.1:{}", at.port()),
        lock: Default::default(),
    };
    Doors { main, share }
}

struct World {
    cli: Cli,
    /// The token of the album's collect link.
    token: String,
}

/// A library with an administrator, anna, and the album `holiday` with a collect link; no server runs.
fn world() -> World {
    let cli = Cli::new();
    let server = Server::start(&cli);
    let anna = server.setup("anna", "Anna", ANNA);
    let created = server.change(
        "POST",
        "/api/v1/libraries/family/ops",
        &json!({ "op_id": fresh_op_id(), "op": "album.create", "args": { "album_id": ALBUM, "title": "Holiday" } }).to_string(),
        &[("Cookie", &anna)],
    );
    assert_eq!(created.status, 200, "{}", text(&created));
    let made = server.change("POST", &format!("/api/v1/albums/{ALBUM}/collect"), "{}", &[("Cookie", &anna)]);
    assert_eq!(made.status, 201, "{}", text(&made));
    assert!(made.json().get("share_origin").is_none(), "{}", text(&made));
    let token = made.json()["token"].as_str().unwrap().to_owned();
    World { cli, token }
}

/// A guest names themselves at `server`, as the page does, from `origin`.
fn enter(server: &Server, origin: &str, token: &str) -> Reply {
    server.post(
        "/c/guest",
        &json!({ "name": "Rose" }).to_string(),
        &[("X-Fotela-Link", token), ("Origin", origin)],
    )
}

fn cookie_of(reply: &Reply) -> String {
    reply
        .header("set-cookie")
        .expect("a set-cookie")
        .split(';')
        .next()
        .unwrap()
        .to_owned()
}

/// A whole file in one request from `origin`; the status of the final answer.
fn upload(server: &Server, origin: &str, cookie: &str, bytes: &[u8]) -> u16 {
    let head = format!(
        "POST /c/uploads HTTP/1.1\r\nHost: {}\r\nConnection: close\r\nOrigin: {origin}\r\nX-Fotela-Request: 1\r\n\
         Cookie: {cookie}\r\nFotela-Name: rose.jpg\r\nFotela-Guest-Name: Rose\r\nUpload-Length: {len}\r\n\
         Content-Length: {len}\r\n\r\n",
        server.addr,
        len = bytes.len()
    );
    let mut stream = TcpStream::connect(&server.addr).unwrap();
    let mut request = head.into_bytes();
    request.extend_from_slice(bytes);
    let _ = stream.write_all(&request);
    let mut raw = Vec::new();
    let _ = stream.read_to_end(&mut raw);
    // Interim answers come first: the last status line is the answer.
    String::from_utf8_lossy(&raw)
        .split("HTTP/1.1 ")
        .skip(1)
        .filter_map(|part| part.get(..3)?.parse::<u16>().ok())
        .last()
        .unwrap_or(0)
}

fn photo(label: &str) -> Vec<u8> {
    photo_jpeg(
        &JpegSpec {
            date_time_original: Some("2022:05:06 07:08:09"),
            payload: label.as_bytes(),
            ..Default::default()
        },
        480,
        360,
    )
}

/// The guest routes of the table as `(method, path)`.
fn guest_routes(cli: &Cli) -> Vec<(String, String)> {
    let routes = cli.run(&["debug", "routes"]).ok().json();
    routes
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r["path"].as_str().unwrap().starts_with("/c/"))
        .map(|r| {
            (
                r["method"].as_str().unwrap().to_owned(),
                r["path"].as_str().unwrap().to_owned(),
            )
        })
        .collect()
}

#[test]
fn without_a_share_address_the_guest_routes_answer_at_the_servers_own_address() {
    let w = world();
    let server = Server::start(&w.cli);
    let entered = enter(&server, &format!("http://{}", server.addr), &w.token);
    assert_eq!(entered.status, 200, "{}", text(&entered));
    let mine = server.request("/c/mine", &[("Cookie", &cookie_of(&entered))]);
    assert_eq!(mine.status, 200, "{}", text(&mine));
    let anna = server.login("anna", ANNA);
    let read = server.request(&format!("/api/v1/albums/{ALBUM}/collect"), &[("Cookie", &anna)]);
    assert_eq!(read.status, 200, "{}", text(&read));
    assert!(read.json().get("share_origin").is_none(), "{}", text(&read));
}

#[test]
fn with_a_share_address_the_guest_flow_works_there_and_the_collect_routes_name_the_share_origin() {
    let w = world();
    let doors = start_doors(&w.cli, &["--share-origin", SHARE_ORIGIN], &[]);
    let (main, share) = (&doors.main, &doors.share);

    // The guest door answers the guest, who names themselves from the share origin.
    let entered = enter(share, SHARE_ORIGIN, &w.token);
    assert_eq!(entered.status, 200, "{}", text(&entered));
    let cookie = cookie_of(&entered);
    assert_eq!(upload(share, SHARE_ORIGIN, &cookie, &photo("at the share address")), 201);
    let mine = share.request("/c/mine", &[("Cookie", &cookie)]);
    assert_eq!(mine.status, 200, "{}", text(&mine));
    assert_eq!(mine.json().as_array().unwrap().len(), 1, "{}", text(&mine));
    // It answers to the name it is given as well, and to no other.
    let named = share.request("/c/mine", &[("Cookie", &cookie), ("Host", "share.test:8443")]);
    assert_eq!(named.status, 200, "{}", text(&named));
    let stranger = share.request("/c/mine", &[("Cookie", &cookie), ("Host", "elsewhere.example")]);
    assert_eq!(stranger.status, 403, "{}", text(&stranger));

    // The server's own address has none of them: not the guest, not what the guest made.
    for (method, path) in [
        ("POST", "/c/guest"),
        ("GET", "/c/mine"),
        ("GET", "/c/album"),
        ("POST", "/c/uploads"),
        ("GET", "/c/t/01JDXA00000000000000000001/256"),
    ] {
        let reply = if method == "GET" {
            main.request(path, &[("Cookie", &cookie)])
        } else {
            main.post(path, "{}", &[("X-Fotela-Link", &w.token), ("Cookie", &cookie)])
        };
        assert_eq!(reply.status, 404, "{method} {path}: {}", text(&reply));
    }

    // The link a writer copies is made from the share origin.
    let anna = main.login("anna", ANNA);
    let read = main.request(&format!("/api/v1/albums/{ALBUM}/collect"), &[("Cookie", &anna)]);
    assert_eq!(read.status, 200, "{}", text(&read));
    assert_eq!(read.json()["share_origin"], SHARE_ORIGIN, "{}", text(&read));
    assert_eq!(read.json()["token"], w.token.as_str());
}

#[test]
fn the_share_address_takes_changes_from_the_share_origin_alone() {
    let w = world();
    let doors = start_doors(&w.cli, &["--share-origin", SHARE_ORIGIN], &[]);
    let (main, share) = (&doors.main, &doors.share);
    for (what, origin) in [
        ("the server's own page", format!("http://{}", main.addr)),
        ("another site", "http://elsewhere.example".to_owned()),
    ] {
        let refused = enter(share, &origin, &w.token);
        assert_eq!(refused.status, 403, "{what}: {}", text(&refused));
        assert!(refused.header("set-cookie").is_none(), "{what}");
    }
    let without = share.bare(
        "POST",
        "/c/guest",
        &[("X-Fotela-Link", &w.token), ("X-Fotela-Request", "1")],
        Some(&json!({ "name": "Rose" }).to_string()),
    );
    assert_eq!(without.status, 403, "{}", text(&without));
    // The share origin is not the server's own: a change from it at the main address is refused too.
    let elsewhere = main.post(
        "/api/v1/session",
        &json!({ "login": "anna", "password": ANNA }).to_string(),
        &[("Origin", SHARE_ORIGIN)],
    );
    assert_eq!(elsewhere.status, 403, "{}", text(&elsewhere));
    // And the share page's own origin answers.
    assert_eq!(enter(share, &format!("http://{}", share.addr), &w.token).status, 200);
}

#[test]
fn the_share_address_answers_404_to_everything_but_the_guest_routes_and_the_main_address_to_those() {
    let w = world();
    let doors = start_doors(&w.cli, &["--share-origin", SHARE_ORIGIN], &[]);
    let (main, share) = (&doors.main, &doors.share);
    let anna = main.login("anna", ANNA);
    for path in [
        "/",
        "/login",
        "/welcome",
        "/api/v1/session",
        "/api/v1/libraries",
        "/api/v1/server",
        "/api/admin/server",
        "/t/01JDXA00000000000000000001/256",
        "/o/01JDXA00000000000000000001",
        "/assets/app.js",
    ] {
        for cookie in [None, Some(anna.as_str())] {
            let extra: Vec<(&str, &str)> = cookie.map(|c| ("Cookie", c)).into_iter().collect();
            let reply = share.request(path, &extra);
            assert_eq!(reply.status, 404, "{path}: {}", text(&reply));
        }
    }
    let login = share.post(
        "/api/v1/session",
        &json!({ "login": "anna", "password": ANNA }).to_string(),
        &[("Origin", SHARE_ORIGIN)],
    );
    assert_eq!(login.status, 404, "{}", text(&login));
    assert!(login.header("set-cookie").is_none());
    // The routes of the table that are guest routes are the ones under /c/ and no others.
    let guests = guest_routes(&w.cli);
    assert!(guests.len() >= 8, "{guests:?}");
    assert_eq!(main.request("/api/v1/libraries", &[("Cookie", &anna)]).status, 200);
    // The guests' page is at the share address, and hidden at the server's own while there is one.
    assert_eq!(share.request("/c", &[]).status, 200);
    assert_eq!(main.request("/c", &[("Cookie", &anna)]).status, 404);
}

#[test]
fn the_flags_of_the_share_address_are_refused_as_those_of_the_listening_address_are() {
    let w = world();
    let refuses = |args: &[&str], mentions: &str| {
        let mut command = vec!["serve", "--json"];
        command.extend_from_slice(args);
        let run = w.cli.run(&command);
        assert_eq!(run.code, 2, "{args:?}: {}{}", run.stdout, run.stderr);
        assert!(run.stderr.contains(mentions), "{args:?}: {}", run.stderr);
    };
    // A name without an address to answer at.
    refuses(&["--port", "0", "--share-origin", SHARE_ORIGIN], "--share-listen");
    // An address other than this computer's, without a name to answer by.
    refuses(&["--port", "0", "--share-listen", "0.0.0.0:0"], "--origin");
    // The server's own address.
    refuses(
        &["--listen", "127.0.0.1:47811", "--share-listen", "127.0.0.1:47811"],
        "--share-listen",
    );
    // Without login.
    refuses(&["--port", "0", "--share-listen", "127.0.0.1:0", "--no-login"], "--no-login");
    // A name that is not an origin.
    refuses(
        &[
            "--port",
            "0",
            "--share-listen",
            "127.0.0.1:0",
            "--share-origin",
            "not an origin",
        ],
        "--share-listen",
    );
    // Other devices could reach it and there is no account yet.
    let fresh = Cli::new();
    let run = fresh.run(&[
        "serve",
        "--json",
        "--port",
        "0",
        "--share-listen",
        "127.0.0.1:0",
        "--share-origin",
        SHARE_ORIGIN,
    ]);
    assert_eq!(run.code, 2, "{}{}", run.stdout, run.stderr);
    assert!(run.stderr.contains("no account"), "{}", run.stderr);
}

#[test]
fn wrong_links_at_one_address_leave_the_other_answering_to_its_own() {
    let w = world();
    let doors = start_doors(
        &w.cli,
        &["--share-origin", SHARE_ORIGIN],
        &[("FOTELA_DEBUG_TUNING", OsStr::new(GUESSING))],
    );
    let (main, share) = (&doors.main, &doors.share);
    let wrong = format!("fc1_{}", "cd".repeat(32));
    // Wrong links at the share address end by being told to wait, the right one too.
    let mut told = false;
    for _ in 0..12 {
        let reply = enter(share, SHARE_ORIGIN, &wrong);
        if reply.status == 429 {
            told = true;
            break;
        }
        assert_eq!(reply.status, 404, "{}", text(&reply));
    }
    assert!(told, "the share address never asked to wait");
    assert_eq!(enter(share, SHARE_ORIGIN, &w.token).status, 429);
    // The server's own address still lets a person in.
    let body = json!({ "login": "anna", "password": ANNA }).to_string();
    let login = main.post("/api/v1/session", &body, &[]);
    assert_eq!(login.status, 200, "{}", text(&login));

    // And the other way round, after the lock of the first has run out: wrong passwords at the
    // server's own address leave the guests' door as it was.
    std::thread::sleep(std::time::Duration::from_millis(2500));
    let bad = json!({ "login": "anna", "password": "not her password at all" }).to_string();
    let mut locked = false;
    for _ in 0..12 {
        let reply = main.post("/api/v1/session", &bad, &[]);
        if reply.status == 429 {
            locked = true;
            break;
        }
        assert_eq!(reply.status, 401, "{}", text(&reply));
    }
    assert!(locked, "the server's own address never asked to wait");
    let entered = enter(share, SHARE_ORIGIN, &w.token);
    assert_eq!(entered.status, 200, "{}", text(&entered));
}

#[test]
fn a_guest_address_that_has_begun_its_files_at_the_share_address_is_told_to_wait_there() {
    let w = world();
    let tuning = "batch_files=4,durable=0,segment_max_records=3,password_memory_kib=64,password_passes=1,guest_files_per_hour=1";
    let doors = start_doors(
        &w.cli,
        &["--share-origin", SHARE_ORIGIN],
        &[("FOTELA_DEBUG_TUNING", OsStr::new(tuning))],
    );
    let share = &doors.share;
    let cookie = cookie_of(&enter(share, SHARE_ORIGIN, &w.token));
    assert_eq!(upload(share, SHARE_ORIGIN, &cookie, &photo("one")), 201);
    assert_eq!(upload(share, SHARE_ORIGIN, &cookie, &photo("two")), 429);
}

//! A server that is look only (`look_only` under `[operator]` in `config.toml`, OpenSpec
//! `operator-channel`), asked of the real binary: nothing in a library changes, by any way in, and
//! nobody is locked out.

use crate::collect::{photo, raw};
use crate::common;

use common::*;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

const PASSWORD: &str = "correct horse";
const TUNED: &str = "durable=0,password_memory_kib=64,password_passes=1,login_delay_after=1000,login_lock_after=1000";
const ALBUM: &str = "01JDXN00000000000000000910";
const OPS: &str = "/api/v1/libraries/family/ops";
const UPLOADS: &str = "/api/v1/libraries/family/uploads";

/// What the operator writes; it is in force after a start or [`reload`].
fn configure(cli: &Cli, look_only: impl std::fmt::Display) {
    let socket = cli.dir.path().join("op.sock");
    let config = cli.data().join("config.toml");
    let text = std::fs::read_to_string(&config).unwrap_or_default();
    // Where the originals are stays.
    let kept = text.find("[originals]").map_or("", |at| &text[at..]);
    let text = format!("[operator]\nsocket = {socket:?}\nlook_only = {look_only}\n{kept}");
    std::fs::write(config, text).unwrap();
}

/// Set look only and have the running server read it.
fn reload(cli: &Cli, look_only: bool) {
    configure(cli, look_only);
    let now = cli.run(&["operator", "reload", "--json"]).ok().json();
    assert_eq!(now, json!({ "look_only": look_only }));
}

/// A library with the pictures of [`Cli::new`].
fn library() -> Cli {
    let cli = Cli::new();
    cli.import().ok();
    configure(&cli, false);
    cli
}

fn start_with(cli: &Cli, args: &[&str], keys: &str) -> (Server, Captured) {
    let tuning = format!("{TUNED},{keys}");
    Server::start_captured(cli, args, &[("FOTELA_DEBUG_TUNING", OsStr::new(&tuning))])
}

fn start(cli: &Cli) -> Server {
    start_with(cli, &[], "").0
}

fn text(reply: &Reply) -> String {
    String::from_utf8_lossy(&reply.body).into_owned()
}

fn op(name: &str, args: Value) -> String {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let op_id = format!("01JDXN{:020}", NEXT.fetch_add(1, Ordering::Relaxed) + 7_000_000);
    json!({ "op_id": op_id, "op": name, "args": args }).to_string()
}

#[track_caller]
fn until(what: &str, mut done: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(60);
    while !done() {
        assert!(Instant::now() < end, "{what}");
        std::thread::sleep(Duration::from_millis(25));
    }
}

/// Neither about the file nor for good: what a phone needs to keep the photo and try again.
#[track_caller]
fn refused(reply: &Reply, what: &str) {
    assert_eq!(
        (reply.status, reply.header("fotela-code")),
        (503, Some("look_only")),
        "{what}: {}",
        text(reply)
    );
    assert_eq!(reply.json()["code"], "look_only", "{what}");
    assert_eq!(reply.header("retry-after"), Some("300"), "{what}");
    assert_eq!(reply.header("fotela-outcome"), None, "{what}");
}

/// The files of the truth and of the settings, with their bytes: not the caches.
fn truth(cli: &Cli) -> BTreeMap<String, Vec<u8>> {
    (list(&cli.data()).into_iter())
        .filter(|rel| !["db/", "derived/", ".fotela-lock"].iter().any(|cache| rel.starts_with(cache)))
        .filter_map(|rel| Some((rel.clone(), std::fs::read(cli.data().join(&rel)).ok()?)))
        .collect()
}

fn account(server: &Server, anna: &str, login: &str, level: &str) -> String {
    let cookie = [("Cookie", anna)];
    let body = json!({ "login": login, "name": login, "role": "member", "password": PASSWORD });
    let made = server.post("/api/v1/accounts", &body.to_string(), &cookie);
    assert_eq!(made.status, 201, "{}", text(&made));
    let id = made.json()["account"]["account_id"].as_str().unwrap().to_owned();
    let grants = json!({ "grants": [{ "library": "family", "level": level }] }).to_string();
    let granted = server.post(&format!("/api/v1/accounts/{id}"), &grants, &cookie);
    assert_eq!(granted.status, 200, "{}", text(&granted));
    id
}

fn photo_named(server: &Server, cookie: &str, name: &str) -> String {
    let timeline = server.request("/api/v1/libraries/family/timeline?limit=500", &[("Cookie", cookie)]);
    let timeline = timeline.json();
    let found = timeline["items"].as_array().unwrap().iter().find(|i| i["name"] == name);
    found.unwrap()["id"].as_str().unwrap().to_owned()
}

/// The first `send` bytes of a file; the path at which it goes on.
fn begin(server: &Server, to: &str, headers: &[(&str, &str)], bytes: &[u8], send: usize) -> String {
    let length = bytes.len().to_string();
    let mut all = vec![("Upload-Length", length.as_str()), ("Upload-Complete", "?0")];
    all.extend_from_slice(headers);
    let begun = raw(server, "POST", to, &all, &bytes[..send]);
    assert_eq!(begun.status, 201, "{}", text(&begun));
    let at = begun.header("location").unwrap();
    at[at.find(if to.starts_with("/c/") { "/c/" } else { "/api/" }).unwrap()..].to_owned()
}

#[test]
fn while_look_only_every_route_not_marked_is_refused_and_nothing_on_disk_changes() {
    let cli = Cli::new();
    cli.write("real.jpg", &photo("one with a thumbnail"));
    cli.import().ok();
    configure(&cli, false);
    let server = start(&cli);
    let anna = server.setup("anna", "Anna", PASSWORD);
    let ben = account(&server, &anna, "ben", "writer");
    let cookie = [("Cookie", anna.as_str())];
    let (token, _) = server.device_login("anna", PASSWORD, "Phone");
    let bearer = format!("Bearer {token}");
    let asset = photo_named(&server, &anna, "real.jpg");
    let album = op("album.create", json!({ "album_id": ALBUM, "title": "Summer" }));
    assert_eq!(server.post(OPS, &album, &cookie).status, 200);
    let link = server.post(&format!("/api/v1/albums/{ALBUM}/collect"), "{}", &cookie);
    assert_eq!(link.status, 201, "{}", text(&link));
    let link = link.json();
    let of_link = [("X-Fotela-Link", link["token"].as_str().unwrap())];
    let entered = server.post("/c/guest", r#"{"name": "Rose"}"#, &of_link);
    let guest = entered.header("set-cookie").unwrap().split(';').next().unwrap().to_owned();
    let file = photo("half received");
    let half = begin(&server, UPLOADS, &[("Fotela-Name", "half.jpg"), cookie[0]], &file, 100);
    let of_guest = [
        ("Fotela-Name", "guest.jpg"),
        ("Fotela-Guest-Name", "Rose"),
        ("Cookie", guest.as_str()),
    ];
    let guests_half = begin(&server, "/c/uploads", &of_guest, &file, 100);

    reload(&cli, true);
    let before = truth(&cli);
    let id_of = |path: &str| path.rsplit('/').next().unwrap().to_owned();
    let routes = cli.run(&["debug", "routes"]).ok().json();
    let mut asked = 0;
    for route in routes.as_array().unwrap() {
        let (method, pattern) = (route["method"].as_str().unwrap(), route["path"].as_str().unwrap());
        // `[operator]` fixes where the server listens, which is said first.
        if method == "GET" || route["goes_on"] == true || route["fixed_by"] == "listen" {
            continue;
        }
        let guests = pattern.starts_with("/c/");
        let path = pattern
            .replace("{slug}", "family")
            .replace("{asset_id}", &asset)
            .replace("{album_id}", ALBUM)
            .replace("{account_id}", &ben)
            .replace("{link_id}", link["link"]["link_id"].as_str().unwrap())
            .replace("{id}", &id_of(if guests { &guests_half } else { &half }));
        let every = [("Cookie", anna.as_str()), ("Authorization", bearer.as_str())];
        let who = if guests {
            &[("Cookie", guest.as_str())][..]
        } else {
            &every[..]
        };
        for who in who {
            let reply = server.change(
                method,
                &path,
                &op("tag.add", json!({ "assets": [asset], "tag": "sea" })),
                &[*who],
            );
            refused(&reply, &format!("{method} {pattern} with {}", who.0));
            asked += 1;
        }
    }
    assert!(asked > 80, "{asked}");
    assert_eq!(truth(&cli), before);

    // Looking and downloading go on, and whoever is logged in is told.
    for path in [
        "/api/v1/libraries/family/timeline".to_owned(),
        format!("/t/{asset}/256"),
        format!("/o/{asset}"),
        format!("/api/v1/albums/{ALBUM}/archive"),
        "/api/v1/libraries/family/trash".to_owned(),
        half.clone(),
    ] {
        let reply = server.request(&path, &cookie);
        assert!(
            (200..300).contains(&reply.status),
            "{path}: {} {}",
            reply.status,
            text(&reply)
        );
    }
    let session = |headers: &[(&str, &str)]| server.request("/api/v1/session", headers).json();
    assert_eq!(session(&cookie)["look_only"], true);
    assert_eq!(session(&[]).get("look_only"), None);

    // It ends without a restart, and what a phone had half sent goes on from there.
    reload(&cli, false);
    assert_eq!(session(&cookie).get("look_only"), None);
    let rest = [
        cookie[0],
        ("Upload-Offset", "100"),
        ("Upload-Complete", "?1"),
        ("Content-Type", "application/partial-upload"),
    ];
    let done = raw(&server, "PATCH", &half, &rest, &file[100..]);
    assert_eq!(done.header("fotela-outcome"), Some("imported"), "{}", text(&done));
}

#[test]
fn while_look_only_nobody_is_locked_out_and_an_account_can_be_turned_off_and_no_more() {
    let cli = library();
    let server = start(&cli);
    let anna = server.setup("anna", "Anna", PASSWORD);
    let ben = account(&server, &anna, "ben", "writer");
    let cookie = [("Cookie", anna.as_str())];
    reload(&cli, true);

    // A forgotten password, and then the photos.
    let own = json!({ "current": PASSWORD }).to_string();
    let made = server.post(&format!("/api/v1/accounts/{ben}/reset"), &own, &cookie);
    assert_eq!(made.status, 201, "{}", text(&made));
    let token = made.json()["token"].clone();
    let looked = server.post("/api/reset/look", &json!({ "token": token }).to_string(), &[]);
    assert!(looked.status < 300, "{}", text(&looked));
    let used = json!({ "token": token, "password": "a new one to keep" }).to_string();
    let used = server.post("/api/reset", &used, &[]);
    assert!(used.status < 300, "{}", text(&used));
    let as_ben = server.login("ben", "a new one to keep");
    let photo = photo_named(&server, &as_ben, "p1.jpg");
    assert_eq!(server.request(&format!("/o/{photo}"), &[("Cookie", &as_ben)]).status, 200);

    // One's own password, devices, and a phone asking what is here already.
    let own = json!({ "current": "a new one to keep", "new": PASSWORD }).to_string();
    let changed = server.post("/api/v1/account/password", &own, &[("Cookie", &as_ben)]);
    assert!(changed.status < 300, "{}", text(&changed));
    let (token, _) = server.device_login("ben", PASSWORD, "Phone");
    let (_, lost) = server.device_login("ben", PASSWORD, "Lost phone");
    let bearer = format!("Bearer {token}");
    let of_phone = [("Authorization", bearer.as_str())];
    let removed = server.change("DELETE", &format!("/api/v1/devices/{lost}"), "{}", &of_phone);
    assert!(removed.status < 300, "{}", text(&removed));
    let hashes = json!({ "hashes": ["0".repeat(64)] });
    let has = server.post("/api/v1/libraries/family/has", &hashes.to_string(), &of_phone);
    assert_eq!(has.status, 200, "{}", text(&has));
    let seen = server.post("/api/v1/shared/seen", "{}", &of_phone);
    assert!(seen.status < 300, "{}", text(&seen));

    // Shutting somebody out, and nothing else of their account.
    let change = |body: Value| server.post(&format!("/api/v1/accounts/{ben}"), &body.to_string(), &cookie);
    for more in [
        json!({ "name": "Benjamin" }),
        json!({ "role": "administrator" }),
        json!({ "password": "one that anna knows" }),
        json!({ "ends": null }),
        json!({ "disabled": true, "grants": [] }),
    ] {
        refused(&change(more.clone()), &more.to_string());
    }
    assert_eq!(server.request("/api/v1/libraries", &of_phone).status, 200);
    let off = change(json!({ "disabled": true }));
    assert_eq!(off.status, 200, "{}", text(&off));
    assert_eq!(server.request("/api/v1/libraries", &of_phone).status, 401);
    assert_eq!(change(json!({ "disabled": false })).status, 200);
    server.login("ben", PASSWORD);
}

#[test]
fn a_file_received_whole_while_look_only_begins_is_not_imported_and_its_answer_says_nothing_of_it() {
    let cli = library();
    let (server, _) = start_with(&cli, &[], "upload_sweep_every_ms=200,upload_recent_ms=100");
    let anna = server.setup("anna", "Anna", PASSWORD);
    let (file, before) = (photo("on its way"), cli.assets().len());
    let mut wire = TcpStream::connect(&server.addr).unwrap();
    let head = format!(
        "POST {UPLOADS} HTTP/1.1\r\nHost: {0}\r\nOrigin: http://{0}\r\nX-Fotela-Request: 1\r\nConnection: close\r\n\
         Cookie: {anna}\r\nFotela-Name: way.jpg\r\nContent-Length: {1}\r\n\r\n",
        server.addr,
        file.len()
    );
    wire.write_all(head.as_bytes()).unwrap();
    wire.write_all(&file[..100]).unwrap();
    let staged = || {
        cli.files("originals")
            .into_iter()
            .filter(|name| name.contains("/.staging/u-"))
            .count()
    };
    until("the upload did not begin", || staged() > 0);
    reload(&cli, true);
    wire.write_all(&file[100..]).unwrap();
    let mut answer = String::new();
    wire.read_to_string(&mut answer).unwrap();
    let last = answer.split("HTTP/1.1 ").last().unwrap().to_ascii_lowercase();
    assert!(last.starts_with("503") && last.contains("fotela-code: look_only"), "{answer}");
    assert!(!last.contains("fotela-outcome"), "{answer}");

    // Several sweeps leave it alone.
    std::thread::sleep(Duration::from_secs(1));
    assert_eq!(cli.assets().len(), before);
    assert!(staged() > 0);
    reload(&cli, false);
    until("it was not imported afterwards", || cli.assets().len() == before + 1);
}

#[test]
fn serve_starts_look_only_with_a_received_upload_and_imports_it_afterwards() {
    let cli = library();
    let file = photo("received");
    {
        let dies = [
            ("FOTELA_DEBUG_TUNING", OsStr::new(TUNED)),
            ("FOTELA_FAILPOINT", OsStr::new("upload.completed")),
        ];
        let (mut server, _) = Server::start_plain(&cli, &dies);
        let mut wire = TcpStream::connect(&server.addr).unwrap();
        let head = format!(
            "POST {UPLOADS} HTTP/1.1\r\nHost: {0}\r\nOrigin: http://{0}\r\nX-Fotela-Request: 1\r\nConnection: close\r\n\
             Fotela-Name: way.jpg\r\nContent-Length: {1}\r\n\r\n",
            server.addr,
            file.len()
        );
        wire.write_all(head.as_bytes()).unwrap();
        wire.write_all(&file).unwrap();
        server.child.wait().unwrap();
    }
    // Written, and never told to the server that ran.
    configure(&cli, true);
    let (before, assets) = (truth(&cli), cli.assets().len());
    let (server, _) = start_with(&cli, &[], "upload_sweep_every_ms=200,upload_recent_ms=0");
    assert_eq!(server.get("/api/v1/session").status, 200);
    refused(&server.post(OPS, &op("tag.add", json!({})), &[]), "the first change");
    std::thread::sleep(Duration::from_secs(1));
    assert_eq!(truth(&cli), before);
    reload(&cli, false);
    until("it was not imported", || cli.assets().len() == assets + 1);
}

#[test]
fn a_watched_folder_and_the_days_emptying_wait_until_look_only_ends() {
    let cli = library();
    let phone = cli.dir.path().join("phone");
    std::fs::create_dir(&phone).unwrap();
    let watch = [
        "watch",
        "add",
        phone.to_str().unwrap(),
        "--library",
        "family",
        "--delete-after-import",
    ];
    cli.run(&watch).ok();
    let (trashed, _) = cli.assets().remove(0);
    cli.run(&["trash", "add", &trashed, "--library", "family"]).ok();
    configure(&cli, true);
    let keys =
        "watch_settle_ms=100,watch_scan_every_ms=200,trash_empty_first_ms=100,trash_empty_every_ms=200,trash_retention_s=0";
    let (server, log) = start_with(&cli, &["--empty-trash"], keys);
    let (before, assets) = (truth(&cli), cli.assets().len());
    std::fs::write(phone.join("new.jpg"), photo("new")).unwrap();
    until("the watched folder does not say why it waits", || {
        let folder = server.get("/api/watch").json()["folders"][0].clone();
        folder["problem"].as_str().is_some_and(|why| why.contains("looked at"))
    });
    std::thread::sleep(Duration::from_secs(1));
    assert_eq!(truth(&cli), before);
    assert!(phone.join("new.jpg").exists());
    let jobs = || server.get("/api/admin/jobs").json()["last"].clone();
    assert_eq!(jobs().get("trash"), None, "an emptying was tried");
    let why = server.get("/api/admin/trash").json()["refused"].to_string();
    assert!(why.contains("looked at"), "{why}");

    reload(&cli, false);
    until("the trash was not emptied", || jobs()["trash"]["ok"] == true);
    assert!(!cli.assets().iter().any(|(id, _)| *id == trashed));
    until("the photo was not imported", || {
        cli.assets().len() == assets && !phone.join("new.jpg").exists()
    });
    assert!(log.has_said("operator: the server is no longer look only"));
}

#[test]
fn nothing_changes_after_reload_has_answered() {
    let cli = library();
    let ids: Vec<String> = cli.assets().into_iter().map(|(id, _)| id).collect();
    let server = start(&cli);
    let (stop, done, late) = (AtomicBool::new(false), AtomicU64::new(0), AtomicU64::new(0));
    // The end of an upload whose bytes were coming in, and the record of an emptying, are not a change.
    let lasting = || {
        let mut truth = truth(&cli);
        truth.retain(|name, _| !name.contains("/.staging/"));
        truth
    };
    std::thread::scope(|scope| {
        for worker in 0..4_usize {
            let (server, ids, stop, done, late) = (&server, &ids, &stop, &done, &late);
            scope.spawn(move || {
                for n in 0.. {
                    if stop.load(Ordering::SeqCst) {
                        break;
                    }
                    let tag = json!({ "assets": [ids[(worker + n) % ids.len()]], "tag": format!("{worker} {n}") });
                    let reply = match worker {
                        0 => raw(
                            server,
                            "POST",
                            UPLOADS,
                            &[("Fotela-Name", "n.jpg")],
                            &photo(&format!("busy {n}")),
                        ),
                        1 => server.post(
                            OPS,
                            &op("album.create", json!({ "album_id": format!("a{n}"), "title": "A" })),
                            &[],
                        ),
                        _ => server.post(OPS, &op("tag.add", tag), &[]),
                    };
                    match reply.status {
                        200 | 201 => done.fetch_add(1, Ordering::SeqCst),
                        _ => {
                            refused(&reply, "a change on its way");
                            late.fetch_add(1, Ordering::SeqCst)
                        }
                    };
                }
            });
        }
        until("nothing was recorded", || done.load(Ordering::SeqCst) > 40);
        reload(&cli, true);
        let at_the_answer = lasting();
        let refused_by_then = late.load(Ordering::SeqCst);
        until("nobody asked any more", || late.load(Ordering::SeqCst) > refused_by_then + 40);
        let later = lasting();
        stop.store(true, Ordering::SeqCst);
        let names = |truth: &BTreeMap<String, Vec<u8>>| truth.keys().cloned().collect::<Vec<_>>();
        assert_eq!(names(&later), names(&at_the_answer));
        assert_eq!(later, at_the_answer);
    });
    drop(server);
    cli.run(&["verify"]).ok();
}

#[test]
fn reload_answers_what_is_in_force_and_a_mistake_in_the_file_changes_nothing() {
    let cli = library();
    let (server, log) = start_with(&cli, &[], "");
    let change = || server.post(OPS, &op("album.create", json!({ "album_id": "a", "title": "A" })), &[]);
    reload(&cli, true);
    reload(&cli, true);
    let state = cli.run(&["operator", "state"]).ok().stdout;
    assert!(state.contains("look only"), "{state}");
    assert_eq!(cli.run(&["operator", "state", "--json"]).ok().json()["look_only"], true);

    // The command reads the file as well and says what is wrong, so these are asked on the socket.
    let ask = || {
        let mut socket = std::os::unix::net::UnixStream::connect(cli.dir.path().join("op.sock")).unwrap();
        socket.write_all(b"{\"v\":1,\"ask\":\"reload\"}\n").unwrap();
        socket.shutdown(std::net::Shutdown::Write).unwrap();
        let mut answer = String::new();
        socket.read_to_string(&mut answer).unwrap();
        serde_json::from_str::<Value>(&answer).unwrap()
    };
    let config = cli.data().join("config.toml");
    configure(&cli, "\"no\"");
    assert_eq!(ask()["error"], "bad_config");
    std::fs::write(&config, "[operator\n").unwrap();
    assert_eq!(ask()["error"], "bad_config");
    // Without the table there would be no socket: not what somebody who asks on it meant.
    std::fs::write(&config, "").unwrap();
    assert_eq!(ask()["error"], "bad_config");
    std::fs::remove_file(&config).unwrap();
    assert_eq!(ask()["error"], "bad_config");
    refused(&change(), "after a mistake");

    reload(&cli, false);
    assert_eq!(change().status, 200);
    drop(server);
    let said = String::from_utf8_lossy(&log.finish()).into_owned();
    assert_eq!(said.matches("operator: the server is look only").count(), 1, "{said}");
}

#[test]
fn a_backup_is_made_while_look_only() {
    let tool = std::env::var_os("FOTELA_BACKUP_TOOL_DIR").map(std::path::PathBuf::from);
    if !tool.is_some_and(|dir| dir.join("restic").is_file()) {
        eprintln!("no restic found: NOT TESTED");
        assert_ne!(
            std::env::var("FOTELA_TEST_BACKUP").as_deref(),
            Ok("works"),
            "no restic was found"
        );
        return;
    }
    let cli = library();
    let repo = cli.dir.path().join("repo");
    std::fs::create_dir(&repo).unwrap();
    let server = start(&cli);
    let anna = server.setup("anna", "Anna", PASSWORD);
    let cookie = [("Cookie", anna.as_str())];
    let folder = json!({ "dir": repo, "external": false, "password": PASSWORD }).to_string();
    assert_eq!(server.post("/api/backup/folder", &folder, &cookie).status, 200);
    reload(&cli, true);
    refused(&server.post("/api/backup/folder", &folder, &cookie), "another backup folder");
    assert_eq!(server.post("/api/backup/start", "{}", &cookie).status, 202);
    let backup = || cli.run(&["operator", "state", "--json"]).ok().json()["backup"].clone();
    until("the backup is not complete", || backup()["last_try"]["result"] == "complete");
    assert_eq!(server.post("/api/admin/verify", r#"{"full": true}"#, &cookie).status, 202);
    until("the verify did not end", || {
        server.request("/api/admin/jobs", &cookie).json()["last"]["verify"]["ok"] == true
    });
}

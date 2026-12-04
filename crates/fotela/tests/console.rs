//! The administrator's console routes of `fotela serve` (OpenSpec
//! `admin-console`), asked of the real binary. The test that makes a backup
//! needs restic; without it it says `NOT TESTED` (and fails when
//! `FOTELA_TEST_BACKUP=works`).

mod common;

use common::*;
use serde_json::{Value, json};
use std::ffi::OsStr;
use std::path::PathBuf;
use std::time::{Duration, Instant};

const PASSWORD: &str = "correct horse";
const TUNED: &str = "durable=0,password_memory_kib=64,password_passes=1";

fn restic() -> Option<PathBuf> {
    let dir = std::env::var_os("FOTELA_BACKUP_TOOL_DIR").map(PathBuf::from);
    let found = dir
        .map(|d| d.join(format!("restic{}", std::env::consts::EXE_SUFFIX)))
        .filter(|p| p.is_file());
    if found.is_none() {
        eprintln!("no restic found: NOT TESTED");
        assert!(
            std::env::var("FOTELA_TEST_BACKUP").as_deref() != Ok("works"),
            "no restic was found"
        );
    }
    found
}

fn start(cli: &Cli, args: &[&str]) -> Server {
    Server::start_plain_args(cli, args, &[("FOTELA_DEBUG_TUNING", OsStr::new(TUNED))]).0
}

fn text(reply: &Reply) -> String {
    String::from_utf8_lossy(&reply.body).into_owned()
}

#[track_caller]
fn until(what: &str, mut done: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(120);
    while !done() {
        assert!(Instant::now() < end, "{what}");
        std::thread::sleep(Duration::from_millis(25));
    }
}

fn get(server: &Server, path: &str, cookie: &str) -> Value {
    let reply = server.request(path, &[("Cookie", cookie)]);
    assert_eq!(reply.status, 200, "{path}: {}", text(&reply));
    reply.json()
}

#[test]
fn the_jobs_answer_holds_a_backup_while_it_runs_and_says_how_it_ended() {
    let Some(_) = restic() else { return };
    let cli = Cli::new();
    cli.write("a.jpg", &fotela_media::testkit::photo_jpeg(&Default::default(), 64, 32));
    cli.import().ok();
    let server = start(&cli, &[]);
    let admin = server.setup("anna", "Anna", PASSWORD);
    assert_eq!(get(&server, "/api/admin/jobs", &admin), json!({ "last": {} }));
    let repo = cli.dir.path().join("repo");
    std::fs::create_dir(&repo).unwrap();
    let body = json!({ "dir": repo, "external": false, "password": PASSWORD });
    let cookie = [("Cookie", admin.as_str())];
    assert_eq!(server.post("/api/backup/folder", &body.to_string(), &cookie).status, 200);

    assert_eq!(server.post("/api/backup/start", "{}", &cookie).status, 202);
    let first = get(&server, "/api/admin/jobs", &admin);
    let shown = first
        .get("running")
        .map(|r| r["kind"].clone())
        .or_else(|| first["last"].get("backup").map(|_| json!("backup")));
    assert_eq!(shown, Some(json!("backup")), "the backup runs or has run: {first}");

    until("the backup did not end", || {
        get(&server, "/api/backup", &admin).get("running").is_none()
    });
    // Once the backup says it ended, the desk is free: the next job may start.
    let jobs = get(&server, "/api/admin/jobs", &admin);
    assert!(jobs.get("running").is_none(), "{jobs}");
    let last = &jobs["last"]["backup"];
    assert_eq!(last["ok"], true, "{jobs}");
    assert_eq!(last["summary"], "complete; 0 problems", "{jobs}");
    assert!(last["started"].as_str().unwrap() <= last["finished"].as_str().unwrap());
    assert_eq!(
        server.post("/api/backup/start", "{}", &cookie).status,
        202,
        "a second backup starts"
    );
    until("the second backup did not end", || {
        get(&server, "/api/backup", &admin).get("running").is_none()
    });
}

/// Every `password` and `token` value in the account document: the hashes kept there.
fn hashes_in_account_document(cli: &Cli) -> Vec<String> {
    let text = std::fs::read_to_string(cli.data().join("meta/system/accounts.json")).unwrap();
    let doc: Value = serde_json::from_str(&text).unwrap();
    let mut found = Vec::new();
    for (list, key) in [("accounts", "password"), ("devices", "token")] {
        for entry in doc[list].as_array().unwrap() {
            found.push(entry[key].as_str().unwrap().to_owned());
        }
    }
    found
}

#[test]
fn the_server_answer_says_what_serve_holds_to_an_administrator_and_nothing_to_anyone_else() {
    const MEMBER_PASSWORD: &str = "battery staple";
    let cli = Cli::new();
    cli.import().ok();
    cli.run(&["library", "create", "trips"]).ok();
    let server = start(&cli, &[]);
    let admin = server.setup("anna", "Anna", PASSWORD);
    let person = json!({ "login": "ben", "name": "Ben", "role": "member", "password": MEMBER_PASSWORD });
    let made = server.post("/api/accounts", &person.to_string(), &[("Cookie", admin.as_str())]);
    assert_eq!(made.status, 201, "{}", text(&made));
    let member = server.login("ben", MEMBER_PASSWORD);
    let (member_token, _) = server.device_login("ben", MEMBER_PASSWORD, "phone");
    let (admin_token, _) = server.device_login("anna", PASSWORD, "laptop");

    let reply = server.request("/api/admin/server", &[("Cookie", admin.as_str())]);
    assert_eq!(reply.status, 200, "{}", text(&reply));
    assert_eq!(reply.header("cache-control"), Some("no-store"));
    let answer = reply.json();
    assert_eq!(answer["version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(answer["data_dir"], cli.data().to_str().unwrap());
    assert_eq!(answer["mode"], "plain");
    assert!(
        ["flock", "lease", "none"].contains(&answer["lock"].as_str().unwrap()),
        "{answer}"
    );
    assert_eq!(
        answer["listen"],
        json!({ "value": server.addr, "from": "flag" }),
        "--port 0 was given"
    );
    assert_eq!(answer["origins"], json!({ "value": [], "from": "default" }));
    assert_eq!(answer["trust_proxy"], json!({ "value": [], "from": "default" }));
    assert_eq!(answer["login"], "accounts");
    assert_eq!(answer["empty_trash"], false);
    assert!(answer["recovery"].is_array(), "{answer}");
    // Whether a helper is there depends on the machine; what is said of it does not.
    for helper in ["heif", "raw", "video", "backup"] {
        let said = &answer["helpers"][helper];
        assert!(
            said.is_null() || said.as_str().is_some_and(|s| !s.is_empty()),
            "{helper}: {said}"
        );
    }

    let body = text(&reply);
    let session_value = |cookie: &str| cookie.split_once('=').unwrap().1.to_owned();
    let mut secrets = vec![
        PASSWORD.to_owned(),
        MEMBER_PASSWORD.to_owned(),
        session_value(&admin),
        session_value(&member),
        admin_token.clone(),
        member_token.clone(),
    ];
    secrets.extend(hashes_in_account_document(&cli));
    assert_eq!(secrets.len(), 6 + 2 + 2, "two accounts and two devices");
    for secret in &secrets {
        assert!(!body.contains(secret.as_str()), "the answer holds {secret:?}");
        assert!(!reply.headers.iter().any(|(_, v)| v.contains(secret.as_str())));
    }

    // The administrator's device token is the administrator; a member and nobody are not.
    let by_token = |token: &str| {
        let bearer = format!("Bearer {token}");
        server.bare("GET", "/api/admin/server", &[("Authorization", bearer.as_str())], None)
    };
    let admin_device = by_token(&admin_token);
    assert_eq!((admin_device.status, admin_device.json()), (200, answer.clone()));
    for (who, refused) in [
        (
            "a member",
            server.request("/api/admin/server", &[("Cookie", member.as_str())]),
        ),
        ("a member's device", by_token(&member_token)),
    ] {
        assert_eq!(refused.status, 403, "{who}");
        assert_eq!(
            refused.json(),
            json!({ "error": "not allowed", "code": "not_allowed" }),
            "{who}"
        );
    }
    assert_eq!(server.request("/api/admin/server", &[]).status, 401);

    // Per library, what `fotela status` says, but the journal segments, which the index does not hold.
    drop(server);
    let status = cli.run(&["status", "--json"]).ok().json();
    let mut expected = status["libraries"].clone();
    for library in expected.as_array_mut().unwrap() {
        library.as_object_mut().unwrap().remove("journal_segments");
    }
    assert_eq!(answer["libraries"], expected);
    assert_eq!(answer["libraries"][0]["slug"], "family");
    assert!(answer["libraries"][0]["assets"].as_u64().unwrap() > 0, "{answer}");
}

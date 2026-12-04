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

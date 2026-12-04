//! Maintenance from the page (OpenSpec `admin-console`, D7): a verify run
//! as a job of `fotela serve`'s desk, asked of the real binary.

mod common;

use common::*;
use serde_json::{Value, json};
use std::ffi::OsStr;
use std::time::{Duration, Instant};

const PASSWORD: &str = "correct horse";
const TUNED: &str = "durable=0,password_memory_kib=64,password_passes=1";

fn start(cli: &Cli, env: &[(&str, &OsStr)]) -> Server {
    let mut all = vec![("FOTELA_DEBUG_TUNING", OsStr::new(TUNED))];
    all.extend_from_slice(env);
    Server::start_plain_args(cli, &[], &all).0
}

fn text(reply: &Reply) -> String {
    String::from_utf8_lossy(&reply.body).into_owned()
}

fn error_of(reply: &Reply) -> String {
    reply.json()["error"].as_str().unwrap_or_default().to_owned()
}

#[track_caller]
fn until(what: &str, mut done: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(120);
    while !done() {
        assert!(Instant::now() < end, "{what}");
        std::thread::sleep(Duration::from_millis(25));
    }
}

fn jobs(server: &Server, cookie: &str) -> Value {
    let reply = server.request("/api/admin/jobs", &[("Cookie", cookie)]);
    assert_eq!(reply.status, 200, "{}", text(&reply));
    reply.json()
}

fn verify(server: &Server, cookie: &str, full: bool) -> Reply {
    let body = json!({ "full": full }).to_string();
    server.post("/api/admin/verify", &body, &[("Cookie", cookie)])
}

/// How the last job of `kind` ended, once nothing runs.
fn ended(server: &Server, cookie: &str, kind: &str) -> Value {
    until("the job to end", || jobs(server, cookie).get("running").is_none());
    jobs(server, cookie)["last"][kind].clone()
}

/// One byte in the middle of the first original changed; its locator.
fn damage_an_original(cli: &Cli) -> String {
    let name = cli
        .files("originals/family")
        .into_iter()
        .find(|f| !f.starts_with('.'))
        .unwrap();
    let path = cli.data().join("originals/family").join(&name);
    let mut bytes = std::fs::read(&path).unwrap();
    let middle = bytes.len() / 2;
    bytes[middle] ^= 0xff;
    std::fs::write(&path, bytes).unwrap();
    format!("p:{name}")
}

#[test]
fn a_verify_from_the_page_finds_what_fotela_verify_finds_a_damaged_original_among_it() {
    let cli = Cli::new();
    cli.import().ok();
    let damaged = damage_an_original(&cli);
    let server = start(&cli, &[]);
    let admin = server.setup("anna", "Anna", PASSWORD);

    let mut page = Vec::new();
    for full in [false, true] {
        let begun = verify(&server, &admin, full);
        assert_eq!(begun.status, 202, "{}", text(&begun));
        assert_eq!(begun.json(), json!({}));
        page.push(ended(&server, &admin, "verify"));
    }
    let full = &page[1];
    assert_eq!(full["ok"], false, "{full}");
    let found = full["findings"].as_array().unwrap();
    assert!(
        found
            .iter()
            .any(|f| f["level"] == "error" && f["kind"] == "hash-mismatch" && f["subject"] == damaged.as_str()),
        "{full}"
    );
    drop(server);

    // The command line on the same data, the same day: the same findings and summary.
    for (said, args) in page.iter().zip([vec!["verify"], vec!["verify", "--full"]]) {
        let run = cli.run(&args);
        assert_eq!(run.code, if said["ok"] == true { 0 } else { 1 }, "{}", run.stderr);
        assert_eq!(run.stdout.lines().last(), said["summary"].as_str(), "{args:?}");
        let mut args = args.clone();
        args.push("--json");
        let report = cli.run(&args).json();
        let level = |l: &str, issues: &Value| -> Vec<Value> {
            (issues.as_array().unwrap().iter())
                .map(|i| {
                    let mut i = i.clone();
                    i["level"] = l.into();
                    i
                })
                .collect()
        };
        let mut expected = level("error", &report["errors"]);
        expected.extend(level("warning", &report["warnings"]));
        let shown = said.get("findings").cloned().unwrap_or(json!([]));
        assert_eq!(shown, Value::from(expected), "{args:?}");
    }
}

#[test]
fn while_a_verify_runs_a_second_one_and_a_change_are_409_naming_it_and_a_bad_body_is_400() {
    let cli = Cli::new();
    cli.import().ok();
    // The first part read waits: the verify runs that long at least.
    let server = start(&cli, &[("FOTELA_FAILPOINT", OsStr::new("verify.part@1:pause=3000"))]);
    let admin = server.setup("anna", "Anna", PASSWORD);
    for (body, expected) in [
        ("{}", "\"full\" is missing"),
        (r#"{"full": 1}"#, "\"full\" is not true or false"),
        (r#"{"full": true, "library": "family"}"#, "unknown key \"library\""),
    ] {
        let reply = server.post("/api/admin/verify", body, &[("Cookie", &admin)]);
        assert_eq!((reply.status, error_of(&reply).as_str()), (400, expected));
    }
    assert_eq!(jobs(&server, &admin), json!({ "last": {} }), "nothing ran");

    assert_eq!(verify(&server, &admin, true).status, 202);
    let running = jobs(&server, &admin)["running"].clone();
    assert_eq!(running["kind"], "verify", "{running}");
    let refused = verify(&server, &admin, false);
    assert_eq!((refused.status, error_of(&refused).as_str()), (409, "a verify is running"));
    let body = json!({ "slug": "pets" }).to_string();
    let refused = server.post("/api/admin/libraries", &body, &[("Cookie", &admin)]);
    assert_eq!((refused.status, error_of(&refused).as_str()), (409, "a verify is running"));
    assert_eq!(ended(&server, &admin, "verify")["ok"], true);
    assert_eq!(verify(&server, &admin, false).status, 202, "the desk is free again");
}

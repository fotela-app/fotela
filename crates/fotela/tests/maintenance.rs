//! Maintenance from the page (OpenSpec `admin-console`, D7, U2 and U6): a
//! verify and the emptying of the trash run as jobs of `fotela serve`'s desk,
//! asked of the real binary. The tests with a backup folder need restic;
//! without it they say `NOT TESTED` (and fail when `FOTELA_TEST_BACKUP=works`).

use crate::common;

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

// ---- Emptying the trash ---------------------------------------------------------------------

/// What has been in the trash this long is emptied, and the daily emptying
/// runs from the start and every fifth of a second.
fn emptying(retention_s: u64) -> String {
    format!("{TUNED},trash_empty_first_ms=0,trash_empty_every_ms=200,trash_retention_s={retention_s}")
}

const NOTHING: &str = "; nothing is deleted for good until a backup is complete";

/// Put `ids` in the trash of `family` with the command line.
fn trash(cli: &Cli, ids: &[String]) {
    let mut args = vec!["trash", "add"];
    args.extend(ids.iter().map(String::as_str));
    args.extend(["--library", "family"]);
    cli.run(&args).ok();
}

fn ids(cli: &Cli) -> Vec<String> {
    cli.assets().into_iter().map(|(id, _)| id).collect()
}

/// The ids in the trash of `family`, as the page lists them.
fn trashed(server: &Server, cookie: &str) -> Vec<String> {
    let reply = server.request("/api/v1/libraries/family/trash?limit=1000", &[("Cookie", cookie)]);
    assert_eq!(reply.status, 200, "{}", text(&reply));
    let items = reply.json()["items"].as_array().unwrap().clone();
    let mut ids: Vec<String> = items.iter().map(|i| i["id"].as_str().unwrap().to_owned()).collect();
    ids.sort();
    ids
}

fn empty(server: &Server, cookie: &str, password: &str) -> Reply {
    let body = json!({ "password": password }).to_string();
    server.post("/api/admin/trash/empty", &body, &[("Cookie", cookie)])
}

fn plan(server: &Server, cookie: &str) -> Value {
    let reply = server.request("/api/admin/trash", &[("Cookie", cookie)]);
    assert_eq!(reply.status, 200, "{}", text(&reply));
    reply.json()
}

fn backup_set(cli: &Cli) -> PathBuf {
    let repo = cli.dir.path().join("backup");
    std::fs::create_dir(&repo).unwrap();
    let repo = repo.canonicalize().unwrap();
    cli.run(&["backup", "set", repo.to_str().unwrap()]).ok();
    repo
}

/// Make a backup from the page and wait for it to end; what `GET /api/backup` says of it.
fn back_up(server: &Server, cookie: &str) -> Value {
    let started = server.post("/api/backup/start", "{}", &[("Cookie", cookie)]);
    assert_eq!(started.status, 202, "{}", text(&started));
    let status = || server.request("/api/backup", &[("Cookie", cookie)]).json();
    until("the backup to end", || status().get("running").is_none());
    status()["last"].clone()
}

#[test]
fn the_page_is_shown_what_emptying_removes_and_emptying_removes_only_what_has_been_in_the_trash_long_enough() {
    let cli = Cli::new();
    cli.import().ok();
    let all = ids(&cli);
    let (old, recent) = (all[..3].to_vec(), all[3].clone());
    trash(&cli, &old);
    // In the trash longer than the 5 seconds tuned, by a second and more.
    std::thread::sleep(Duration::from_secs(6));
    trash(&cli, std::slice::from_ref(&recent));
    let tuning = format!("{TUNED},trash_retention_s=5");
    let server = start(&cli, &[("FOTELA_DEBUG_TUNING", OsStr::new(&tuning))]);
    let admin = server.setup("anna", "Anna", PASSWORD);

    let shown = plan(&server, &admin);
    assert_eq!(shown["older_than_s"], 5, "{shown}");
    let family = &shown["libraries"][0];
    assert_eq!(
        (&family["slug"], &family["assets"], &family["leftovers"]),
        (&json!("family"), &json!(3), &json!(0))
    );
    assert!(family["bytes"].as_u64().unwrap() > 0, "{shown}");
    assert!(shown.get("refused").is_none(), "no backup folder is set up: {shown}");

    for (body, expected) in [
        ("{}", "\"password\" is missing"),
        (r#"{"password": 1}"#, "\"password\" is not a string"),
        (r#"{"password": "x", "older_than_s": 0}"#, "unknown key \"older_than_s\""),
    ] {
        let reply = server.post("/api/admin/trash/empty", body, &[("Cookie", &admin)]);
        assert_eq!((reply.status, error_of(&reply).as_str()), (400, expected));
    }
    let wrong = empty(&server, &admin, "not the password");
    assert_eq!((wrong.status, error_of(&wrong).as_str()), (403, "the password is wrong"));
    assert_eq!(wrong.json()["code"], "wrong_current");
    assert_eq!(trashed(&server, &admin).len(), 4, "nothing was emptied");
    assert_eq!(jobs(&server, &admin), json!({ "last": {} }), "nothing ran");

    let begun = empty(&server, &admin, PASSWORD);
    assert_eq!((begun.status, begun.json()), (202, json!({})), "{}", text(&begun));
    let ended = ended(&server, &admin, "trash");
    assert_eq!(ended["ok"], true, "{ended}");
    assert!(ended["summary"].as_str().unwrap().starts_with("3 purged ("), "{ended}");
    assert_eq!(
        trashed(&server, &admin),
        std::slice::from_ref(&recent),
        "the one trashed since is still in the trash"
    );
    drop(server);
    let mut left = ids(&cli);
    left.sort();
    let mut expected: Vec<String> = all.iter().filter(|id| !old.contains(id)).cloned().collect();
    expected.sort();
    assert_eq!(left, expected);
    let runs = cli.files("meta/family/trash");
    assert_eq!(runs.len(), 1, "{runs:?}");
}

#[test]
fn without_an_account_or_under_no_login_the_trash_is_not_emptied_from_the_page_and_the_answer_names_fotela_trash_empty() {
    for args in [vec![], vec!["--no-login"]] {
        let cli = Cli::new();
        cli.import().ok();
        trash(&cli, &ids(&cli));
        if !args.is_empty() {
            cli.run_with_input(&["account", "create", "anna", "--admin"], &format!("{PASSWORD}\n"))
                .ok();
        }
        let tuning = emptying(0);
        let env = [("FOTELA_DEBUG_TUNING", OsStr::new(&tuning))];
        let server = Server::start_plain_args(&cli, &args, &env).0;
        let refused = empty(&server, "", PASSWORD);
        assert_eq!(
            (refused.status, error_of(&refused).as_str()),
            (
                403,
                "log in to empty the trash; without a login, stop the server and run \
                 `fotela trash empty --library <slug> --apply`"
            ),
            "{args:?}"
        );
        drop(server);
        assert_eq!(cli.assets().len(), 12, "{args:?}");
        assert!(cli.files("meta/family/trash").is_empty(), "{args:?}");
    }
}

#[test]
fn while_the_trash_is_emptied_every_other_job_and_change_is_409_naming_it_and_while_a_verify_runs_emptying_is() {
    let cli = Cli::new();
    cli.import().ok();
    trash(&cli, &ids(&cli));
    // The emptying waits once its record is written: it runs that long at least.
    let tuning = format!("{TUNED},trash_retention_s=0");
    let server = start(
        &cli,
        &[
            ("FOTELA_DEBUG_TUNING", OsStr::new(&tuning)),
            ("FOTELA_FAILPOINT", OsStr::new("trash.run_written:pause=3000")),
        ],
    );
    let admin = server.setup("anna", "Anna", PASSWORD);
    assert_eq!(empty(&server, &admin, PASSWORD).status, 202);
    assert_eq!(jobs(&server, &admin)["running"]["kind"], "trash");
    for reply in [
        empty(&server, &admin, PASSWORD),
        verify(&server, &admin, false),
        server.post("/api/admin/libraries", r#"{"slug": "pets"}"#, &[("Cookie", &admin)]),
    ] {
        assert_eq!((reply.status, error_of(&reply).as_str()), (409, "the trash is being emptied"));
    }
    assert!(
        jobs(&server, &admin).get("running").is_some(),
        "the emptying ended before the others were asked: nothing was shown"
    );
    assert_eq!(ended(&server, &admin, "trash")["ok"], true);
    drop(server);
    assert!(cli.assets().is_empty());

    let cli = Cli::new();
    cli.import().ok();
    trash(&cli, &ids(&cli));
    let server = start(
        &cli,
        &[
            ("FOTELA_DEBUG_TUNING", OsStr::new(&tuning)),
            ("FOTELA_FAILPOINT", OsStr::new("verify.part@1:pause=3000")),
        ],
    );
    let admin = server.setup("anna", "Anna", PASSWORD);
    assert_eq!(verify(&server, &admin, true).status, 202);
    let refused = empty(&server, &admin, PASSWORD);
    assert_eq!((refused.status, error_of(&refused).as_str()), (409, "a verify is running"));
    assert_eq!(ended(&server, &admin, "verify")["ok"], true);
    drop(server);
    assert!(cli.files("meta/family/trash").is_empty());
    assert_eq!(cli.assets().len(), 12);
}

#[test]
fn the_daily_emptying_does_not_run_during_a_scan_and_empties_once_it_has_ended() {
    let cli = Cli::new();
    cli.import().ok();
    let all = ids(&cli);
    trash(&cli, &all);
    // The first round comes two seconds in, while the scan started before it
    // waits five on its first sidecar.
    let tuning = format!("batch_files=4,{TUNED},trash_empty_first_ms=2000,trash_empty_every_ms=200,trash_retention_s=0");
    let (server, captured) = Server::start_captured(
        &cli,
        &["--empty-trash"],
        &[
            ("FOTELA_DEBUG_TUNING", OsStr::new(&tuning)),
            ("FOTELA_FAILPOINT", OsStr::new("scan.sidecar_one@1:pause=5000")),
        ],
    );
    let admin = server.setup("anna", "Anna", PASSWORD);
    let body = json!({ "slug": "trips", "external_root": cli.src(), "password": PASSWORD });
    let made = server.post("/api/admin/libraries", &body.to_string(), &[("Cookie", &admin)]);
    assert_eq!(made.status, 201, "{}", text(&made));
    let scan = server.post("/api/admin/libraries/trips/scan", r#"{"full": false}"#, &[("Cookie", &admin)]);
    assert_eq!(scan.status, 202, "{}", text(&scan));
    assert_eq!(
        trashed(&server, &admin).len(),
        12,
        "emptied before the scan began: the server started too slowly"
    );

    until("the daily round to find the desk taken", || {
        captured.has_said("trash: not emptied now, a scan of trips is running")
    });
    let scanned = ended(&server, &admin, "scan");
    assert_eq!(scanned["ok"], true, "{scanned}");
    until("the trash to be emptied after the scan", || {
        trashed(&server, &admin).is_empty()
    });
    let emptied = ended(&server, &admin, "trash");
    assert_eq!(emptied["ok"], true, "{emptied}");
    assert!(emptied["summary"].as_str().unwrap().starts_with("12 purged ("), "{emptied}");
    let (began, scan_ended) = (emptied["started"].as_str().unwrap(), scanned["finished"].as_str().unwrap());
    assert!(
        began >= scan_ended,
        "the emptying began at {began}, before the scan ended at {scan_ended}"
    );
    drop(server);
    let said = String::from_utf8_lossy(&captured.finish()).into_owned();
    assert_eq!(
        said.matches("trash: not emptied now").count(),
        1,
        "said once while the desk stays taken: {said}"
    );
}

#[test]
fn while_a_backup_folder_is_set_up_and_no_backup_has_been_made_neither_emptying_removes_anything_until_one_is() {
    let Some(_) = restic() else { return };
    let cli = Cli::new();
    cli.import().ok();
    trash(&cli, &ids(&cli));
    let repo = backup_set(&cli);
    let not_yet = format!("no backup has been made in {} yet{NOTHING}", repo.display());

    // The daily emptying.
    let tuning = emptying(0);
    let env = [("FOTELA_DEBUG_TUNING", OsStr::new(&tuning))];
    let (server, captured) = Server::start_captured(&cli, &["--empty-trash"], &env);
    until("the daily round to say why it emptied nothing", || {
        captured.has_said("trash: nothing more was emptied: ")
    });
    drop(server);
    let said = String::from_utf8_lossy(&captured.finish()).into_owned();
    assert!(said.contains(NOTHING), "{said}");
    assert!(!said.contains("trash family: purged"), "{said}");
    assert_eq!(cli.assets().len(), 12);

    // The page's, until a backup is made.
    let tuning = format!("{TUNED},trash_retention_s=0");
    let server = start(&cli, &[("FOTELA_DEBUG_TUNING", OsStr::new(&tuning))]);
    let admin = server.setup("anna", "Anna", PASSWORD);
    until("the backup folder to be looked at", || {
        plan(&server, &admin)["refused"] == not_yet.as_str()
    });
    let refused = empty(&server, &admin, PASSWORD);
    assert_eq!((refused.status, error_of(&refused)), (409, not_yet.clone()));
    assert_eq!(jobs(&server, &admin), json!({ "last": {} }), "nothing ran");
    assert_eq!(trashed(&server, &admin).len(), 12);

    assert_eq!(back_up(&server, &admin)["complete"], true);
    assert!(plan(&server, &admin).get("refused").is_none());
    assert_eq!(empty(&server, &admin, PASSWORD).status, 202);
    assert_eq!(ended(&server, &admin, "trash")["ok"], true);
    assert!(trashed(&server, &admin).is_empty());
}

#[test]
fn a_daily_round_kept_from_emptying_is_recorded_once_while_the_reason_holds_and_empties_soon_after_a_complete_backup() {
    let Some(_) = restic() else { return };
    let cli = Cli::new();
    cli.import().ok();
    trash(&cli, &ids(&cli));
    let repo = backup_set(&cli);
    let said_why = format!(
        "trash: nothing more was emptied: no backup has been made in {} yet{NOTHING}",
        repo.display()
    );

    // Every fifth of a second: within the hour.
    let tuning = emptying(0);
    let env = [("FOTELA_DEBUG_TUNING", OsStr::new(&tuning))];
    let (server, captured) = Server::start_captured(&cli, &["--empty-trash"], &env);
    let admin = server.setup("anna", "Anna", PASSWORD);
    until("the daily round to say why it emptied nothing", || {
        captured.has_said(&said_why)
    });
    let first = jobs(&server, &admin)["last"]["trash"].clone();
    assert_eq!(first["ok"], false, "{first}");
    // Several rounds later, still the same reason: the round recorded is the first.
    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!(jobs(&server, &admin)["last"]["trash"], first);

    assert_eq!(back_up(&server, &admin)["complete"], true);
    until("the daily round to empty the trash", || {
        jobs(&server, &admin)["last"]["trash"]["ok"] == true
    });
    assert!(trashed(&server, &admin).is_empty());
    drop(server);
    let said = String::from_utf8_lossy(&captured.finish()).into_owned();
    assert_eq!(said.matches(&said_why).count(), 1, "said once: {said}");
}

#[test]
fn an_incomplete_backup_keeps_both_emptyings_from_removing_anything_right_after_it_and_after_a_restart() {
    let Some(_) = restic() else { return };
    let cli = Cli::new();
    cli.import().ok();
    let lost = cli
        .files("originals/family")
        .into_iter()
        .find(|f| !f.starts_with('.'))
        .unwrap();
    std::fs::remove_file(cli.data().join("originals/family").join(lost)).unwrap();
    trash(&cli, &ids(&cli));
    let repo = backup_set(&cli);
    let incomplete = |last: &Value| {
        format!(
            "the newest backup in {}, of {}, is incomplete{NOTHING}",
            repo.display(),
            last["time"].as_str().unwrap()
        )
    };

    let tuning = format!("{TUNED},trash_retention_s=0");
    let server = start(&cli, &[("FOTELA_DEBUG_TUNING", OsStr::new(&tuning))]);
    let admin = server.setup("anna", "Anna", PASSWORD);
    let last = back_up(&server, &admin);
    assert_eq!(last["complete"], false, "{last}");
    let why = incomplete(&last);
    assert_eq!(plan(&server, &admin)["refused"], why.as_str());
    let refused = empty(&server, &admin, PASSWORD);
    assert_eq!((refused.status, error_of(&refused)), (409, why));
    drop(server);

    // After a restart, the newest backup is what the folder holds.
    let tuning = emptying(0);
    let env = [("FOTELA_DEBUG_TUNING", OsStr::new(&tuning))];
    let (server, captured) = Server::start_captured(&cli, &["--empty-trash"], &env);
    let cookie = server.login("anna", PASSWORD);
    let last = || server.request("/api/backup", &[("Cookie", &cookie)]).json()["last"].clone();
    until("the newest backup to be found", || last().get("time").is_some());
    let why = incomplete(&last());
    until("the daily round to say why it emptied nothing", || captured.has_said(&why));
    let refused = empty(&server, &cookie, PASSWORD);
    assert_eq!((refused.status, error_of(&refused)), (409, why.clone()));
    let round = jobs(&server, &cookie)["last"]["trash"].clone();
    assert_eq!(round["ok"], false, "{round}");
    assert_eq!(
        round["summary"],
        format!("nothing more was emptied: {why}").as_str(),
        "{round}"
    );
    drop(server);
    assert_eq!(cli.assets().len(), 12);
    assert!(cli.files("meta/family/trash").is_empty());
}

#[test]
fn a_build_without_restic_and_a_backup_folder_set_up_removes_nothing_and_says_why() {
    let Some(_) = restic() else { return };
    let cli = Cli::new();
    cli.import().ok();
    trash(&cli, &ids(&cli));
    let repo = backup_set(&cli);
    let why = format!(
        "a backup folder is set up ({}) but this build came without restic, so no backup can be known to be complete{NOTHING}",
        repo.display()
    );
    let none = cli.dir.path().join("no-tool");
    std::fs::create_dir(&none).unwrap();
    let tuning = emptying(0);
    let env = [
        ("FOTELA_DEBUG_TUNING", OsStr::new(&tuning)),
        ("FOTELA_BACKUP_TOOL_DIR", none.as_os_str()),
    ];
    let (server, captured) = Server::start_captured(&cli, &["--empty-trash"], &env);
    let admin = server.setup("anna", "Anna", PASSWORD);
    until("the daily round to say why it emptied nothing", || captured.has_said(&why));
    assert_eq!(plan(&server, &admin)["refused"], why.as_str());
    let refused = empty(&server, &admin, PASSWORD);
    assert_eq!((refused.status, error_of(&refused)), (409, why));
    drop(server);
    assert_eq!(cli.assets().len(), 12);
}

#[test]
fn a_backup_that_failed_after_a_complete_one_keeps_both_emptyings_from_removing_anything_until_one_is_made() {
    let Some(_) = restic() else { return };
    let cli = Cli::new();
    cli.import().ok();
    trash(&cli, &ids(&cli));
    let repo = backup_set(&cli);
    let tuning = format!("{TUNED},trash_retention_s=0");
    let server = start(&cli, &[("FOTELA_DEBUG_TUNING", OsStr::new(&tuning))]);
    let admin = server.setup("anna", "Anna", PASSWORD);
    assert_eq!(back_up(&server, &admin)["complete"], true);
    assert!(plan(&server, &admin).get("refused").is_none());

    // The folder goes away (a share that is not mounted): the next backup fails.
    let away = cli.dir.path().join("backup-away");
    std::fs::rename(&repo, &away).unwrap();
    let started = server.post("/api/backup/start", "{}", &[("Cookie", &admin)]);
    assert_eq!(started.status, 202, "{}", text(&started));
    let status = || server.request("/api/backup", &[("Cookie", &admin)]).json();
    until("the backup to fail", || status().get("failed").is_some());
    let failed = status()["failed"]["message"].as_str().unwrap().to_owned();
    let why = format!("the latest backup in {} failed: {failed}{NOTHING}", repo.display());
    assert_eq!(plan(&server, &admin)["refused"], why.as_str());
    let refused = empty(&server, &admin, PASSWORD);
    assert_eq!((refused.status, error_of(&refused)), (409, why));
    assert_eq!(trashed(&server, &admin).len(), 12);

    // Back in place, a complete backup lifts it.
    std::fs::rename(&away, &repo).unwrap();
    assert_eq!(back_up(&server, &admin)["complete"], true);
    assert!(plan(&server, &admin).get("refused").is_none());
    assert_eq!(empty(&server, &admin, PASSWORD).status, 202);
    assert_eq!(ended(&server, &admin, "trash")["ok"], true);
    assert!(trashed(&server, &admin).is_empty());
}

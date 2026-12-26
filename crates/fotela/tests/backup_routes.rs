//! The administrator's backup routes of `fotela serve`: who may ask, that the
//! account's password comes first, that the folder is looked at only after it,
//! and that the backup password is in no answer. The tests that go past the
//! check for restic need it; without it they say `NOT TESTED` (and fail when
//! `FOTELA_TEST_BACKUP=works`). The ones that never reach restic always run.

use crate::common;

use common::*;
use fotela_store::DocScope;
use serde_json::{Value, json};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const PASSWORD: &str = "correct horse";
const MEMBER_PASSWORD: &str = "battery staple";
/// Distinctive, so that finding it in an output means something.
const BACKUP_PASSWORD: &str = "zq7-heron-lantern-4491";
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

/// A running server with the administrator `anna`; her cookie.
fn with_admin(cli: &Cli) -> (Server, String) {
    let server = start(cli, &[]);
    let cookie = server.setup("anna", "Anna", PASSWORD);
    (server, cookie)
}

fn folder(server: &Server, cookie: &str, dir: &Path, external: bool, password: &str, backup: Option<&str>) -> Reply {
    let mut body = json!({ "dir": dir, "external": external, "password": password });
    if let Some(backup) = backup {
        body["backup_password"] = backup.into();
    }
    server.post("/api/backup/folder", &body.to_string(), &[("Cookie", cookie)])
}

fn status(server: &Server, cookie: &str) -> Value {
    let reply = server.request("/api/backup", &[("Cookie", cookie)]);
    assert_eq!(reply.status, 200, "{}", String::from_utf8_lossy(&reply.body));
    reply.json()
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

/// The names in a folder, for knowing it was left alone.
fn names(dir: &Path) -> Vec<String> {
    let mut found: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    found.sort();
    found
}

/// Create a member; the cookie of the member and a device token of the member.
fn member(server: &Server, admin: &str) -> (String, String) {
    let body = json!({ "login": "ben", "name": "Ben", "role": "member", "password": MEMBER_PASSWORD });
    let reply = server.post("/api/v1/accounts", &body.to_string(), &[("Cookie", admin)]);
    assert_eq!(reply.status, 201, "{}", text(&reply));
    let cookie = server.login("ben", MEMBER_PASSWORD);
    let (token, _) = server.device_login("ben", MEMBER_PASSWORD, "phone");
    (cookie, token)
}

fn empty_folder(cli: &Cli, name: &str) -> PathBuf {
    let dir = cli.dir.path().join(name);
    std::fs::create_dir(&dir).unwrap();
    dir
}

#[test]
fn a_member_nobody_and_a_device_of_a_member_are_refused_on_every_backup_route() {
    let cli = Cli::new();
    let (server, admin) = with_admin(&cli);
    let (cookie, token) = member(&server, &admin);
    let bearer = format!("Bearer {token}");
    let target = empty_folder(&cli, "target");
    let body = json!({ "dir": target, "external": false, "password": PASSWORD }).to_string();
    let copy = json!({ "backup_id": "x", "dir": target, "password": PASSWORD }).to_string();
    for (method, path, body) in [
        ("GET", "/api/backup", String::new()),
        ("POST", "/api/backup/start", "{}".to_owned()),
        ("POST", "/api/backup/folder", body),
        ("GET", "/api/backup/backups", String::new()),
        ("GET", "/api/backup/look", String::new()),
        ("POST", "/api/backup/look", json!({ "full": false }).to_string()),
        ("POST", "/api/backup/put-back", json!({ "look_id": "x" }).to_string()),
        ("POST", "/api/backup/copy", copy),
    ] {
        let by = |extra: &[(&str, &str)]| {
            if method == "GET" {
                server.request(path, extra)
            } else {
                server.post(path, &body, extra)
            }
        };
        assert_eq!(by(&[]).status, 401, "{method} {path} by nobody");
        assert_eq!(by(&[("Cookie", &cookie)]).status, 403, "{method} {path} by a member");
        let device = if method == "GET" {
            server.bare(method, path, &[("Authorization", &bearer)], None)
        } else {
            server.bare(method, path, &[("Authorization", &bearer)], Some(&body))
        };
        assert_eq!(device.status, 403, "{method} {path} by a member's device: {}", text(&device));
    }
    assert!(names(&target).is_empty());
    assert!(!cli.data().join("backup.json").exists());
}

#[test]
fn a_wrong_account_password_is_forbidden_before_the_folder_is_looked_at() {
    let cli = Cli::new();
    let (server, admin) = with_admin(&cli);
    let existing = empty_folder(&cli, "existing");
    let nowhere = cli.dir.path().join("nowhere");
    let data = cli.data();
    let asked = vec![nowhere.clone(), existing.clone(), data.clone()];
    #[cfg(unix)]
    let forbidden = {
        use std::os::unix::fs::PermissionsExt;
        let dir = empty_folder(&cli, "forbidden");
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o000)).unwrap();
        dir
    };
    #[cfg(unix)]
    let asked = [asked, vec![forbidden.clone()]].concat();
    let before = names(&data);
    let mut answers = Vec::new();
    for dir in &asked {
        let reply = folder(&server, &admin, dir, false, "not her password", None);
        answers.push((reply.status, reply.json()));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&forbidden, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    assert_eq!(answers[0].0, 403, "{answers:?}");
    assert!(answers.iter().all(|a| a == &answers[0]), "{answers:?}");
    assert!(!nowhere.exists());
    assert!(names(&existing).is_empty());
    assert_eq!(names(&data), before);
    assert!(!data.join("backup.json").exists());
}

#[test]
fn guessing_the_account_password_through_the_folder_route_is_slowed_after_five() {
    let cli = Cli::new();
    let (server, admin) = with_admin(&cli);
    let target = empty_folder(&cli, "target");
    for n in 0..5 {
        let reply = folder(&server, &admin, &target, false, "wrong", None);
        assert_eq!(reply.status, 403, "attempt {n}: {}", text(&reply));
    }
    let slowed = folder(&server, &admin, &target, false, "wrong", None);
    assert_eq!(slowed.status, 429, "{}", text(&slowed));
    assert!(slowed.header("retry-after").is_some());
    // Even the right password waits its turn.
    assert_eq!(folder(&server, &admin, &target, false, PASSWORD, None).status, 429);
    assert!(names(&target).is_empty());
    assert!(!cli.data().join("backup.json").exists());
}

#[test]
fn without_an_account_or_under_no_login_the_folder_cannot_be_set_and_a_start_says_no_folder_is_set() {
    for args in [vec![], vec!["--no-login"]] {
        let cli = Cli::new();
        let server = start(&cli, &args);
        let target = empty_folder(&cli, "target");
        let body = json!({ "dir": target, "external": false, "password": PASSWORD }).to_string();
        let reply = server.post("/api/backup/folder", &body, &[]);
        assert_eq!(reply.status, 403, "{args:?}: {}", text(&reply));
        assert_eq!(error_of(&reply), "log in to set the backup folder");
        assert!(names(&target).is_empty());
        assert!(!cli.data().join("backup.json").exists());
        assert_eq!(status(&server, "")["settable"], false);
        // Nothing is set, so a start has no folder (or, without restic, no tool).
        let started = server.post("/api/backup/start", "{}", &[]);
        assert!(matches!(started.status, 409 | 503), "{args:?}: {}", text(&started));
    }
}

#[test]
fn with_a_folder_already_set_a_start_works_without_an_account_and_under_no_login() {
    let Some(_) = restic() else { return };
    for args in [vec![], vec!["--no-login"]] {
        let cli = Cli::new();
        cli.import().ok();
        let repo = empty_folder(&cli, "repo");
        cli.run(&["backup", "set", repo.to_str().unwrap()]).ok();
        let server = start(&cli, &args);
        let reply = server.post("/api/backup/start", "{}", &[]);
        assert_eq!(reply.status, 202, "{args:?}: {}", text(&reply));
        until("the backup did not end", || status(&server, "").get("running").is_none());
        assert_eq!(status(&server, "")["last"]["complete"], true);
    }
}

#[test]
fn a_request_that_cannot_be_read_is_refused_without_repeating_what_it_said() {
    let cli = Cli::new();
    let (server, admin) = with_admin(&cli);
    let secret = "a-secret-nobody-should-see";
    // Absolute on this platform, so that each body is refused for what is wrong with it.
    let x = cli.dir.path().join("x");
    let cases = [
        "not json".to_owned(),
        "[]".to_owned(),
        json!({}).to_string(),
        json!({ "dir": x, "external": false, "password": PASSWORD, "more": secret }).to_string(),
        json!({ "dir": 5, "external": false, "password": PASSWORD }).to_string(),
        json!({ "dir": x, "external": "yes", "password": PASSWORD }).to_string(),
        json!({ "dir": x, "external": false, "password": secret.len() }).to_string(),
        json!({ "dir": "", "external": false, "password": PASSWORD }).to_string(),
        json!({ "dir": secret, "external": false, "password": PASSWORD }).to_string(),
        json!({ "dir": x, "external": false, "password": PASSWORD, "backup_password": "short" }).to_string(),
        json!({ "dir": x, "external": false, "password": PASSWORD, "backup_password": "" }).to_string(),
        json!({ "dir": x, "external": false, "password": PASSWORD, "backup_password": 12345678 }).to_string(),
    ];
    for body in cases {
        let reply = server.post("/api/backup/folder", &body, &[("Cookie", &admin)]);
        assert_eq!(reply.status, 400, "{body}: {}", text(&reply));
        assert!(!text(&reply).contains(secret), "{body}: {}", text(&reply));
        assert!(!text(&reply).contains("short"), "{body}: {}", text(&reply));
    }
    // The wrong account password was never asked about.
    let reply = folder(&server, &admin, &x, false, "wrong", None);
    assert_eq!(reply.status, 403);
}

#[test]
fn a_folder_that_is_refused_is_a_400_with_the_reason_and_nothing_is_recorded() {
    if restic().is_none() {
        return;
    }
    let cli = Cli::new();
    let (server, admin) = with_admin(&cli);
    let full = empty_folder(&cli, "full");
    std::fs::write(full.join("something"), b"x").unwrap();
    let nowhere = cli.dir.path().join("nowhere");
    for (dir, said) in [
        (&full, "not empty"),
        (&nowhere, "not a folder"),
        (&cli.data(), "must not contain"),
    ] {
        let reply = folder(&server, &admin, dir, false, PASSWORD, None);
        assert_eq!(reply.status, 400, "{}", text(&reply));
        assert!(error_of(&reply).contains(said), "{}", text(&reply));
        assert!(!error_of(&reply).contains(PASSWORD));
    }
    assert!(!nowhere.exists());
    assert_eq!(names(&full), ["something"]);
    assert!(!cli.data().join("backup.json").exists());
    assert!(status(&server, &admin).get("dir").is_none());
}

#[test]
fn a_build_without_restic_answers_503_on_the_folder_once_the_password_is_right() {
    let cli = Cli::new();
    let none = empty_folder(&cli, "no-tool");
    let (server, _) = Server::start_plain_args(
        &cli,
        &[],
        &[
            ("FOTELA_DEBUG_TUNING", OsStr::new(TUNED)),
            ("FOTELA_BACKUP_TOOL_DIR", none.as_os_str()),
        ],
    );
    let admin = server.setup("anna", "Anna", PASSWORD);
    let target = empty_folder(&cli, "target");
    assert_eq!(folder(&server, &admin, &target, false, "wrong", None).status, 403);
    let reply = folder(&server, &admin, &target, false, PASSWORD, None);
    assert_eq!(reply.status, 503, "{}", text(&reply));
    assert_eq!(error_of(&reply), "this build came without restic");
    assert!(names(&target).is_empty());
}

/// Every place the backup password might be seen, collected as a test goes.
#[derive(Default)]
struct Seen(Vec<String>);

impl Seen {
    fn of(&mut self, reply: Reply) -> Reply {
        let headers: Vec<String> = reply.headers.iter().map(|(n, v)| format!("{n}: {v}")).collect();
        self.0.push(format!("{}\n{}", headers.join("\n"), text(&reply)));
        reply
    }

    fn assert_none_has(&self, password: &str) {
        for seen in &self.0 {
            assert!(!seen.contains(password), "the backup password was answered: {seen}");
        }
    }
}

#[test]
fn a_folder_is_set_a_backup_made_and_shown_and_the_backup_password_is_in_no_answer_and_no_output() {
    let Some(_) = restic() else { return };
    let cli = Cli::new();
    cli.import().ok();
    let tuning = OsStr::new(TUNED);
    let (server, captured) = Server::start_captured(&cli, &[], &[("FOTELA_DEBUG_TUNING", tuning)]);
    let admin = server.setup("anna", "Anna", PASSWORD);
    let mut seen = Seen::default();
    let repo = empty_folder(&cli, "plain");
    let canonical = |p: &Path| std::fs::canonicalize(p).unwrap().to_str().unwrap().to_owned();

    // Without a backup password.
    let reply = seen.of(folder(&server, &admin, &repo, false, PASSWORD, None));
    assert_eq!(reply.status, 200, "{}", text(&reply));
    let now = reply.json();
    assert_eq!(
        (&now["dir"], &now["password"], &now["external"]),
        (&json!(canonical(&repo)), &json!(false), &json!(false))
    );
    assert_eq!(now["supported"], true);
    assert_eq!(now["settable"], true);
    assert_eq!(
        seen.of(server.post("/api/backup/start", "{}", &[("Cookie", &admin)])).status,
        202
    );
    until("the backup did not end", || status(&server, &admin).get("running").is_none());
    let done = status(&server, &admin);
    assert_eq!(done["last"]["complete"], true, "{done:#}");
    assert!(done.get("failed").is_none());

    // Another folder, with a backup password: what was known of the first is forgotten.
    let locked = empty_folder(&cli, "locked");
    let short = folder(&server, &admin, &locked, false, PASSWORD, Some("short"));
    assert_eq!(short.status, 400);
    let reply = seen.of(folder(&server, &admin, &locked, false, PASSWORD, Some(BACKUP_PASSWORD)));
    assert_eq!(reply.status, 200, "{}", text(&reply));
    let now = seen.of(server.request("/api/backup", &[("Cookie", &admin)])).json();
    assert_eq!((&now["dir"], &now["password"]), (&json!(canonical(&locked)), &json!(true)));
    assert!(now.get("last").is_none() && now.get("failed").is_none(), "{now:#}");
    assert_eq!(
        seen.of(server.post("/api/backup/start", "{}", &[("Cookie", &admin)])).status,
        202
    );
    until("the backup did not end", || status(&server, &admin).get("running").is_none());
    let done = seen.of(server.request("/api/backup", &[("Cookie", &admin)])).json();
    assert_eq!(done["last"]["complete"], true, "{done:#}");
    assert_eq!(done["last"]["problem_count"], 0);

    // The wrong backup password for the backup that is there.
    let reply = seen.of(folder(
        &server,
        &admin,
        &locked,
        false,
        PASSWORD,
        Some("wrong-backup-password"),
    ));
    assert_eq!(reply.status, 400, "{}", text(&reply));
    assert_eq!(error_of(&reply), "the backup password is wrong");
    assert_eq!(status(&server, &admin)["dir"], json!(canonical(&locked)));
    assert_eq!(status(&server, &admin)["last"]["complete"], true);
    seen.assert_none_has(BACKUP_PASSWORD);

    drop(server);
    let output = String::from_utf8_lossy(&captured.finish()).into_owned();
    assert!(!output.contains(BACKUP_PASSWORD), "{output}");
    assert!(!output.contains(PASSWORD), "{output}");
    let document = cli.document(&cli.data(), DocScope::Instance, "backup.json");
    assert!(document.contains(BACKUP_PASSWORD));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(cli.data().join("backup.json"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    }
}

#[test]
fn setting_the_same_folder_again_keeps_its_password_and_another_folder_never_gets_it() {
    let Some(tool) = restic() else { return };
    let cli = Cli::new();
    let (server, admin) = with_admin(&cli);
    let repo = empty_folder(&cli, "repo");
    assert_eq!(
        folder(&server, &admin, &repo, false, PASSWORD, Some(BACKUP_PASSWORD)).status,
        200
    );
    // Only `external` changes: nothing is typed again.
    let reply = folder(&server, &admin, &repo, true, PASSWORD, None);
    assert_eq!(reply.status, 200, "{}", text(&reply));
    let now = reply.json();
    assert_eq!((&now["password"], &now["external"]), (&json!(true), &json!(true)));
    let document = cli.document(&cli.data(), DocScope::Instance, "backup.json");
    assert!(document.contains(BACKUP_PASSWORD));
    // A repository of another folder with the same password is not opened with the recorded one.
    let other = empty_folder(&cli, "other");
    let init = std::process::Command::new(&tool)
        .args(["init", "--repo"])
        .arg(&other)
        .env("RESTIC_PASSWORD", BACKUP_PASSWORD)
        .output()
        .unwrap();
    assert!(init.status.success());
    let reply = folder(&server, &admin, &other, false, PASSWORD, None);
    assert_eq!(reply.status, 400, "{}", text(&reply));
    assert_eq!(error_of(&reply), "this backup has a password, and none was given");
    assert_eq!(
        status(&server, &admin)["dir"],
        json!(std::fs::canonicalize(&repo).unwrap().to_str().unwrap())
    );
}

#[test]
fn backup_set_on_the_command_line_keeps_the_recorded_password_when_only_external_changes() {
    let Some(_) = restic() else { return };
    let cli = Cli::new();
    let repo = empty_folder(&cli, "repo");
    let dir = repo.to_str().unwrap();
    cli.run_with_input(&["backup", "set", dir, "--password-stdin"], &format!("{BACKUP_PASSWORD}\n"))
        .ok();
    cli.run(&["backup", "set", dir, "--external"]).ok();
    let shown = cli.run(&["backup", "status", "--json"]).ok().json();
    assert_eq!((&shown["password"], &shown["external"]), (&json!(true), &json!(true)));
    let document = cli.document(&cli.data(), DocScope::Instance, "backup.json");
    assert!(document.contains(BACKUP_PASSWORD));
}

/// `n` more assets of about a megabyte that does not compress.
fn add_big(cli: &Cli, n: u32) {
    use fotela_media::testkit::{JpegSpec, jpeg};
    let mut x = 88172645463325252u64;
    for i in 0..n {
        let noise: Vec<u8> = (0..1_000_000)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                (x >> 32) as u8
            })
            .collect();
        let mut bytes = jpeg(&JpegSpec {
            date_time_original: Some("2021:01:02 03:04:05"),
            payload: format!("big {i}").as_bytes(),
            ..Default::default()
        });
        bytes.extend_from_slice(&noise);
        cli.write(&format!("big/{i}.jpg"), &bytes);
    }
    cli.import().ok();
}

#[test]
fn while_a_backup_runs_a_second_start_and_a_new_folder_are_409_and_nothing_changes() {
    let Some(_) = restic() else { return };
    let cli = Cli::new();
    cli.import().ok();
    add_big(&cli, 60);
    let (server, admin) = with_admin(&cli);
    let repo = empty_folder(&cli, "repo");
    let other = empty_folder(&cli, "other");
    assert_eq!(folder(&server, &admin, &repo, false, PASSWORD, None).status, 200);
    let cookie = [("Cookie", admin.as_str())];
    assert_eq!(server.post("/api/backup/start", "{}", &cookie).status, 202);
    let second = server.post("/api/backup/start", "{}", &cookie);
    assert_eq!(second.status, 409, "{}", text(&second));
    assert_eq!(error_of(&second), "a backup is running");
    let moved = folder(&server, &admin, &other, false, PASSWORD, None);
    assert_eq!(moved.status, 409, "{}", text(&moved));
    assert_eq!(error_of(&moved), "a backup is running");
    assert!(names(&other).is_empty());
    until("the backup did not end", || status(&server, &admin).get("running").is_none());
    assert_eq!(status(&server, &admin)["last"]["complete"], true);
    assert_eq!(
        status(&server, &admin)["dir"],
        json!(std::fs::canonicalize(&repo).unwrap().to_str().unwrap())
    );
}

/// A stand-in restic whose `init` takes its time.
#[cfg(unix)]
#[test]
fn while_a_folder_is_being_set_a_start_and_another_folder_are_409_and_the_server_goes_on_writing() {
    use std::os::unix::fs::PermissionsExt;
    let cli = Cli::new();
    cli.import().ok();
    let tool = empty_folder(&cli, "tool");
    let script = "#!/bin/sh\nif [ \"$1\" = version ]; then echo '{\"version\":\"0.20.0\"}'; exit 0; fi\nexec /bin/sleep 3\n";
    std::fs::write(tool.join("restic"), script).unwrap();
    std::fs::set_permissions(tool.join("restic"), std::fs::Permissions::from_mode(0o755)).unwrap();
    let env = [
        ("FOTELA_DEBUG_TUNING", OsStr::new(TUNED)),
        ("FOTELA_BACKUP_TOOL_DIR", tool.as_os_str()),
    ];
    let (server, _) = Server::start_plain_args(&cli, &[], &env);
    let admin = server.setup("anna", "Anna", PASSWORD);
    let (one, two) = (empty_folder(&cli, "one"), empty_folder(&cli, "two"));
    let asset = cli.assets()[0].0.clone();
    std::thread::scope(|scope| {
        let setting = scope.spawn(|| folder(&server, &admin, &one, false, PASSWORD, None));
        let start = || server.post("/api/backup/start", "{}", &[("Cookie", &admin)]);
        until("the folder was not being set", || {
            error_of(&start()) == "the backup folder is being set"
        });
        let second = folder(&server, &admin, &two, false, PASSWORD, None);
        assert_eq!(
            (second.status, error_of(&second).as_str()),
            (409, "the backup folder is being set")
        );
        let body = format!(
            "{{\"op_id\":\"01JDXM00000000000000000001\",\"op\":\"favorite.set\",\"args\":{{\"assets\":[\"{asset}\"],\"value\":true}}}}"
        );
        let written = server.post("/api/v1/libraries/family/ops", &body, &[("Cookie", &admin)]);
        assert_eq!(written.status, 200, "{}", text(&written));
        // The stand-in makes no repository, so the folder is refused in the end, and the flag is gone.
        assert_eq!(setting.join().unwrap().status, 400);
        assert_eq!(error_of(&start()), "no backup folder is set");
    });
}

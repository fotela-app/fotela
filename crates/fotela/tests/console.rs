//! The administrator's console routes of `fotela serve` (OpenSpec
//! `admin-console`), asked of the real binary. The two tests that make a
//! backup (one to hold a job while a change is asked) need restic; without it
//! they say `NOT TESTED` (and fail when `FOTELA_TEST_BACKUP=works`).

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

// ---- Watched folders from the page ----------------------------------------------------------

/// Small times for the watcher, and cheap password hashes.
const WATCHING: &str =
    "durable=0,password_memory_kib=64,password_passes=1,watch_settle_ms=150,watch_scan_every_ms=300,watch_batch_files=4";

fn serve_watching(cli: &Cli, args: &[&str], env: &[(&str, &OsStr)]) -> Server {
    let mut all = vec![("FOTELA_DEBUG_TUNING", OsStr::new(WATCHING))];
    all.extend_from_slice(env);
    Server::start_plain_args(cli, args, &all).0
}

/// An empty folder beside the data directory, by the name the server records.
fn folder_of(cli: &Cli, name: &str) -> PathBuf {
    let dir = cli.dir.path().join(name);
    std::fs::create_dir_all(&dir).unwrap();
    dir.canonicalize().unwrap()
}

fn picture(n: u32) -> Vec<u8> {
    let date = format!("2021:03:{:02} 09:00:00", 1 + n % 28);
    fotela_media::testkit::jpeg(&fotela_media::testkit::JpegSpec {
        date_time_original: Some(&date),
        payload: format!("dropped {n}").as_bytes(),
        ..Default::default()
    })
}

fn add(server: &Server, cookie: &str, dir: &std::path::Path, delete_after_import: bool, password: &str) -> Reply {
    let body = json!({ "dir": dir, "library": "family", "delete_after_import": delete_after_import, "password": password });
    server.post("/api/admin/watch", &body.to_string(), &[("Cookie", cookie)])
}

fn turn(server: &Server, cookie: &str, dir: &std::path::Path, delete_after_import: bool, password: Option<&str>) -> Reply {
    let mut body = json!({ "dir": dir, "delete_after_import": delete_after_import });
    if let Some(password) = password {
        body["password"] = password.into();
    }
    server.post("/api/admin/watch/change", &body.to_string(), &[("Cookie", cookie)])
}

fn remove(server: &Server, cookie: &str, dir: &std::path::Path) -> Reply {
    let body = json!({ "dir": dir });
    server.post("/api/admin/watch/remove", &body.to_string(), &[("Cookie", cookie)])
}

fn error_of(reply: &Reply) -> String {
    reply.json()["error"].as_str().unwrap_or_default().to_owned()
}

/// The watched folders as `GET /api/watch` lists them.
fn watched(server: &Server, cookie: &str) -> Vec<String> {
    let answer = get(server, "/api/watch", cookie);
    (answer["folders"].as_array().unwrap().iter())
        .map(|f| f["dir"].as_str().unwrap().to_owned())
        .collect()
}

fn names_on_timeline(server: &Server, cookie: &str) -> Vec<String> {
    let timeline = get(server, "/api/v1/libraries/family/timeline?limit=500", cookie);
    let mut names: Vec<String> = (timeline["items"].as_array().unwrap().iter())
        .map(|i| i["name"].as_str().unwrap().to_owned())
        .collect();
    names.sort();
    names
}

fn text_of(dir: &std::path::Path) -> String {
    dir.to_str().unwrap().to_owned()
}

#[test]
fn a_folder_added_from_the_page_is_imported_from_without_a_restart_one_removed_is_not_and_the_session_lives_on() {
    let cli = Cli::new();
    let (phone, camera) = (folder_of(&cli, "phone"), folder_of(&cli, "camera"));
    let server = serve_watching(&cli, &[], &[]);
    let admin = server.setup("anna", "Anna", PASSWORD);
    assert_eq!(get(&server, "/api/watch", &admin), json!({ "folders": [] }));

    let added = add(&server, &admin, &phone, false, PASSWORD);
    assert_eq!(added.status, 201, "{}", text(&added));
    assert_eq!(
        added.json(),
        json!({ "dir": text_of(&phone), "library": "family", "delete_after_import": false })
    );
    assert_eq!(add(&server, &admin, &camera, false, PASSWORD).status, 201);
    until("both folders to be watched", || watched(&server, &admin).len() == 2);
    std::fs::write(phone.join("IMG_1.jpg"), picture(1)).unwrap();
    until("the photo from the folder added", || {
        names_on_timeline(&server, &admin) == ["IMG_1.jpg"]
    });

    let removed = remove(&server, &admin, &camera);
    assert_eq!(removed.status, 204, "{}", text(&removed));
    assert!(removed.body.is_empty());
    until("the camera to leave", || watched(&server, &admin) == [text_of(&phone)]);
    std::fs::write(camera.join("IMG_2.jpg"), picture(2)).unwrap();
    // Written after, in the folder that stays: once it is in, a look has
    // gone by that would have taken the other one too.
    std::fs::write(phone.join("IMG_3.jpg"), picture(3)).unwrap();
    until("the photo written after", || {
        names_on_timeline(&server, &admin).contains(&"IMG_3.jpg".to_owned())
    });
    assert_eq!(names_on_timeline(&server, &admin), ["IMG_1.jpg", "IMG_3.jpg"]);
    assert!(camera.join("IMG_2.jpg").is_file());

    // The session that made both changes is the one that reads now.
    assert_eq!(server.request("/api/admin/server", &[("Cookie", &admin)]).status, 200);
    let recorded = std::fs::read_to_string(cli.data().join("watch.json")).unwrap();
    assert!(
        recorded.contains(&text_of(&phone)) && !recorded.contains(&text_of(&camera)),
        "{recorded}"
    );
}

#[test]
fn turning_deletion_on_from_the_page_asks_the_password_and_takes_effect_without_a_restart() {
    let cli = Cli::new();
    let phone = folder_of(&cli, "phone");
    let server = serve_watching(&cli, &[], &[]);
    let admin = server.setup("anna", "Anna", PASSWORD);
    assert_eq!(add(&server, &admin, &phone, false, PASSWORD).status, 201);
    std::fs::write(phone.join("IMG_1.jpg"), picture(1)).unwrap();
    until("the first photo", || names_on_timeline(&server, &admin) == ["IMG_1.jpg"]);

    let unasked = turn(&server, &admin, &phone, true, None);
    assert_eq!(
        (unasked.status, error_of(&unasked).as_str()),
        (400, "\"password\" is missing")
    );
    let on = turn(&server, &admin, &phone, true, Some(PASSWORD));
    assert_eq!(on.status, 200, "{}", text(&on));
    assert_eq!(on.json()["delete_after_import"], true);
    until("the switch in the status", || {
        get(&server, "/api/watch", &admin)["folders"][0]["delete_after_import"] == true
    });
    std::fs::write(phone.join("IMG_2.jpg"), picture(2)).unwrap();
    until("the second photo, removed once in", || {
        names_on_timeline(&server, &admin).len() == 2 && !phone.join("IMG_2.jpg").exists()
    });
    assert!(phone.join("IMG_1.jpg").is_file(), "a file dealt with before stays");

    // Turning it off asks nothing.
    let off = turn(&server, &admin, &phone, false, None);
    assert_eq!(off.status, 200, "{}", text(&off));
    until("the switch off in the status", || {
        get(&server, "/api/watch", &admin)["folders"][0]["delete_after_import"] == false
    });
    std::fs::write(phone.join("IMG_3.jpg"), picture(3)).unwrap();
    until("the third photo", || names_on_timeline(&server, &admin).len() == 3);
    assert!(phone.join("IMG_3.jpg").is_file());
}

#[test]
fn a_wrong_password_is_403_leaves_watch_json_alone_and_counts_toward_the_login_throttle() {
    let cli = Cli::new();
    let phone = folder_of(&cli, "phone");
    let server = serve_watching(&cli, &[], &[]);
    let admin = server.setup("anna", "Anna", PASSWORD);
    let doc = cli.data().join("watch.json");
    for n in 0..4 {
        let reply = add(&server, &admin, &phone, false, "not her password");
        assert_eq!(
            (reply.status, error_of(&reply).as_str()),
            (403, "the password is wrong"),
            "attempt {n}"
        );
    }
    let reply = turn(&server, &admin, &phone, true, Some("not her password"));
    assert_eq!((reply.status, error_of(&reply).as_str()), (403, "the password is wrong"));
    assert!(!doc.exists(), "watch.json was written");
    // Five wrong passwords from this address for anna: her login waits now.
    let login = json!({ "login": "anna", "password": PASSWORD }).to_string();
    let slowed = server.post("/api/v1/session", &login, &[]);
    assert_eq!(slowed.status, 429, "{}", text(&slowed));
    assert_eq!(add(&server, &admin, &phone, false, PASSWORD).status, 429);
    assert!(!doc.exists());
}

#[test]
fn without_an_account_or_under_no_login_a_folder_cannot_be_added_or_deletion_turned_on_but_both_can_be_undone() {
    for args in [vec![], vec!["--no-login"]] {
        let cli = Cli::new();
        if !args.is_empty() {
            cli.run_with_input(&["account", "create", "anna", "--admin"], &format!("{PASSWORD}\n"))
                .ok();
        }
        let (phone, camera) = (folder_of(&cli, "phone"), folder_of(&cli, "camera"));
        cli.run(&[
            "watch",
            "add",
            phone.to_str().unwrap(),
            "--library",
            "family",
            "--delete-after-import",
        ])
        .ok();
        let doc = cli.data().join("watch.json");
        let before = std::fs::read(&doc).unwrap();
        let server = serve_watching(&cli, &args, &[]);

        let added = add(&server, "", &camera, false, PASSWORD);
        assert_eq!(
            (added.status, error_of(&added).as_str()),
            (403, "log in to add a watched folder"),
            "{args:?}"
        );
        let on = turn(&server, "", &phone, true, Some(PASSWORD));
        assert_eq!(
            (on.status, error_of(&on).as_str()),
            (403, "log in to have files deleted after import"),
            "{args:?}"
        );
        assert_eq!(std::fs::read(&doc).unwrap(), before, "{args:?}");

        assert_eq!(turn(&server, "", &phone, false, None).status, 200, "{args:?}");
        assert_eq!(remove(&server, "", &phone).status, 204, "{args:?}");
        until("the folder to leave", || watched(&server, "").is_empty());
    }
}

#[test]
fn what_cannot_be_watched_is_400_with_the_reason_a_broken_watch_json_is_500_and_the_writer_goes_on() {
    let cli = Cli::new();
    cli.import().ok();
    let server = serve_watching(&cli, &[], &[]);
    let admin = server.setup("anna", "Anna", PASSWORD);
    let phone = folder_of(&cli, "phone");
    let nowhere = cli.dir.path().join("nowhere");
    for (reply, why) in [
        (
            add(&server, &admin, &nowhere, false, PASSWORD),
            format!("{}: not a folder that can be read", nowhere.display()),
        ),
        (
            add(&server, &admin, &cli.data(), false, PASSWORD),
            "the watched folder and the data directory must not contain one another".to_owned(),
        ),
        (
            remove(&server, &admin, &phone),
            format!("{} is not a watched folder", phone.display()),
        ),
        (
            turn(&server, &admin, &phone, false, None),
            format!("{} is not a watched folder", phone.display()),
        ),
    ] {
        assert_eq!((reply.status, error_of(&reply)), (400, why));
    }
    let relative = server.post(
        "/api/admin/watch/remove",
        &json!({ "dir": "phone" }).to_string(),
        &[("Cookie", &admin)],
    );
    assert_eq!(
        (relative.status, error_of(&relative).as_str()),
        (400, "\"dir\" must be an absolute path")
    );
    let first = add(&server, &admin, &phone, false, PASSWORD);
    assert_eq!(first.status, 201, "{}", text(&first));
    let again = add(&server, &admin, &phone, false, PASSWORD);
    assert_eq!(
        (again.status, error_of(&again)),
        (400, format!("{} is already watched", phone.display()))
    );

    // Damaged by hand while the server runs: the change says why, and the writer goes on.
    std::fs::write(cli.data().join("watch.json"), b"{ not json").unwrap();
    let broken = remove(&server, &admin, &phone);
    assert_eq!(broken.status, 500, "{}", text(&broken));
    assert!(
        error_of(&broken).starts_with("watch.json cannot be read"),
        "{}",
        text(&broken)
    );
    let asset = cli.assets()[0].0.clone();
    let favourite = json!({
        "op_id": "01JDXM00000000000000000002",
        "op": "favorite.set",
        "args": { "assets": [asset], "value": true },
    });
    let written = server.post("/api/v1/libraries/family/ops", &favourite.to_string(), &[("Cookie", &admin)]);
    assert_eq!(written.status, 200, "{}", text(&written));
}

#[test]
fn a_change_while_a_job_runs_is_409_naming_the_job_and_writes_nothing() {
    let Some(_) = restic() else { return };
    let cli = Cli::new();
    cli.write("a.jpg", &fotela_media::testkit::photo_jpeg(&Default::default(), 64, 32));
    cli.import().ok();
    let phone = folder_of(&cli, "phone");
    cli.run(&["watch", "add", phone.to_str().unwrap(), "--library", "family"])
        .ok();
    let doc = cli.data().join("watch.json");
    let before = std::fs::read(&doc).unwrap();
    // The backup waits on the writer thread once its cut is taken: it runs for that long at least.
    let server = serve_watching(&cli, &[], &[("FOTELA_FAILPOINT", OsStr::new("backup.cut_taken:pause=3000"))]);
    let admin = server.setup("anna", "Anna", PASSWORD);
    let repo = folder_of(&cli, "repo");
    let body = json!({ "dir": repo, "external": false, "password": PASSWORD });
    let cookie = [("Cookie", admin.as_str())];
    assert_eq!(server.post("/api/backup/folder", &body.to_string(), &cookie).status, 200);
    assert_eq!(server.post("/api/backup/start", "{}", &cookie).status, 202);

    let camera = folder_of(&cli, "camera");
    for reply in [
        add(&server, &admin, &camera, false, PASSWORD),
        turn(&server, &admin, &phone, true, Some(PASSWORD)),
        remove(&server, &admin, &phone),
    ] {
        assert_eq!((reply.status, error_of(&reply).as_str()), (409, "a backup is running"));
    }
    assert!(
        get(&server, "/api/admin/jobs", &admin).get("running").is_some(),
        "the backup ended before the changes were asked: nothing was shown"
    );
    assert_eq!(std::fs::read(&doc).unwrap(), before);
    until("the backup to end", || {
        get(&server, "/api/admin/jobs", &admin).get("running").is_none()
    });
    assert_eq!(add(&server, &admin, &camera, false, PASSWORD).status, 201);
}

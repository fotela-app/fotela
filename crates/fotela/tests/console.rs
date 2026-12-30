//! The administrator's console routes of `fotela serve` (OpenSpec
//! `admin-console`), asked of the real binary. The two tests that make a
//! backup (one to hold a job while a change is asked) need restic; without it
//! they say `NOT TESTED` (and fail when `FOTELA_TEST_BACKUP=works`).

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
    let made = server.post("/api/v1/accounts", &person.to_string(), &[("Cookie", admin.as_str())]);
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
        json!({ "value": server.addr, "from": "flag", "flag": "--port" }),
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
    assert_eq!(admin_device.status, 200);
    assert_eq!(steady(admin_device.json()), steady(answer.clone()));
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

/// An answer without what changes from one request to the next: the resources and the uptime.
fn steady(mut answer: Value) -> Value {
    let object = answer.as_object_mut().unwrap();
    object.remove("resources").expect("resources");
    object.remove("uptime_seconds").expect("uptime_seconds");
    answer
}

/// Whether `value` is a whole number of bytes (or of something else) that JSON carries exactly.
fn whole(value: &Value) -> bool {
    value.as_u64().is_some()
}

#[test]
fn the_server_resources_say_the_machine_the_server_s_share_of_it_and_its_storage() {
    let cli = Cli::new();
    cli.import().ok();
    cli.run(&["library", "create", "trips"]).ok();
    let shoebox = cli.dir.path().join("shoebox");
    std::fs::create_dir(&shoebox).unwrap();
    std::fs::write(
        shoebox.join("a.jpg"),
        fotela_media::testkit::photo_jpeg(&Default::default(), 64, 32),
    )
    .unwrap();
    cli.run(&["library", "create", "shoebox", "--external", shoebox.to_str().unwrap()])
        .ok();
    cli.run(&["scan", "--library", "shoebox"]).ok();
    let server = start(&cli, &[]);
    let admin = server.setup("anna", "Anna", PASSWORD);

    let answer = get(&server, "/api/v1/server", &admin);
    let keys = |v: &Value| v.as_object().unwrap().keys().cloned().collect::<Vec<_>>();
    assert_eq!(keys(&answer), ["libraries", "resources", "uptime_seconds", "version"]);
    assert_eq!(answer["version"], env!("CARGO_PKG_VERSION"));
    assert!(whole(&answer["uptime_seconds"]), "{answer}");
    let r = &answer["resources"];
    let mut expected_keys = [
        "cpu_cores",
        "load_average",
        "process_cpu_percent",
        "memory_total",
        "memory_available",
        "process_memory",
        "disk_total",
        "disk_available",
        "originals_bytes",
        "thumbnails_bytes",
        "index_bytes",
    ];
    expected_keys.sort();
    assert_eq!(keys(r), expected_keys);
    assert!(r["cpu_cores"].as_u64().unwrap() >= 1, "{r}");
    let load = &r["load_average"];
    if cfg!(windows) {
        assert!(load.is_null(), "Windows has no load average: {r}");
    } else {
        let three = load.as_array().unwrap();
        assert!(
            three.len() == 3 && three.iter().all(|n| n.as_f64().is_some_and(|n| n >= 0.0)),
            "{r}"
        );
    }
    for (part, of) in [("memory_available", "memory_total"), ("disk_available", "disk_total")] {
        assert!(whole(&r[part]) && whole(&r[of]), "{r}");
        assert!(
            r[of].as_u64().unwrap() > 0 && r[part].as_u64() <= r[of].as_u64(),
            "{part} of {of}: {r}"
        );
    }
    assert!(r["process_memory"].as_u64().is_some_and(|m| m > 0), "{r}");
    // The originals the data directory holds: the external library's file is not among them.
    let libraries = answer["libraries"].as_array().unwrap();
    let bytes_of = |slug: &str| {
        libraries.iter().find(|l| l["slug"] == slug).unwrap()["bytes"]
            .as_u64()
            .unwrap()
    };
    assert!(bytes_of("shoebox") > 0 && bytes_of("family") > 0, "{answer}");
    assert_eq!(r["originals_bytes"].as_u64(), Some(bytes_of("family") + bytes_of("trips")));

    // The caches are measured once the server starts, and the second sample makes a rate.
    let mut later = answer.clone();
    until("the caches were not measured, or the CPU never sampled twice", || {
        later = get(&server, "/api/v1/server", &admin);
        !later["resources"]["index_bytes"].is_null() && !later["resources"]["process_cpu_percent"].is_null()
    });
    let r = &later["resources"];
    assert!(r["index_bytes"].as_u64().is_some_and(|n| n > 0), "{r}");
    assert!(whole(&r["thumbnails_bytes"]), "{r}");
    let cpu = r["process_cpu_percent"].as_f64().unwrap();
    assert!((0.0..=100.0).contains(&cpu), "{r}");

    // The console's answer has the same resources and libraries.
    let console = get(&server, "/api/admin/server", &admin);
    assert_eq!(keys(&console["resources"]), expected_keys);
    assert_eq!(console["libraries"], later["libraries"]);
    assert!(whole(&console["uptime_seconds"]), "{console}");
}

#[test]
fn the_server_resources_go_to_an_administrator_s_page_or_device_alone_and_hold_no_path_or_secret() {
    const MEMBER_PASSWORD: &str = "battery staple";
    let cli = Cli::new();
    cli.import().ok();
    let server = start(&cli, &[]);
    let admin = server.setup("anna", "Anna", PASSWORD);
    let person = json!({ "login": "ben", "name": "Ben", "role": "member", "password": MEMBER_PASSWORD });
    assert_eq!(
        server
            .post("/api/v1/accounts", &person.to_string(), &[("Cookie", admin.as_str())])
            .status,
        201
    );
    let member = server.login("ben", MEMBER_PASSWORD);
    let (member_token, _) = server.device_login("ben", MEMBER_PASSWORD, "phone");
    let (admin_token, _) = server.device_login("anna", PASSWORD, "phone");
    let by_token = |token: &str| {
        let bearer = format!("Bearer {token}");
        server.bare("GET", "/api/v1/server", &[("Authorization", bearer.as_str())], None)
    };

    let page = server.request("/api/v1/server", &[("Cookie", admin.as_str())]);
    let device = by_token(&admin_token);
    for reply in [&page, &device] {
        assert_eq!(reply.status, 200, "{}", text(reply));
        assert_eq!(reply.header("cache-control"), Some("no-store"));
        let body = text(reply);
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
        for secret in &secrets {
            assert!(!body.contains(secret.as_str()), "the answer holds {secret:?}");
        }
        let data_dir = serde_json::to_string(cli.data().to_str().unwrap()).unwrap();
        assert!(
            !body.contains(data_dir.trim_matches('"')),
            "the answer holds the data directory: {body}"
        );
    }
    assert_eq!(page.json()["libraries"], device.json()["libraries"]);

    for (who, refused) in [
        ("a member", server.request("/api/v1/server", &[("Cookie", member.as_str())])),
        ("a member's device", by_token(&member_token)),
    ] {
        assert_eq!(refused.status, 403, "{who}");
        assert_eq!(
            refused.json(),
            json!({ "error": "not allowed", "code": "not_allowed" }),
            "{who}"
        );
    }
    assert_eq!(server.request("/api/v1/server", &[]).status, 401, "nobody");
    assert_eq!(by_token("not-a-token").status, 401, "a token the server never issued");
    let supported = server.request("/api/v1", &[]).json();
    assert!(
        supported["features"].as_array().unwrap().contains(&json!("server")),
        "{supported}"
    );
}

#[test]
fn without_accounts_the_server_resources_answer_whoever_reaches_this_computer() {
    let cli = Cli::new();
    cli.import().ok();
    let server = start(&cli, &[]);
    let reply = server.request("/api/v1/server", &[]);
    assert_eq!(reply.status, 200, "{}", text(&reply));
    assert_eq!(reply.json()["libraries"][0]["slug"], "family");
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
    // Parsed: on Windows the file's JSON doubles each backslash.
    let recorded = std::fs::read_to_string(cli.data().join("watch.json")).unwrap();
    let recorded: serde_json::Value = serde_json::from_str(&recorded).unwrap();
    let dirs: Vec<&str> = recorded["folders"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["dir"].as_str().unwrap())
        .collect();
    assert_eq!(dirs, [text_of(&phone)], "{recorded}");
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

/// `disk/pics/drop` watched without the delete switch, and the external
/// library `trips` over `mnt/pics` while `mnt` was a folder of its own; `mnt`
/// a link to `disk` since, while the server runs: deletion is not turned on
/// in a folder of the library, and turning it off is never refused.
#[cfg(unix)]
#[test]
fn deletion_is_not_turned_on_from_the_page_in_a_folder_that_lies_inside_an_external_library_now() {
    let cli = Cli::new();
    let (mnt, disk) = (folder_of(&cli, "mnt"), folder_of(&cli, "disk"));
    std::fs::create_dir_all(mnt.join("pics")).unwrap();
    std::fs::create_dir_all(disk.join("pics/drop")).unwrap();
    let pics = text_of(&mnt.join("pics"));
    cli.run(&["library", "create", "trips", "--external", &pics]).ok();
    let drop = disk.join("pics/drop");
    let server = serve_watching(&cli, &[], &[]);
    let admin = server.setup("anna", "Anna", PASSWORD);
    assert_eq!(add(&server, &admin, &drop, false, PASSWORD).status, 201);
    std::fs::rename(&mnt, cli.dir.path().join("old")).unwrap();
    std::os::unix::fs::symlink(&disk, &mnt).unwrap();
    let before = std::fs::read(cli.data().join("watch.json")).unwrap();

    let on = turn(&server, &admin, &drop, true, Some(PASSWORD));
    assert_eq!(
        (on.status, error_of(&on)),
        (
            400,
            format!("{} overlaps the folder of the external library trips", text_of(&drop))
        )
    );
    assert_eq!(std::fs::read(cli.data().join("watch.json")).unwrap(), before);
    let off = turn(&server, &admin, &drop, false, None);
    assert_eq!(off.status, 200, "{}", text(&off));
}

#[test]
fn a_wrong_password_is_403_leaves_watch_json_alone_and_counts_toward_the_login_throttle() {
    let cli = Cli::new();
    let phone = folder_of(&cli, "phone");
    let server = serve_watching(&cli, &[], &[]);
    let admin = server.setup("anna", "Anna", PASSWORD);
    let doc = cli.data().join("watch.json");
    let wrong = PASSWORD.to_uppercase();
    for n in 0..4 {
        let reply = add(&server, &admin, &phone, true, &wrong);
        assert_eq!(
            (reply.status, error_of(&reply).as_str()),
            (403, "the password is wrong"),
            "attempt {n}"
        );
    }
    let reply = turn(&server, &admin, &phone, true, Some(&wrong));
    assert_eq!((reply.status, error_of(&reply).as_str()), (403, "the password is wrong"));
    assert!(!doc.exists(), "watch.json was written");
    // Five wrong passwords from this address for anna: her login waits now.
    let login = json!({ "login": "anna", "password": PASSWORD }).to_string();
    let slowed = server.post("/api/v1/session", &login, &[]);
    assert_eq!(slowed.status, 429, "{}", text(&slowed));
    assert_eq!(add(&server, &admin, &phone, true, PASSWORD).status, 429);
    assert!(!doc.exists());
}

#[test]
fn a_watched_folder_without_deletion_needs_no_password_and_one_with_deletion_does() {
    let cli = Cli::new();
    let (phone, camera) = (folder_of(&cli, "phone"), folder_of(&cli, "camera"));
    let server = serve_watching(&cli, &[], &[]);
    let admin = server.setup("anna", "Anna", PASSWORD);
    let without = |dir: &std::path::Path, delete_after_import: bool| {
        let body = json!({ "dir": dir, "library": "family", "delete_after_import": delete_after_import });
        server.post("/api/admin/watch", &body.to_string(), &[("Cookie", &admin)])
    };
    let added = without(&phone, false);
    assert_eq!(added.status, 201, "{}", text(&added));
    let doc = cli.data().join("watch.json");
    let before = std::fs::read(&doc).unwrap();
    let refused = without(&camera, true);
    assert_eq!(
        (refused.status, error_of(&refused).as_str()),
        (400, "\"password\" is missing")
    );
    assert_eq!(std::fs::read(&doc).unwrap(), before);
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
    let shoebox = folder_of(&cli, "shoebox");
    cli.run(&["library", "create", "shoebox", "--external", shoebox.to_str().unwrap()])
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
        create(&server, &admin, json!({ "slug": "pets" })),
        scan(&server, &admin, "shoebox", false),
        server.post("/api/admin/verify", r#"{"full": false}"#, &cookie),
    ] {
        assert_eq!((reply.status, error_of(&reply).as_str()), (409, "a backup is running"));
    }
    assert!(!cli.data().join("meta/pets").exists());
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

// ---- Libraries from the page ----------------------------------------------------------------

/// The trash is emptied from the start, every fifth of a second, of whatever is in it.
const EMPTYING: &str =
    "durable=0,password_memory_kib=64,password_passes=1,trash_empty_first_ms=0,trash_empty_every_ms=200,trash_retention_s=0";

fn create(server: &Server, cookie: &str, body: Value) -> Reply {
    server.post("/api/admin/libraries", &body.to_string(), &[("Cookie", cookie)])
}

fn slugs(server: &Server, cookie: &str) -> Vec<String> {
    let listed = get(server, "/api/v1/libraries", cookie);
    let list = listed.as_array().or_else(|| listed["libraries"].as_array()).unwrap();
    list.iter().map(|l| l["slug"].as_str().unwrap().to_owned()).collect()
}

fn ids_on(server: &Server, slug: &str, what: &str, cookie: &str) -> Vec<String> {
    let page = get(server, &format!("/api/v1/libraries/{slug}/{what}?limit=500"), cookie);
    (page["items"].as_array().unwrap().iter())
        .map(|i| i["id"].as_str().unwrap().to_owned())
        .collect()
}

fn op(name: &str, args: Value, n: u32) -> String {
    json!({ "op_id": format!("01JDXM{n:020}"), "op": name, "args": args }).to_string()
}

#[test]
fn a_library_created_from_the_page_is_at_once_listed_uploaded_to_and_emptied_of_expired_trash_and_granted_to_nobody() {
    const MEMBER_PASSWORD: &str = "battery staple";
    let cli = Cli::new();
    let server = Server::start_plain_args(&cli, &["--empty-trash"], &[("FOTELA_DEBUG_TUNING", OsStr::new(EMPTYING))]).0;
    let admin = server.setup("anna", "Anna", PASSWORD);
    let person = json!({ "login": "ben", "name": "Ben", "role": "member", "password": MEMBER_PASSWORD });
    assert_eq!(
        server
            .post("/api/v1/accounts", &person.to_string(), &[("Cookie", &admin)])
            .status,
        201
    );
    let member = server.login("ben", MEMBER_PASSWORD);

    let made = create(&server, &admin, json!({ "slug": "trips", "name": "Trips" }));
    assert_eq!(made.status, 201, "{}", text(&made));
    assert_eq!(made.header("cache-control"), Some("no-store"));
    let doc = made.json();
    assert_eq!((doc["slug"].as_str(), doc["name"].as_str()), (Some("trips"), Some("Trips")));
    assert!(doc.get("external_root").is_none(), "{doc}");
    assert!(cli.data().join("meta/trips/library.json").is_file());
    assert!(slugs(&server, &admin).contains(&"trips".to_owned()));
    // Granted to nobody: a member does not see it until given it.
    assert!(!slugs(&server, &member).contains(&"trips".to_owned()));
    let timeline = "/api/v1/libraries/trips/timeline";
    assert_eq!(server.request(timeline, &[("Cookie", &member)]).status, 404);

    let photo = fotela_media::testkit::photo_jpeg(
        &fotela_media::testkit::JpegSpec {
            date_time_original: Some("2023:04:05 06:07:08"),
            payload: b"sent to the new library",
            ..Default::default()
        },
        64,
        32,
    );
    let sent = server.post_bytes(
        "/api/v1/libraries/trips/uploads",
        &photo,
        &[("Cookie", &admin), ("Fotela-Name", "beach.jpg")],
    );
    assert_eq!(sent.status, 201, "{}", text(&sent));
    assert_eq!(sent.header("fotela-outcome"), Some("imported"));
    let ids = ids_on(&server, "trips", "timeline", &admin);
    assert_eq!(ids.len(), 1);

    // The guard knows it: a grant made now is honoured at once.
    let ben = get(&server, "/api/v1/accounts", &admin)["accounts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["login"] == "ben")
        .unwrap()["account_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let grant = json!({ "grants": [{ "library": "trips", "level": "reader" }] });
    let granted = server.post(&format!("/api/v1/accounts/{ben}"), &grant.to_string(), &[("Cookie", &admin)]);
    assert_eq!(granted.status, 200, "{}", text(&granted));
    assert_eq!(ids_on(&server, "trips", "timeline", &member), ids);

    // The emptying that began before the library existed empties it too.
    let trash = op("asset.trash", json!({ "assets": [ids[0]] }), 1);
    let trashed = server.post("/api/v1/libraries/trips/ops", &trash, &[("Cookie", &admin)]);
    assert_eq!(trashed.status, 200, "{}", text(&trashed));
    until("the trash of the new library to be emptied", || {
        ids_on(&server, "trips", "trash", &admin).is_empty() && cli.files("meta/trips/trash").len() == 1
    });
    let originals: Vec<String> = (cli.files("originals/trips").into_iter())
        .filter(|f| !f.starts_with(".staging"))
        .collect();
    assert!(originals.is_empty(), "{originals:?}");
}

#[test]
fn a_library_created_from_the_page_is_in_the_next_backup() {
    let Some(_) = restic() else { return };
    let cli = Cli::new();
    let server = start(&cli, &[]);
    let admin = server.setup("anna", "Anna", PASSWORD);
    let cookie = [("Cookie", admin.as_str())];
    let repo = folder_of(&cli, "repo");
    let body = json!({ "dir": repo, "external": false, "password": PASSWORD });
    assert_eq!(server.post("/api/backup/folder", &body.to_string(), &cookie).status, 200);

    assert_eq!(create(&server, &admin, json!({ "slug": "trips" })).status, 201);
    let photo = picture(7);
    let sent = server.post_bytes(
        "/api/v1/libraries/trips/uploads",
        &photo,
        &[("Cookie", &admin), ("Fotela-Name", "IMG_7.jpg")],
    );
    assert_eq!(sent.status, 201, "{}", text(&sent));
    assert_eq!(server.post("/api/backup/start", "{}", &cookie).status, 202);
    until("the backup to end", || {
        get(&server, "/api/admin/jobs", &admin)["last"].get("backup").is_some()
    });
    let jobs = get(&server, "/api/admin/jobs", &admin);
    assert_eq!(jobs["last"]["backup"]["ok"], true, "{jobs}");
    drop(server);

    let copy = cli.dir.path().join("copy");
    let restored = cli.run(&[
        "backup",
        "restore",
        "--from",
        repo.to_str().unwrap(),
        copy.to_str().unwrap(),
        "--json",
    ]);
    assert_eq!(restored.code, 0, "{}\n{}", restored.stdout, restored.stderr);
    assert!(copy.join("meta/trips/library.json").is_file());
    let mut found = Vec::new();
    for entry in walk(&copy.join("originals/trips")) {
        if std::fs::read(&entry).unwrap() == photo {
            found.push(entry);
        }
    }
    assert_eq!(found.len(), 1, "the photo uploaded to the new library is in the copy");
}

/// Every file below `dir`.
fn walk(dir: &std::path::Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for entry in std::fs::read_dir(dir).unwrap().flatten() {
        let path = entry.path();
        if path.is_dir() {
            out.extend(walk(&path));
        } else {
            out.push(path);
        }
    }
    out
}

#[test]
fn an_external_library_needs_a_folder_and_no_password_and_backup_knows_it_at_once() {
    let cli = Cli::new();
    let server = start(&cli, &[]);
    let admin = server.setup("anna", "Anna", PASSWORD);
    let shoebox = folder_of(&cli, "shoebox");
    let external = |dir: &std::path::Path| create(&server, &admin, json!({ "slug": "shoebox", "external_root": dir }));
    let nowhere = cli.dir.path().join("nowhere");
    for (reply, expected) in [
        (
            create(
                &server,
                &admin,
                json!({ "slug": "shoebox", "external_root": shoebox, "password": PASSWORD }),
            ),
            (400, "unknown key \"password\"".to_owned()),
        ),
        (external(&nowhere), (400, format!("{} is not a folder", nowhere.display()))),
        (
            external(&cli.data()),
            (
                400,
                "the external folder and the data directory must not contain one another".to_owned(),
            ),
        ),
        (
            create(&server, &admin, json!({ "slug": "shoebox", "external_root": "shoebox" })),
            (400, "\"external_root\" must be an absolute path".to_owned()),
        ),
        (
            create(&server, &admin, json!({ "slug": "Shoe Box" })),
            (
                400,
                "\"Shoe Box\" is not a valid library name: use 1 to 32 of a-z, 0-9 and -".to_owned(),
            ),
        ),
        (
            create(&server, &admin, json!({ "slug": "family" })),
            (400, "library \"family\" already exists".to_owned()),
        ),
        (
            create(&server, &admin, json!({ "slug": "shoebox", "owner": "anna" })),
            (400, "unknown key \"owner\"".to_owned()),
        ),
    ] {
        assert_eq!((reply.status, error_of(&reply)), expected);
    }
    assert!(!cli.data().join("meta/shoebox").exists(), "nothing was created");
    assert_eq!(slugs(&server, &admin), ["family"]);

    let made = external(&shoebox);
    assert_eq!(made.status, 201, "{}", text(&made));
    assert_eq!(made.json()["external_root"], text_of(&shoebox));
    assert!(!cli.data().join("originals/shoebox").exists());
    assert_eq!(
        get(&server, "/api/backup", &admin)["external_libraries"],
        json!(["shoebox"]),
        "the backup desk reads the one list"
    );
}

/// `mnt/pics` an external library's folder and `mnt/drop` a watched folder,
/// both made while `mnt` was a folder; since then `mnt` is a link to `disk`
/// (a share mounted elsewhere), so both lead into `disk` now.
#[cfg(unix)]
#[test]
fn a_folder_is_compared_with_the_folders_it_overlaps_where_they_lead_now_not_as_recorded() {
    let cli = Cli::new();
    let server = start(&cli, &[]);
    let admin = server.setup("anna", "Anna", PASSWORD);
    let base = cli.dir.path().canonicalize().unwrap();
    let (mnt, disk) = (base.join("mnt"), base.join("disk"));
    for dir in [mnt.join("pics"), mnt.join("drop"), disk.join("pics/new"), disk.join("drop")] {
        std::fs::create_dir_all(dir).unwrap();
    }
    let made = create(&server, &admin, json!({ "slug": "trips", "external_root": mnt.join("pics") }));
    assert_eq!(made.status, 201, "{}", text(&made));
    let added = add(&server, &admin, &mnt.join("drop"), true, PASSWORD);
    assert_eq!(added.status, 201, "{}", text(&added));
    // The watcher reads watch.json after the answer: what follows must not change what it shows.
    until("the folder to be watched", || {
        watched(&server, &admin) == [text_of(&mnt.join("drop"))]
    });
    std::fs::rename(&mnt, base.join("old")).unwrap();
    std::os::unix::fs::symlink(&disk, &mnt).unwrap();

    // A watched folder with the delete switch inside the external library's folder.
    let inside = disk.join("pics/new");
    let refused = add(&server, &admin, &inside, true, PASSWORD);
    assert_eq!(
        (refused.status, error_of(&refused)),
        (
            400,
            format!("{} overlaps the folder of the external library trips", inside.display())
        )
    );
    // An external library on the watched folder.
    let body = json!({ "slug": "pets", "external_root": disk.join("drop") });
    let refused = create(&server, &admin, body);
    assert_eq!(
        (refused.status, error_of(&refused)),
        (
            400,
            format!(
                "{} overlaps the watched folder {}",
                disk.join("drop").display(),
                mnt.join("drop").display()
            )
        )
    );
    assert_eq!(watched(&server, &admin), [text_of(&mnt.join("drop"))]);
    assert_eq!(slugs(&server, &admin), ["family", "trips"]);
}

#[test]
fn without_an_account_or_under_no_login_an_external_library_cannot_be_created_but_a_library_can() {
    for args in [vec![], vec!["--no-login"]] {
        let cli = Cli::new();
        if !args.is_empty() {
            cli.run_with_input(&["account", "create", "anna", "--admin"], &format!("{PASSWORD}\n"))
                .ok();
        }
        let shoebox = folder_of(&cli, "shoebox");
        let server = start(&cli, &args);
        let body = json!({ "slug": "shoebox", "external_root": shoebox });
        let refused = create(&server, "", body);
        assert_eq!(
            (refused.status, error_of(&refused).as_str()),
            (403, "log in to create an external library"),
            "{args:?}"
        );
        assert!(!cli.data().join("meta/shoebox").exists(), "{args:?}");
        assert_eq!(create(&server, "", json!({ "slug": "trips" })).status, 201, "{args:?}");
    }
}

// ---- Scanning an external library from the page ---------------------------------------------

/// Every file and folder below `root`, dot-files included: its name, size,
/// modification time and bytes (none for a folder).
fn snapshot(root: &std::path::Path) -> Vec<(String, u64, std::time::SystemTime, Vec<u8>)> {
    let mut out = Vec::new();
    let mut dirs = vec![root.to_owned()];
    while let Some(dir) = dirs.pop() {
        for entry in std::fs::read_dir(&dir).unwrap().flatten() {
            let path = entry.path();
            let meta = std::fs::symlink_metadata(&path).unwrap();
            let rel = path.strip_prefix(root).unwrap().to_string_lossy().into_owned();
            let bytes = if meta.is_file() {
                std::fs::read(&path).unwrap()
            } else {
                Vec::new()
            };
            out.push((rel, meta.len(), meta.modified().unwrap(), bytes));
            if meta.is_dir() {
                dirs.push(path);
            }
        }
    }
    out.sort();
    out
}

/// An external library `trips` on `dir`, created from the page.
fn external_trips(server: &Server, admin: &str, dir: &std::path::Path) {
    let body = json!({ "slug": "trips", "external_root": dir });
    let made = create(server, admin, body);
    assert_eq!(made.status, 201, "{}", text(&made));
}

fn scan(server: &Server, cookie: &str, slug: &str, full: bool) -> Reply {
    let body = json!({ "full": full }).to_string();
    server.post(&format!("/api/admin/libraries/{slug}/scan"), &body, &[("Cookie", cookie)])
}

fn running(server: &Server, cookie: &str) -> Option<Value> {
    get(server, "/api/admin/jobs", cookie).get("running").cloned()
}

/// How the last scan ended, once nothing runs.
fn scanned(server: &Server, cookie: &str) -> Value {
    until("the scan to end", || running(server, cookie).is_none());
    get(server, "/api/admin/jobs", cookie)["last"]["scan"].clone()
}

fn favourite(server: &Server, cookie: &str, asset: &str, n: u32) -> Reply {
    let body = op("favorite.set", json!({ "assets": [asset], "value": n.is_multiple_of(2) }), n);
    server.post("/api/v1/libraries/family/ops", &body, &[("Cookie", cookie)])
}

#[test]
fn a_scan_from_the_page_makes_what_fotela_scan_makes_and_leaves_the_folder_as_it_was() {
    let cli = Cli::new();
    let before = snapshot(&cli.src());
    let server = start(&cli, &[]);
    let admin = server.setup("anna", "Anna", PASSWORD);
    external_trips(&server, &admin, &cli.src());

    let begun = scan(&server, &admin, "trips", false);
    assert_eq!(begun.status, 202, "{}", text(&begun));
    assert_eq!(begun.json(), json!({}));
    let last = scanned(&server, &admin);
    assert_eq!(
        (&last["ok"], &last["library"], &last["summary"]),
        (
            &json!(true),
            &json!("trips"),
            &json!("13 files scanned (13 read): 13 new assets, 0 already in the library")
        ),
        "{last}"
    );
    assert!(last.get("findings").is_none(), "{last}");
    let server_said = get(&server, "/api/admin/server", &admin);
    let trips = (server_said["libraries"].as_array().unwrap().iter())
        .find(|l| l["slug"] == "trips")
        .unwrap()
        .clone();
    assert_eq!(trips["assets"], 13, "{trips}");
    // The viewer reads the new library's folder without a restart.
    let undated = get(&server, "/api/v1/libraries/trips/timeline?limit=500&undated=1", &admin);
    let mut ids = ids_on(&server, "trips", "timeline", &admin);
    ids.extend((undated["items"].as_array().unwrap().iter()).map(|i| i["id"].as_str().unwrap().to_owned()));
    assert_eq!(ids.len(), 13);
    let original = server.request(&format!("/o/{}", ids[0]), &[("Cookie", &admin)]);
    assert_eq!(original.status, 200, "{}", text(&original));
    assert!(
        walk(&cli.src()).iter().any(|f| std::fs::read(f).unwrap() == original.body),
        "the original is a file of the folder"
    );

    assert_eq!(scan(&server, &admin, "trips", false).status, 202);
    assert_eq!(
        scanned(&server, &admin)["summary"],
        "13 files scanned (0 read): 0 new assets, 13 already in the library"
    );
    assert_eq!(scan(&server, &admin, "trips", true).status, 202);
    assert_eq!(
        scanned(&server, &admin)["summary"],
        "13 files scanned (13 read): 0 new assets, 13 already in the library"
    );
    assert!(!cli.data().join("meta/trips/.importing").exists());
    drop(server);

    // The page's scan is the command line's: there is nothing left for it to do.
    let report = cli.run(&["scan", "--library", "trips", "--json"]).ok().json();
    assert_eq!(
        (report["hashed"].as_u64(), report["assets"].as_u64()),
        (Some(0), Some(0)),
        "{report}"
    );
    assert_eq!(snapshot(&cli.src()), before, "the folder is as it was");
}

#[test]
fn a_scan_is_refused_for_a_library_that_is_not_external_and_with_a_body_it_does_not_understand() {
    let cli = Cli::new();
    let server = start(&cli, &[]);
    let admin = server.setup("anna", "Anna", PASSWORD);
    external_trips(&server, &admin, &cli.src());
    let path = "/api/admin/libraries/trips/scan";
    for (reply, expected) in [
        (
            scan(&server, &admin, "family", false),
            "library family is not an external library: its photos are imported, not scanned",
        ),
        (scan(&server, &admin, "nowhere", false), "no library \"nowhere\""),
        (server.post(path, "{}", &[("Cookie", &admin)]), "\"full\" is missing"),
        (
            server.post(path, r#"{"full": true, "accept_empty": 1}"#, &[("Cookie", &admin)]),
            "\"accept_empty\" is not true or false",
        ),
        (
            server.post(path, r#"{"full": true, "add": true}"#, &[("Cookie", &admin)]),
            "unknown key \"add\"",
        ),
    ] {
        assert_eq!((reply.status, error_of(&reply).as_str()), (400, expected));
    }
    assert_eq!(get(&server, "/api/admin/jobs", &admin), json!({ "last": {} }), "nothing ran");
}

#[test]
fn a_folder_found_empty_is_scanned_from_the_page_once_the_page_accepts_an_empty_folder() {
    let cli = Cli::new();
    let server = start(&cli, &[]);
    let admin = server.setup("anna", "Anna", PASSWORD);
    let emptied = folder_of(&cli, "emptied");
    std::fs::write(emptied.join("one.jpg"), picture(1)).unwrap();
    external_trips(&server, &admin, &emptied);
    assert_eq!(scan(&server, &admin, "trips", false).status, 202);
    assert_eq!(scanned(&server, &admin)["ok"], true);
    std::fs::remove_file(emptied.join("one.jpg")).unwrap();

    assert_eq!(scan(&server, &admin, "trips", false).status, 202);
    let last = scanned(&server, &admin);
    assert_eq!(
        (&last["ok"], &last["summary"]),
        (
            &json!(false),
            &json!(format!(
                "library trips is offline: its folder {} is missing or empty; nothing was changed \
                 (if the folder really is empty now, scan it again and accept an empty folder)",
                emptied.display()
            ))
        )
    );
    let body = json!({ "full": false, "accept_empty": true }).to_string();
    let begun = server.post("/api/admin/libraries/trips/scan", &body, &[("Cookie", &admin)]);
    assert_eq!(begun.status, 202, "{}", text(&begun));
    let last = scanned(&server, &admin);
    assert_eq!(
        (&last["ok"], &last["summary"]),
        (
            &json!(true),
            &json!(
                "0 files scanned (0 read): 0 new assets, 0 already in the library; \
                 1 assets lost their file and are now tagged \"original missing\""
            )
        )
    );
}

/// The first sidecar of a scan waits on the writer thread: the scan runs for that long at least.
fn serve_pausing(cli: &Cli) -> Server {
    Server::start_plain_args(
        cli,
        &[],
        &[
            (
                "FOTELA_DEBUG_TUNING",
                OsStr::new("batch_files=4,durable=0,password_memory_kib=64,password_passes=1"),
            ),
            ("FOTELA_FAILPOINT", OsStr::new("scan.sidecar_one@1:pause=8000")),
        ],
    )
    .0
}

#[test]
fn while_a_scan_runs_another_job_and_every_change_are_409_naming_it_and_nothing_is_written() {
    let cli = Cli::new();
    let server = serve_pausing(&cli);
    let admin = server.setup("anna", "Anna", PASSWORD);
    external_trips(&server, &admin, &cli.src());
    let phone = folder_of(&cli, "phone");
    // With restic, a backup is a job that the scan keeps out as well.
    let backup = restic().map(|_| {
        let repo = folder_of(&cli, "repo");
        let body = json!({ "dir": repo, "external": false, "password": PASSWORD });
        let set = server.post("/api/backup/folder", &body.to_string(), &[("Cookie", &admin)]);
        assert_eq!(set.status, 200, "{}", text(&set));
    });
    assert_eq!(scan(&server, &admin, "trips", false).status, 202);
    until("the scan to reach its first sidecar", || {
        cli.data().join("meta/trips/.importing").exists()
    });

    for reply in [
        scan(&server, &admin, "trips", true),
        add(&server, &admin, &phone, false, PASSWORD),
        create(&server, &admin, json!({ "slug": "pets" })),
    ] {
        assert_eq!((reply.status, error_of(&reply).as_str()), (409, "a scan of trips is running"));
    }
    if backup.is_some() {
        let refused = server.post("/api/backup/start", "{}", &[("Cookie", &admin)]);
        assert_eq!(
            (refused.status, error_of(&refused).as_str()),
            (409, "a scan of trips is running")
        );
        assert!(get(&server, "/api/backup", &admin).get("running").is_none());
    }
    let now = running(&server, &admin).expect("the scan ended before the others were asked");
    assert_eq!((&now["kind"], &now["library"]), (&json!("scan"), &json!("trips")));
    assert_eq!(now["progress"]["total"], 13, "{now}");
    assert!(!cli.data().join("watch.json").exists());
    assert!(!cli.data().join("meta/pets").exists());

    assert_eq!(scanned(&server, &admin)["ok"], true);
    assert_eq!(create(&server, &admin, json!({ "slug": "pets" })).status, 201);
}

#[test]
fn a_folder_removed_during_a_scan_ends_it_with_a_message_naming_the_folder_and_the_next_write_is_recorded() {
    let cli = Cli::new();
    cli.import().ok();
    let server = serve_pausing(&cli);
    let admin = server.setup("anna", "Anna", PASSWORD);
    external_trips(&server, &admin, &cli.src());
    let root = cli.src().canonicalize().unwrap();
    let before = snapshot(&root);
    assert_eq!(scan(&server, &admin, "trips", false).status, 202);
    until("the scan to reach its first sidecar", || {
        cli.data().join("meta/trips/.importing").exists()
    });
    // Unmounted, as far as the scan can tell.
    let away = cli.dir.path().join("away");
    std::fs::rename(&root, &away).unwrap();

    let last = scanned(&server, &admin);
    assert_eq!(last["ok"], false, "{last}");
    let said = last["summary"].as_str().unwrap();
    assert!(said.contains("went offline"), "{said}");
    assert!(said.contains(root.to_str().unwrap()), "the folder is named: {said}");
    assert!(
        !cli.data().join("meta/trips/.importing").exists(),
        "what was written is in the index"
    );
    let asset = cli.assets()[0].0.clone();
    let written = favourite(&server, &admin, &asset, 1);
    assert_eq!(written.status, 200, "{}", text(&written));

    std::fs::rename(&away, &root).unwrap();
    assert_eq!(snapshot(&root), before, "the folder is as it was");
    // Back: the next scan does the rest.
    assert_eq!(scan(&server, &admin, "trips", false).status, 202);
    assert_eq!(scanned(&server, &admin)["ok"], true);
}

#[test]
fn while_a_scan_of_many_files_runs_page_writes_are_answered_within_a_second() {
    // Enough that recording them all in one writer job takes longer than a second.
    const FILES: u32 = 5000;
    let cli = Cli::new();
    cli.import().ok();
    let many = folder_of(&cli, "many");
    for n in 0..FILES {
        let bytes = fotela_media::testkit::jpeg(&fotela_media::testkit::JpegSpec {
            date_time_original: Some("2020:01:02 03:04:05"),
            payload: format!("one of many {n}").as_bytes(),
            ..Default::default()
        });
        std::fs::write(many.join(format!("{n:04}.jpg")), bytes).unwrap();
    }
    let before = snapshot(&many);
    let server = start(&cli, &[]);
    let admin = server.setup("anna", "Anna", PASSWORD);
    external_trips(&server, &admin, &many);
    let asset = cli.assets()[0].0.clone();

    assert_eq!(scan(&server, &admin, "trips", false).status, 202);
    let (mut during, mut slowest) = (0, std::time::Duration::ZERO);
    for n in 0.. {
        let asked = Instant::now();
        let written = favourite(&server, &admin, &asset, n);
        slowest = slowest.max(asked.elapsed());
        assert_eq!(written.status, 200, "{}", text(&written));
        match running(&server, &admin) {
            Some(now) => {
                assert!(now["progress"]["done"].as_u64() <= now["progress"]["total"].as_u64());
                during += 1;
            }
            None => break,
        }
    }
    eprintln!("{during} writes answered during the scan; the slowest took {slowest:?}");
    assert!(
        during >= 3,
        "the scan was over before writes could be asked during it: {during}"
    );
    assert!(slowest < std::time::Duration::from_secs(1), "{slowest:?}");
    let last = scanned(&server, &admin);
    assert_eq!(
        last["summary"],
        format!("{FILES} files scanned ({FILES} read): {FILES} new assets, 0 already in the library"),
        "{last}"
    );
    assert_eq!(snapshot(&many), before, "the folder is as it was");
}

#[cfg(unix)]
#[test]
fn a_scan_that_could_not_read_a_file_ends_not_ok_and_names_the_file_among_its_findings() {
    use std::os::unix::fs::PermissionsExt;
    let cli = Cli::new();
    let shut = cli.src().join("shut.jpg");
    std::fs::write(&shut, picture(99)).unwrap();
    std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(0o000)).unwrap();
    if std::fs::read(&shut).is_ok() {
        println!("NOT TESTED: this user reads files it has no permission for (root?), so nothing can be made unreadable");
        return;
    }
    let server = start(&cli, &[]);
    let admin = server.setup("anna", "Anna", PASSWORD);
    external_trips(&server, &admin, &cli.src());
    assert_eq!(scan(&server, &admin, "trips", false).status, 202);
    let last = scanned(&server, &admin);
    std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(0o644)).unwrap();
    assert_eq!(last["ok"], false, "{last}");
    assert_eq!(
        last["summary"],
        "14 files scanned (13 read): 13 new assets, 0 already in the library; 1 could not be read"
    );
    let findings = last["findings"].as_array().unwrap();
    assert_eq!(findings.len(), 1, "{last}");
    assert!(findings[0]["path"].as_str().unwrap().ends_with("shut.jpg"), "{last}");
    assert!(!findings[0]["reason"].as_str().unwrap().is_empty(), "{last}");
}

//! What whoever runs the server has fixed (`[fixed]` in `config.toml`, OpenSpec
//! `fixed-settings`), asked of the real binary: an administrator cannot change it, and
//! runs the libraries as before.

use crate::common;

use common::*;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::path::Path;

const PASSWORD: &str = "correct horse";
const TUNED: &str = "durable=0,password_memory_kib=64,password_passes=1";

/// A data directory with one photo, where `settings` are fixed.
fn fixing(settings: &[&str]) -> Cli {
    let cli = Cli::new();
    cli.write("a.jpg", &fotela_media::testkit::photo_jpeg(&Default::default(), 64, 32));
    cli.import().ok();
    write_fixed(&cli, &format!("settings = {settings:?}"));
    cli
}

fn write_fixed(cli: &Cli, line: &str) {
    std::fs::write(cli.data().join("config.toml"), format!("[fixed]\n{line}\n")).unwrap();
}

fn start(cli: &Cli, args: &[&str]) -> Server {
    Server::start_plain_args(cli, args, &[("FOTELA_DEBUG_TUNING", OsStr::new(TUNED))]).0
}

#[track_caller]
fn refused_as_fixed(reply: &Reply, what: &str) {
    let body = String::from_utf8_lossy(&reply.body);
    assert_eq!(
        (reply.status, reply.header("fotela-code")),
        (403, Some("fixed")),
        "{what}: {body}"
    );
    assert_eq!(reply.json()["code"], "fixed", "{what}");
}

/// Every route a setting fixes, from the server's own table: (method, path, setting).
fn fixed_routes(cli: &Cli) -> Vec<(String, String, String)> {
    let routes = cli.run(&["debug", "routes"]).ok().json();
    let text = |v: &Value| v.as_str().unwrap().to_owned();
    (routes.as_array().unwrap().iter())
        .filter(|r| !r["fixed_by"].is_null())
        .map(|r| (text(&r["method"]), text(&r["path"]), text(&r["fixed_by"])))
        .collect()
}

/// The files of the truth and of the settings, with their bytes: not `db/` and `derived/`, which are caches,
/// nor the lock, which Windows lets nobody read while `serve` holds it.
fn truth(data: &Path) -> BTreeMap<String, Vec<u8>> {
    (list(data).into_iter())
        .filter(|rel| {
            !["db/", "derived/", ".fotela-lock", "LOCK"]
                .iter()
                .any(|cache| rel.starts_with(cache))
        })
        .filter(|rel| data.join(rel).is_file())
        .map(|rel| {
            let bytes = std::fs::read(data.join(&rel)).unwrap();
            (rel, bytes)
        })
        .collect()
}

#[test]
fn with_everything_fixed_each_of_those_routes_refuses_and_nothing_changes() {
    let cli = fixing(&["all"]);
    let server = start(&cli, &[]);
    let anna = server.setup("anna", "Anna", PASSWORD);
    let (token, _) = server.device_login("anna", PASSWORD, "Phone");
    let before = truth(&cli.data());
    let outside = cli.dir.path().join("outside");
    std::fs::create_dir(&outside).unwrap();

    let routes = fixed_routes(&cli);
    for setting in ["listen", "backup", "search", "faces", "places", "folders", "libraries"] {
        assert!(
            routes.iter().any(|(_, _, by)| by == setting),
            "no route is fixed by {setting}"
        );
    }
    let body = json!({ "dir": outside, "slug": "new", "library": "family", "password": PASSWORD }).to_string();
    let bearer = format!("Bearer {token}");
    for (method, path, _) in &routes {
        for who in [("Cookie", anna.as_str()), ("Authorization", bearer.as_str())] {
            let reply = match method.as_str() {
                "GET" => server.request(path, &[who]),
                method => server.change(method, path, &body, &[who]),
            };
            refused_as_fixed(&reply, &format!("{method} {path} with {}", who.0));
        }
    }
    assert_eq!(truth(&cli.data()), before);
    assert_eq!(std::fs::read_dir(&outside).unwrap().count(), 0);

    let told = server.request("/api/admin/server", &[("Cookie", &anna)]).json();
    assert_eq!(
        told["fixed"],
        json!([
            "listen",
            "backup",
            "search",
            "faces",
            "places",
            "folders",
            "libraries",
            "computer"
        ])
    );
}

#[test]
fn with_everything_fixed_inviting_albums_and_the_trash_work() {
    let cli = fixing(&["all"]);
    let server = start(&cli, &[]);
    let anna = server.setup("anna", "Anna", PASSWORD);
    let cookie = [("Cookie", anna.as_str())];
    let photo = item_named(&server_as(&server, &anna), "a.jpg")["id"]
        .as_str()
        .unwrap()
        .to_owned();

    let invitation = json!({ "name": "Ben", "role": "member", "own_library": false,
        "grants": [{ "library": "family", "level": "reader" }] });
    let made = server.post("/api/v1/invitations", &invitation.to_string(), &cookie);
    assert_eq!(made.status, 201, "{}", String::from_utf8_lossy(&made.body));
    let join = json!({ "token": made.json()["token"], "login": "ben", "name": "Ben", "password": PASSWORD });
    let joined = server.post("/api/join", &join.to_string(), &[]);
    assert!(joined.status < 300, "{}", String::from_utf8_lossy(&joined.body));

    for (op_id, op, args) in [
        (
            "01JDXN00000000000000000901",
            "album.create",
            json!({ "album_id": "01JDXN00000000000000000910", "title": "Summer" }),
        ),
        ("01JDXN00000000000000000902", "asset.trash", json!({ "assets": [photo] })),
    ] {
        let body = json!({ "op_id": op_id, "op": op, "args": args });
        let reply = server.post("/api/v1/libraries/family/ops", &body.to_string(), &cookie);
        assert_eq!(reply.status, 200, "{op}: {}", String::from_utf8_lossy(&reply.body));
    }
    let empty = json!({ "password": PASSWORD }).to_string();
    let emptied = server.post("/api/admin/trash/empty", &empty, &cookie);
    assert_ne!(emptied.header("fotela-code"), Some("fixed"));
    assert!(emptied.status < 300, "{}", String::from_utf8_lossy(&emptied.body));
}

/// `item_named` asks without a cookie: this one asks as whoever has it.
fn server_as<'a>(server: &'a Server, cookie: &'a str) -> impl Fn(&str) -> Value + 'a {
    move |path| server.request(path, &[("Cookie", cookie)]).json()
}

fn item_named(ask: &impl Fn(&str) -> Value, name: &str) -> Value {
    let undated = ["0", "1"].map(|u| ask(&format!("/api/v1/libraries/family/timeline?limit=100&undated={u}")));
    (undated.iter())
        .flat_map(|t| t["items"].as_array().unwrap())
        .find(|item| item["name"] == name)
        .unwrap_or_else(|| panic!("no {name}"))
        .clone()
}

#[test]
fn an_invitation_cannot_promise_a_library_while_libraries_are_fixed_and_one_made_before_keeps_its_promise() {
    let cli = fixing(&[]);
    let server = start(&cli, &[]);
    let anna = server.setup("anna", "Anna", PASSWORD);
    let own = json!({ "name": "Ben", "role": "member", "own_library": true }).to_string();
    let made = server.post("/api/v1/invitations", &own, &[("Cookie", &anna)]);
    assert_eq!(made.status, 201, "{}", String::from_utf8_lossy(&made.body));
    drop(server);

    write_fixed(&cli, "settings = [\"libraries\"]");
    let server = start(&cli, &[]);
    let anna = server.login("anna", PASSWORD);
    let cookie = [("Cookie", anna.as_str())];
    // Left out it is true, so that is refused too.
    for body in [own, json!({ "name": "Eve", "role": "member" }).to_string()] {
        refused_as_fixed(
            &server.post("/api/v1/invitations", &body, &cookie),
            "an invitation with a library",
        );
    }
    let listed = server.request("/api/v1/invitations", &cookie).json();
    assert_eq!(listed["invitations"].as_array().unwrap().len(), 1, "{listed}");

    let join = json!({ "token": made.json()["token"], "login": "ben", "name": "Ben", "password": PASSWORD });
    let joined = server.post("/api/join", &join.to_string(), &[]);
    assert!(joined.status < 300, "{}", String::from_utf8_lossy(&joined.body));
    let libraries = server.request("/api/v1/libraries", &cookie).json();
    assert_eq!(libraries["libraries"].as_array().unwrap().len(), 2, "{libraries}");
}

#[test]
fn with_only_folders_fixed_a_library_is_made_and_one_over_a_folder_elsewhere_is_not() {
    let cli = fixing(&["folders"]);
    let server = start(&cli, &[]);
    let anna = server.setup("anna", "Anna", PASSWORD);
    let cookie = [("Cookie", anna.as_str())];
    let elsewhere = cli.dir.path().join("elsewhere");
    std::fs::create_dir(&elsewhere).unwrap();
    let external = json!({ "slug": "outside", "external_root": elsewhere });
    refused_as_fixed(
        &server.post("/api/admin/libraries", &external.to_string(), &cookie),
        "an external library",
    );
    let made = server.post("/api/admin/libraries", &json!({ "slug": "trips" }).to_string(), &cookie);
    assert_eq!(made.status, 201, "{}", String::from_utf8_lossy(&made.body));
}

#[test]
fn a_member_and_someone_not_logged_in_are_told_the_same_whether_or_not_a_setting_is_fixed() {
    let answers = |settings: &[&str]| -> Vec<(String, u16, String)> {
        let cli = fixing(settings);
        for (login, role) in [("anna", Some("--admin")), ("ben", None)] {
            let mut args = vec!["account", "create", login];
            args.extend(role);
            cli.run_with_input(&args, &format!("{PASSWORD}\n")).ok();
        }
        let server = start(&cli, &[]);
        let ben = server.login("ben", PASSWORD);
        let mut out = Vec::new();
        for (method, path, _) in fixed_routes(&cli) {
            for who in [&[("Cookie", ben.as_str())][..], &[]] {
                let reply = match method.as_str() {
                    "GET" => server.request(&path, who),
                    method => server.change(method, &path, "{}", who),
                };
                let code = reply.header("fotela-code").unwrap_or_default().to_owned();
                out.push((format!("{method} {path}"), reply.status, code));
            }
        }
        out
    };
    let open = answers(&[]);
    assert!(open.iter().all(|(_, status, _)| [401, 403].contains(status)), "{open:?}");
    assert_eq!(answers(&["all"]), open);
}

#[test]
fn without_accounts_and_with_login_off_a_fixed_setting_is_refused_too() {
    for args in [&[][..], &["--no-login"]] {
        let cli = fixing(&["all"]);
        let server = start(&cli, args);
        let body = json!({ "slug": "trips" }).to_string();
        refused_as_fixed(&server.post("/api/admin/libraries", &body, &[]), &format!("{args:?}"));
    }
}

#[test]
fn with_the_computer_hidden_no_answer_tells_its_path_memory_or_disk() {
    let figures = |settings: &[&str]| {
        let cli = fixing(settings);
        let server = start(&cli, &[]);
        let anna = server.setup("anna", "Anna", PASSWORD);
        let ask = |path: &str| server.request(path, &[("Cookie", &anna)]);
        let (page, app) = (ask("/api/admin/server"), ask("/api/v1/server"));
        // The free room of a disk, in the folder list and after a look through an export.
        let export = cli.dir.path().join("export");
        let photo = export.join("Takeout/Google Photos/Summer/a.jpg");
        std::fs::create_dir_all(photo.parent().unwrap()).unwrap();
        std::fs::write(&photo, fotela_media::testkit::photo_jpeg(&Default::default(), 32, 32)).unwrap();
        std::fs::write(
            photo.with_extension("jpg.json"),
            json!({ "title": "a.jpg", "photoTakenTime": { "timestamp": "1562241600" } }).to_string(),
        )
        .unwrap();
        let body = json!({ "source": "takeout", "folder": export, "library": "family", "apply": false });
        let look = server.post("/api/admin/migrate", &body.to_string(), &[("Cookie", &anna)]);
        assert_eq!(look.status, 202, "{}", String::from_utf8_lossy(&look.body));
        let end = std::time::Instant::now() + std::time::Duration::from_secs(60);
        let looked = loop {
            let now = ask("/api/admin/migrate").json();
            if now.get("running").is_none() {
                break now["last"].clone();
            }
            assert!(std::time::Instant::now() < end, "still running: {now}");
            std::thread::sleep(std::time::Duration::from_millis(25));
        };
        assert_eq!(looked["report"]["files"]["total"], 1, "{looked}");
        let folders = ask("/api/admin/folders");
        assert_eq!(folders.status, 200);
        let rooms = [looked["free"].as_u64(), folders.json()["free"].as_u64()];
        // The folder's own name, as a path is written in more than one way.
        let folder = cli.dir.path().file_name().unwrap().to_str().unwrap().to_owned();
        let shows_path = [&page, &app]
            .iter()
            .any(|r| String::from_utf8_lossy(&r.body).contains(&folder));
        (page.json(), app.json(), shows_path, rooms)
    };
    let computers = [
        "cpu_cores",
        "load_average",
        "process_cpu_percent",
        "memory_total",
        "memory_available",
        "process_memory",
        "disk_total",
        "disk_available",
    ];

    let (page, app, shows_path, rooms) = figures(&["computer"]);
    assert_eq!(rooms, [None, None], "the free room of a disk is not told");
    assert!(!shows_path && page["data_dir"].is_null(), "{page}");
    for answer in [&page, &app] {
        let resources = answer["resources"].as_object().unwrap();
        for key in computers {
            let told = resources.get(key).unwrap_or_else(|| panic!("{key} is always there"));
            assert!(told.is_null() || told == &json!(0), "{key}: {told}");
        }
        assert!(
            resources["originals_bytes"].as_u64().unwrap() > 0,
            "what fotela keeps is told"
        );
    }
    // The apps read these as numbers.
    for key in [
        "cpu_cores",
        "memory_total",
        "memory_available",
        "disk_total",
        "disk_available",
    ] {
        assert_eq!(app["resources"][key], 0, "{key}");
    }

    let (page, app, shows_path, rooms) = figures(&["listen"]);
    assert!(shows_path && rooms.iter().all(Option::is_some), "{page} {rooms:?}");
    assert!(app["resources"]["cpu_cores"].as_u64().unwrap() > 0 && app["resources"]["memory_total"].as_u64().unwrap() > 0);
}

#[test]
fn a_setting_nobody_knows_stops_serve_from_starting_and_what_is_fixed_is_printed() {
    let cli = fixing(&["listn"]);
    let run = cli.run(&["serve", "--port", "0"]);
    assert_eq!(run.code, 2, "{}\n{}", run.stdout, run.stderr);
    assert!(run.stderr.contains("listn"), "{}", run.stderr);

    write_fixed(&cli, "settings = [\"folders\", \"listen\"]");
    let (_server, lines) = Server::start_plain(&cli, &[]);
    assert!(lines.iter().any(|line| line.ends_with(": listen, folders")), "{lines:?}");
}

#[test]
fn with_everything_fixed_a_backup_to_the_folder_that_is_set_runs_and_its_disk_is_not_told() {
    let tool = std::env::var_os("FOTELA_BACKUP_TOOL_DIR").map(std::path::PathBuf::from);
    if !tool.is_some_and(|dir| dir.join(format!("restic{}", std::env::consts::EXE_SUFFIX)).is_file()) {
        eprintln!("no restic found: NOT TESTED");
        assert!(
            std::env::var("FOTELA_TEST_BACKUP").as_deref() != Ok("works"),
            "no restic was found"
        );
        return;
    }
    let cli = fixing(&[]);
    let repo = cli.dir.path().join("repo");
    std::fs::create_dir(&repo).unwrap();
    let server = start(&cli, &[]);
    let anna = server.setup("anna", "Anna", PASSWORD);
    let folder = json!({ "dir": repo, "external": false, "password": PASSWORD }).to_string();
    assert_eq!(server.post("/api/backup/folder", &folder, &[("Cookie", &anna)]).status, 200);
    drop(server);

    write_fixed(&cli, "settings = [\"all\"]");
    let server = start(&cli, &[]);
    let anna = server.login("anna", PASSWORD);
    let cookie = [("Cookie", anna.as_str())];
    assert_eq!(server.post("/api/backup/start", "{}", &cookie).status, 202);
    let until = |what: &str, done: &dyn Fn() -> bool| {
        let end = std::time::Instant::now() + std::time::Duration::from_secs(120);
        while !done() {
            assert!(std::time::Instant::now() < end, "{what}");
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
    };
    let ask = |path: &str| server.request(path, &cookie).json();
    until("the backup did not end", &|| {
        let state = ask("/api/backup");
        state.get("running").is_none() && state["last"]["complete"] == true
    });
    until("the backup is not listed", &|| {
        ask("/api/backup/backups")["backups"].as_array().is_some_and(|b| b.len() == 1)
    });
    let listed = ask("/api/backup/backups");
    assert!(
        listed["bytes"].as_u64().unwrap() > 0 && listed.get("disk").is_none(),
        "{listed}"
    );
}

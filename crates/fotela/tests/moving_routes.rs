//! Moving in from another photo service through the page's routes of `fotela serve`, asked of the
//! real binary, on made-up exports. What only a slow source shows (stopping inside a file, writes
//! in between) is tested in `src/moving.rs`.

use crate::common;

use common::*;
use fotela_media::testkit::{JpegSpec, jpeg};
use serde_json::{Value, json};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const PASSWORD: &str = "correct horse";
const TUNED: &str = "durable=0,password_memory_kib=64,password_passes=1";
const MOVE: &str = "/api/admin/migrate";

fn picture(n: u32) -> Vec<u8> {
    jpeg(&JpegSpec {
        date_time_original: Some("2019:07:04 12:00:00"),
        payload: format!("moved {n}").as_bytes(),
        ..Default::default()
    })
}

/// A Takeout with an album of two photos, one of them in a year's folder too, and an edited copy.
fn takeout(cli: &Cli) -> PathBuf {
    let dir = cli.dir.path().join("export");
    let put = |path: &str, bytes: &[u8]| {
        let path = dir.join("Takeout/Google Photos").join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
    };
    let said = |title: &str| {
        json!({
            "title": title, "description": "the beach", "favorited": true,
            "photoTakenTime": { "timestamp": "1562241600" }, "creationTime": { "timestamp": "1600000000" },
        })
        .to_string()
    };
    for path in ["Summer/a.jpg", "Photos from 2019/a.jpg"] {
        put(path, &picture(1));
        put(&format!("{path}.json"), said("a.jpg").as_bytes());
    }
    put("Summer/b.jpg", &picture(2));
    put("Summer/b.jpg.json", said("b.jpg").as_bytes());
    put("Summer/b-edited.jpg", &picture(3));
    let album = json!({ "title": "Summer", "description": "", "access": "protected" });
    put("Summer/metadata.json", album.to_string().as_bytes());
    dir
}

fn start(cli: &Cli) -> (Server, String) {
    let server = Server::start_plain(cli, &[("FOTELA_DEBUG_TUNING", OsStr::new(TUNED))]).0;
    let admin = server.setup("anna", "Anna", PASSWORD);
    (server, admin)
}

fn ask(server: &Server, cookie: &str, folder: &Path, apply: bool, password: Option<&str>) -> Reply {
    let mut body = json!({ "source": "takeout", "folder": folder, "library": "family", "apply": apply });
    if let Some(password) = password {
        body["password"] = password.into();
    }
    server.post(MOVE, &body.to_string(), &[("Cookie", cookie)])
}

fn status(server: &Server, cookie: &str) -> Value {
    let reply = server.request(MOVE, &[("Cookie", cookie)]);
    assert_eq!(reply.status, 200);
    reply.json()
}

/// How the run that was started ended.
#[track_caller]
fn ended(server: &Server, cookie: &str) -> Value {
    let end = Instant::now() + Duration::from_secs(60);
    loop {
        let now = status(server, cookie);
        if now.get("running").is_none() {
            return now["last"].clone();
        }
        assert!(Instant::now() < end, "still running: {now}");
        std::thread::sleep(Duration::from_millis(25));
    }
}

fn error_of(reply: &Reply) -> String {
    reply.json()["error"].as_str().unwrap_or_default().to_owned()
}

#[test]
fn an_administrator_looks_through_an_export_and_then_imports_it_without_the_password_again() {
    let cli = Cli::new();
    let export = takeout(&cli);
    let (server, admin) = start(&cli);
    let first = status(&server, &admin);
    let google = json!({ "id": "takeout", "service": "Google Photos" });
    assert!(first["sources"].as_array().unwrap().contains(&google), "{first}");
    assert_eq!(first.as_object().unwrap().len(), 1, "nothing runs and nothing ran: {first}");

    // The import too needs the password while nothing was looked through.
    for apply in [false, true] {
        let reply = ask(&server, &admin, &export, apply, None);
        assert_eq!((reply.status, error_of(&reply)), (400, "\"password\" is missing".into()));
    }
    let wrong = ask(&server, &admin, &export, false, Some("not her password"));
    assert_eq!(wrong.status, 403);
    assert_eq!(status(&server, &admin), first);

    assert_eq!(ask(&server, &admin, &export, false, Some(PASSWORD)).status, 202);
    let looked = ended(&server, &admin);
    assert_eq!((&looked["apply"], &looked["library"]), (&json!(false), &json!("family")));
    assert!(looked["free"].as_u64().is_some_and(|free| free > 0), "{looked}");
    let files = &looked["report"]["files"];
    assert_eq!(
        (&files["total"], &files["new"], &files["another_copy"]),
        (&json!(4), &json!(2), &json!(1)),
        "{looked}"
    );
    assert_eq!(looked["report"]["albums"]["new"], json!({ "count": 1, "first": ["Summer"] }));
    assert!(cli.assets().is_empty(), "a check imports nothing");

    assert_eq!(ask(&server, &admin, &export, true, None).status, 202);
    let done = ended(&server, &admin);
    assert_eq!(done["report"]["applied"], true);
    assert_eq!(done["report"]["files"]["new"], 2, "{done}");
    assert_eq!(done["report"]["decided"]["favorite"]["recorded"], 2, "{done}");
    let albums = server.request("/api/v1/libraries/family/albums", &[("Cookie", &admin)]);
    assert!(String::from_utf8_lossy(&albums.body).contains("Summer"));

    // Another folder is another question.
    let other = cli.dir.path().join("export/Takeout");
    assert_eq!(ask(&server, &admin, &other, false, None).status, 400);
    // The same again adds nothing.
    assert_eq!(ask(&server, &admin, &export, true, None).status, 202);
    let again = ended(&server, &admin);
    assert_eq!(
        (&again["report"]["files"]["new"], &again["report"]["files"]["already_there"]),
        (&json!(0), &json!(3)),
        "{again}"
    );
}

#[test]
fn a_folder_that_is_no_export_ends_the_run_with_a_sentence_and_imports_nothing() {
    let cli = Cli::new();
    cli.write("a.jpg", &picture(1));
    let (server, admin) = start(&cli);
    assert_eq!(ask(&server, &admin, &cli.src(), true, Some(PASSWORD)).status, 202);
    let last = ended(&server, &admin);
    let why = last["refused"].as_str().unwrap_or_default();
    assert!(why.contains("watched folder") && why.contains("external library"), "{last}");
    assert!(last.get("report").is_none());
    assert!(cli.assets().is_empty());
}

#[test]
fn what_cannot_be_moved_in_is_refused_before_anything_starts() {
    let cli = Cli::new();
    let export = takeout(&cli);
    let shown = cli.dir.path().join("shown");
    std::fs::create_dir(&shown).unwrap();
    let args = ["library", "create", "shown", "--external", shown.to_str().unwrap()];
    cli.run(&args).ok();
    let (server, admin) = start(&cli);
    let good = json!({ "source": "takeout", "folder": export, "library": "family", "apply": false, "password": PASSWORD });
    let refused = |key: &str, value: Value| {
        let mut body = good.clone();
        body[key] = value;
        let reply = server.post(MOVE, &body.to_string(), &[("Cookie", &admin)]);
        assert_eq!(reply.status, 400, "{key}: {}", error_of(&reply));
        error_of(&reply)
    };
    assert!(refused("source", json!("folder")).contains("\"folder\""));
    assert!(refused("folder", json!("Takeout")).contains("absolute"));
    assert!(refused("folder", json!(cli.dir.path().join("missing"))).contains("is not a folder"));
    assert!(refused("folder", json!(cli.data().join("originals"))).contains("the data directory"));
    assert!(refused("library", json!("nobody")).contains("no library"));
    assert!(refused("library", json!("shown")).contains("external library"));
    assert!(refused("apply", json!("yes")).contains("apply"));
    assert!(refused("more", json!(1)).contains("more"));
    let now = status(&server, &admin);
    assert!(now.get("running").is_none() && now.get("last").is_none(), "{now}");
    let stop = server.post(&format!("{MOVE}/stop"), "{}", &[("Cookie", &admin)]);
    assert_eq!((stop.status, error_of(&stop)), (409, "nothing is being moved in".into()));
}

/// Restic, or `None` after saying that this was not tested.
fn restic() -> Option<PathBuf> {
    let found = std::env::var_os("FOTELA_BACKUP_TOOL_DIR")
        .map(|dir| PathBuf::from(dir).join(format!("restic{}", std::env::consts::EXE_SUFFIX)))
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

#[test]
fn a_backup_runs_while_photos_are_moved_in_and_both_finish() {
    let Some(_) = restic() else { return };
    let cli = Cli::new();
    let export = takeout(&cli);
    // Enough that the backup is asked for while they come in.
    for n in 10..400 {
        let name = export.join(format!("Takeout/Google Photos/Summer/n{n}.jpg"));
        std::fs::write(name, picture(n)).unwrap();
    }
    let (server, admin) = start(&cli);
    let cookie = [("Cookie", admin.as_str())];
    let repo = cli.dir.path().join("repo");
    std::fs::create_dir(&repo).unwrap();
    let body = json!({ "dir": repo, "external": false, "password": PASSWORD });
    assert_eq!(server.post("/api/backup/folder", &body.to_string(), &cookie).status, 200);

    assert_eq!(ask(&server, &admin, &export, true, Some(PASSWORD)).status, 202);
    assert_eq!(server.post("/api/backup/start", "{}", &cookie).status, 202);
    let during = status(&server, &admin);
    assert!(
        during.get("running").is_some(),
        "the import was over before the backup began: {during}"
    );
    assert_eq!(ask(&server, &admin, &export, true, None).status, 409);

    let done = ended(&server, &admin);
    assert_eq!(
        (&done["report"]["files"]["new"], &done["report"]["stopped"]),
        (&json!(392), &Value::Null),
        "{done}"
    );
    let end = Instant::now() + Duration::from_secs(60);
    loop {
        let jobs = server.request("/api/admin/jobs", &cookie).json();
        if jobs.get("running").is_none() {
            assert_eq!(jobs["last"]["backup"]["ok"], true, "{jobs}");
            break;
        }
        assert!(Instant::now() < end, "the backup still runs");
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn nothing_is_moved_in_without_an_account_whose_password_can_be_asked() {
    // With --no-login, and before the first account is made, whoever reaches the server administers
    // it: the password is what keeps them from having it read any folder.
    for args in [&[][..], &["--no-login"]] {
        let cli = Cli::new();
        let export = takeout(&cli);
        let tuned = [("FOTELA_DEBUG_TUNING", OsStr::new(TUNED))];
        let server = Server::start_plain_args(&cli, args, &tuned).0;
        for apply in [false, true] {
            assert_eq!(ask(&server, "", &export, apply, None).status, 400, "{args:?}");
            let reply = ask(&server, "", &export, apply, Some(PASSWORD));
            let refused = (403, "log in to move photos in".to_owned());
            assert_eq!((reply.status, error_of(&reply)), refused, "{args:?}");
        }
        let now = server.request(MOVE, &[]).json();
        assert!(now["sources"].is_array(), "{args:?}: {now}");
        assert!(now.get("running").is_none() && now.get("last").is_none(), "{args:?}: {now}");
        assert!(cli.assets().is_empty(), "{args:?}");
    }
}

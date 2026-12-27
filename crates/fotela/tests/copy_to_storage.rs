//! A copy of a backup whose originals go to a storage an administrator names, asked of the real
//! server, and that a copy keeps no other job waiting. Every test needs restic; without it they say
//! `NOT TESTED` (and fail when `FOTELA_TEST_BACKUP=works`).
#![cfg(not(windows))]

use crate::common::*;
use crate::storage_behind::TUNED;
use fotela_store::s3::pretend::{Pretend, Trouble};
use serde_json::{Value, json};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const PASSWORD: &str = "anna's long password";
/// Holds a copy up once the files are out of restic, and before anything goes to a storage.
const HELD: (&str, &str) = ("FOTELA_FAILPOINT", "backup.restored_files:pause=20000");

/// A library, an administrator and a backup folder with one backup.
struct World {
    cli: Cli,
    repo: PathBuf,
}

fn world() -> Option<World> {
    world_of(Cli::with_storage)
}

fn world_of(cli: impl FnOnce() -> Cli) -> Option<World> {
    let tool = std::env::var_os("FOTELA_BACKUP_TOOL_DIR")
        .map(PathBuf::from)
        .map(|d| d.join(format!("restic{}", std::env::consts::EXE_SUFFIX)))
        .filter(|p| p.is_file());
    let Some(tool) = tool else {
        eprintln!("no restic found: NOT TESTED");
        assert!(
            std::env::var("FOTELA_TEST_BACKUP").as_deref() != Ok("works"),
            "no restic was found"
        );
        return None;
    };
    eprintln!("exercised {}", tool.display());
    let cli = cli();
    cli.import().ok();
    let repo = cli.dir.path().join("backup");
    std::fs::create_dir(&repo).unwrap();
    let repo = repo.canonicalize().unwrap();
    cli.set_backup(&repo, false).ok();
    cli.run(&["backup", "push"]).ok();
    cli.run_with_input(&["account", "create", "anna", "--admin"], &format!("{PASSWORD}\n"))
        .ok();
    Some(World { cli, repo })
}

impl World {
    fn storage(&self) -> &Pretend {
        self.cli.storage.as_ref().unwrap()
    }

    fn at(&self, name: &str) -> PathBuf {
        self.cli.dir.path().join(name)
    }

    /// The copies of originals in the backup folder.
    fn copies(&self) -> Vec<PathBuf> {
        let root = self.repo.join("originals");
        let copies = list(&root)
            .into_iter()
            .filter(|f| !f.starts_with('.') && !f.ends_with(".part"));
        copies.map(|f| root.join(f)).collect()
    }
}

#[track_caller]
fn until(what: &str, mut done: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(120);
    while !done() {
        assert!(Instant::now() < end, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(25));
    }
}

fn len(path: &Path) -> u64 {
    std::fs::metadata(path).unwrap().len()
}

/// How many originals are in `folder` of the storage.
fn folder_of(storage: &Pretend, folder: &str) -> usize {
    let names = storage.originals().into_iter();
    names.filter(|name| name.starts_with(&format!("{folder}/"))).count()
}

/// What the page sends to name `folder` of the storage.
fn named(storage: &Pretend, folder: &str) -> Value {
    let access = storage.access(folder);
    json!({
        "endpoint": access.endpoint,
        "region": access.region,
        "bucket": access.bucket,
        "folder": access.folder,
        "key_id": access.key_id,
        "secret": *access.secret,
    })
}

#[track_caller]
fn tells_no_key(storage: &Pretend, said: &str) {
    let access = storage.access("");
    assert!(!said.contains(&*access.secret) && !said.contains(&access.key_id), "{said}");
}

/// A server and its administrator.
struct Page {
    server: Server,
    log: Captured,
    cookie: String,
}

impl Page {
    fn open(cli: &Cli, extra: &[(&str, &str)]) -> Page {
        let mut env = vec![
            ("FOTELA_DEBUG_TUNING", OsStr::new(TUNED)),
            ("FOTELA_DEBUG_ORIGINALS", OsStr::new("on")),
        ];
        env.extend(extra.iter().map(|(name, value)| (*name, OsStr::new(value))));
        let (server, log) = Server::start_captured(cli, &[], &env);
        let cookie = server.login("anna", PASSWORD);
        Page { server, log, cookie }
    }

    fn get(&self, path: &str) -> Value {
        let reply = self.server.request(path, &[("Cookie", &self.cookie)]);
        assert_eq!(reply.status, 200, "{path}: {}", String::from_utf8_lossy(&reply.body));
        reply.json()
    }

    fn post(&self, path: &str, body: Value) -> Reply {
        self.server.post(path, &body.to_string(), &[("Cookie", &self.cookie)])
    }

    #[track_caller]
    fn done(&self, path: &str, body: Value) -> Reply {
        let reply = self.post(path, body);
        let said = String::from_utf8_lossy(&reply.body);
        assert!(reply.status < 300, "{path}: {} {said}", reply.status);
        reply
    }

    fn jobs(&self) -> Value {
        self.get("/api/admin/jobs")
    }

    /// The list of backups, once it is read to its end.
    fn backups(&self) -> Value {
        until("the list to be read", || self.get("/api/backup/backups")["looking"] == false);
        self.get("/api/backup/backups")
    }

    fn newest(&self) -> Value {
        self.backups()["backups"][0]["backup_id"].clone()
    }

    fn copy(&self, id: &Value, dir: &Path, storage: Option<Value>) -> Reply {
        let mut body = json!({ "backup_id": id, "dir": dir, "password": PASSWORD });
        if let Some(storage) = storage {
            body["storage"] = storage;
        }
        self.post("/api/backup/copy", body)
    }

    #[track_caller]
    fn begin_copy(&self, id: &Value, dir: &Path, storage: Option<Value>) {
        let reply = self.copy(id, dir, storage);
        assert_eq!(reply.status, 202, "{}", String::from_utf8_lossy(&reply.body));
    }

    /// How the copy ended.
    fn ended(&self) -> Value {
        until("the copy to end", || self.jobs().get("beside").is_none());
        self.jobs()["last"]["copy"].clone()
    }

    /// Everything the server has logged, once it has ended.
    fn log(self) -> String {
        let Page { server, log, .. } = self;
        drop(server);
        String::from_utf8_lossy(&log.finish()).into_owned()
    }
}

#[test]
fn a_copy_into_another_folder_of_the_storage_is_made_and_its_key_is_told_nowhere() {
    let Some(world) = world() else { return };
    let storage = world.storage();
    let page = Page::open(&world.cli, &[HELD]);
    assert_eq!(page.backups()["into_storage"], true);
    let copy = world.at("copy");
    page.begin_copy(&page.newest(), &copy, Some(named(storage, "elsewhere")));

    let jobs = page.jobs();
    tells_no_key(storage, &jobs.to_string());
    assert!(jobs.get("running").is_none(), "{jobs:#}");
    let beside = &jobs["beside"];
    assert_eq!(beside["kind"], "copy", "{jobs:#}");
    let bucket = storage.access("").bucket;
    assert_eq!(beside["storage"], json!({ "bucket": bucket, "folder": "elsewhere" }));

    let ended = page.ended();
    tells_no_key(storage, &page.jobs().to_string());
    assert_eq!(
        (&ended["ok"], &ended["summary"]),
        (&json!(true), &json!("copied and checked")),
        "{ended:#}"
    );
    let findings = &ended["findings"];
    let access = storage.access("elsewhere");
    assert_eq!(
        findings["storage"],
        json!({ "endpoint": access.endpoint, "region": access.region, "bucket": access.bucket, "folder": "elsewhere" })
    );
    assert_eq!(
        (
            &findings["made"],
            &findings["errors"],
            &findings["not_sent"],
            &findings["not_sent_count"]
        ),
        (&json!(true), &json!(0), &json!([]), &json!(0)),
        "{findings:#}"
    );
    tells_no_key(storage, &page.log());

    assert_eq!(folder_of(storage, "elsewhere"), world.copies().len());
    let data = [("FOTELA_DATA", copy.as_os_str())];
    world.cli.run_with(&["verify", "--full"], &data).ok();
}

#[test]
fn what_is_wrong_with_a_storage_is_refused_with_its_code_and_nothing_is_made_or_changed() {
    let Some(world) = world() else { return };
    let storage = world.storage();
    storage.set_file("strange/holiday.txt", Some(b"mine"));
    let own = storage.originals()[0].split_once('/').unwrap().0.to_owned();
    let page = Page::open(&world.cli, &[]);
    let id = page.newest();
    let before = storage.names();
    let changed = |key: &str, value: String| {
        let mut to = named(storage, "elsewhere");
        to[key] = value.into();
        to
    };
    let nobody = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
    let cases = [
        ("storage_silent", changed("endpoint", format!("http://{nobody}"))),
        ("storage_address", changed("endpoint", "ftp://x".into())),
        ("storage_region", changed("region", String::new())),
        ("storage_bucket", changed("bucket", "two/parts".into())),
        ("storage_key", changed("secret", "another secret".into())),
        ("storage_used", changed("folder", own.clone())),
        ("storage_used", changed("folder", format!("{own}/inside"))),
        ("storage_folder", changed("folder", "strange".into())),
    ];
    let copy = world.at("copy");
    let refused = |code: &str, to: Value| {
        let reply = page.copy(&id, &copy, Some(to));
        let said = String::from_utf8_lossy(&reply.body).into_owned();
        assert_eq!((reply.status, &reply.json()["code"]), (400, &json!(code)), "{said}");
        tells_no_key(storage, &said);
        assert!(!said.contains("another secret"), "{said}");
        assert!(!copy.exists(), "{code}");
        assert_eq!(storage.names(), before, "{code}");
        let jobs = page.jobs();
        assert!(jobs.get("beside").is_none() && jobs["last"].get("copy").is_none(), "{jobs:#}");
    };
    for (code, to) in cases {
        refused(code, to);
    }
    storage.trouble(Trouble {
        replaces: true,
        ..Default::default()
    });
    refused("storage_replaces", named(storage, "elsewhere"));
    storage.trouble(Trouble::default());

    let mut lacking = named(storage, "elsewhere");
    lacking.as_object_mut().unwrap().remove("secret");
    refused("bad_request", lacking);
    refused("bad_request", changed("extra", "more".into()));

    page.begin_copy(&id, &copy, Some(named(storage, "elsewhere")));
    assert_eq!(page.ended()["ok"], true);
    let said = page.log();
    tells_no_key(storage, &said);
    assert!(!said.contains("another secret"), "{said}");
}

#[test]
fn while_a_copy_runs_a_backup_is_made_and_a_library_and_what_reads_the_backups_is_refused() {
    for into_storage in [false, true] {
        let Some(world) = world() else { return };
        let page = Page::open(&world.cli, &[HELD]);
        let id = page.newest();
        let storage = into_storage.then(|| named(world.storage(), "elsewhere"));
        // A folder with nothing else in it, so that only the copy speaks against it.
        let around = world.at("around");
        std::fs::create_dir(&around).unwrap();
        let copy = around.join("copy");
        page.begin_copy(&id, &copy, storage);
        until("the copy to be held up", || {
            page.log.has_said("failpoint backup.restored_files reached")
        });

        page.done("/api/backup/start", json!({}));
        until("the backup to end", || page.get("/api/backup").get("running").is_none());
        let backup = page.get("/api/backup");
        assert_eq!(backup["last"]["complete"], true, "{backup:#}");
        assert_ne!(backup["last"]["backup_id"], id);
        page.done("/api/admin/libraries", json!({ "slug": "pets" }));

        let other = world.at("other");
        std::fs::create_dir(&other).unwrap();
        let asked = [
            ("/api/backup/look", json!({ "full": false })),
            ("/api/backup/put-back", json!({ "look_id": "any" })),
            (
                "/api/backup/copy",
                json!({ "backup_id": id, "dir": world.at("second"), "password": PASSWORD }),
            ),
            (
                "/api/backup/folder",
                json!({ "dir": other, "external": false, "password": PASSWORD, "backup_password": "of the backup" }),
            ),
        ];
        for (path, body) in asked {
            let reply = page.post(path, body);
            assert_eq!(
                (reply.status, &reply.json()["error"]),
                (409, &json!("a backup is being copied")),
                "{path}"
            );
        }
        for (path, mut body) in [
            ("/api/admin/watch", json!({ "library": "pets", "delete_after_import": true })),
            ("/api/admin/libraries", json!({ "slug": "outside" })),
        ] {
            let name = if path.ends_with("watch") { "dir" } else { "external_root" };
            body["password"] = PASSWORD.into();
            for dir in [&copy, &around] {
                body[name] = dir.to_str().into();
                let reply = page.post(path, body.clone());
                let said = String::from_utf8_lossy(&reply.body).into_owned();
                assert_eq!(reply.status, 400, "{path}: {said}");
                assert!(said.contains("a backup is being copied to"), "{path}: {said}");
            }
        }
        let jobs = page.jobs();
        assert_eq!(jobs["beside"]["kind"], "copy", "{jobs:#}");
        assert_eq!(jobs["beside"].get("storage").is_some(), into_storage, "{jobs:#}");
        let ended = page.ended();
        assert_eq!(ended["ok"], true, "{ended:#}");
    }
}

#[test]
fn a_copy_into_a_storage_that_stops_answering_says_how_far_it_came_and_what_stays() {
    let Some(world) = world() else { return };
    let storage = world.storage();
    let page = Page::open(&world.cli, &[]);
    let id = page.newest();
    // Slow, so that it is away before the last is sent.
    storage.trouble(Trouble {
        slow_answers: Some(Duration::from_millis(300)),
        ..Default::default()
    });
    page.begin_copy(&id, &world.at("copy"), Some(named(storage, "elsewhere")));
    until("an original to be sent", || folder_of(storage, "elsewhere") > 0);
    storage.trouble(Trouble {
        away: true,
        ..Default::default()
    });
    let ended = page.ended();
    assert_eq!(ended["ok"], false, "{ended:#}");
    let findings = &ended["findings"];
    assert!(findings.get("made").is_none(), "{findings:#}");
    assert_eq!(
        (&findings["sent"], &findings["silent"], &findings["backup_id"]),
        (&json!(true), &json!(true), &id),
        "{findings:#}"
    );
    assert_eq!(findings["storage"]["folder"], "elsewhere");
    let count = |key: &str| findings[key].as_u64().unwrap();
    assert!(count("done") < count("total"), "{findings:#}");
    assert!(folder_of(storage, "elsewhere") > 0);
    assert!(!world.at("copy").join("instance.json").exists());
    tells_no_key(storage, &ended.to_string());
    tells_no_key(storage, &page.log());
}

#[test]
fn what_is_damaged_or_missing_in_the_backup_is_told_as_not_sent_by_library_and_file() {
    let Some(world) = world() else { return };
    let copies = world.copies();
    let (damaged, missing) = (&copies[0], &copies[1]);
    let mut bytes = std::fs::read(damaged).unwrap();
    let middle = bytes.len() / 2;
    bytes[middle] ^= 1;
    std::fs::write(damaged, bytes).unwrap();
    std::fs::remove_file(missing).unwrap();

    let page = Page::open(&world.cli, &[]);
    page.begin_copy(&page.newest(), &world.at("copy"), Some(named(world.storage(), "elsewhere")));
    let ended = page.ended();
    assert_eq!(
        (&ended["ok"], &ended["summary"]),
        (&json!(false), &json!("copied; 2 photos were not sent")),
        "{ended:#}"
    );
    let findings = &ended["findings"];
    assert_eq!(
        (&findings["made"], &findings["errors"], &findings["not_sent_count"]),
        (&json!(true), &json!(0), &json!(2)),
        "{findings:#}"
    );
    let not_sent = findings["not_sent"].as_array().unwrap();
    assert_eq!(not_sent.len(), 2, "{findings:#}");
    for (wrong, copy) in [("damaged", damaged), ("missing", missing)] {
        let one = not_sent.iter().find(|one| one["wrong"] == wrong).unwrap();
        assert_eq!(one["library"], "family");
        let name = copy.file_name().unwrap().to_str().unwrap();
        assert!(one["file"].as_str().unwrap().ends_with(name), "{one} {name}");
    }
    assert_eq!(folder_of(world.storage(), "elsewhere"), copies.len() - 2);
}

#[test]
fn the_list_says_the_bytes_of_the_originals_and_whether_a_copy_may_go_into_a_storage() {
    // Copies beside restic's files.
    let Some(world) = world() else { return };
    let bytes: u64 = world.copies().iter().map(|c| len(c)).sum();
    let found = Page::open(&world.cli, &[]).backups();
    assert_eq!(found["into_storage"], true, "{found:#}");
    assert_eq!(found["backups"][0]["originals_bytes"], bytes, "{found:#}");

    // Among restic's files: asked for after the list is read.
    let Some(world) = world_of(Cli::on_the_disk) else {
        return;
    };
    let originals = world.cli.original_paths();
    let bytes: u64 = originals.iter().map(|path| len(path)).sum();
    let page = Page::open(&world.cli, &[]);
    let found = page.backups();
    assert_eq!(found["into_storage"], true, "{found:#}");
    assert_eq!(found["backups"][0]["originals_bytes"], bytes, "{found:#}");
    // They go from there into a storage as copies do.
    let storage = Pretend::start();
    page.begin_copy(&page.newest(), &world.at("copy"), Some(named(&storage, "elsewhere")));
    let ended = page.ended();
    assert_eq!(ended["ok"], true, "{ended:#}");
    assert_eq!(folder_of(&storage, "elsewhere"), originals.len());

    let Some(world) = world_of(|| Cli::with(false)) else {
        return;
    };
    let page = Page::open(&world.cli, &[]);
    let found = page.backups();
    assert!(found.get("into_storage").is_none(), "{found:#}");
    assert!(found["backups"][0].get("originals_bytes").is_none(), "{found:#}");
    not_made_into_a_storage(&world, &page);
}

#[test]
fn a_server_that_was_not_told_to_use_storages_offers_none_and_makes_no_copy_into_one() {
    let Some(world) = world_of(Cli::on_the_disk) else {
        return;
    };
    let page = Page::open(&world.cli, &[("FOTELA_DEBUG_ORIGINALS", "")]);
    let found = page.backups();
    assert!(found.get("into_storage").is_none(), "{found:#}");
    not_made_into_a_storage(&world, &page);
    page.begin_copy(&page.newest(), &world.at("copy"), None);
    assert_eq!(page.ended()["ok"], true);
}

/// A copy into a storage that is named although none is offered.
fn not_made_into_a_storage(world: &World, page: &Page) {
    let storage = Pretend::start();
    let reply = page.copy(&page.newest(), &world.at("copy"), Some(named(&storage, "elsewhere")));
    let said = String::from_utf8_lossy(&reply.body).into_owned();
    assert_eq!(reply.status, 400, "{said}");
    assert!(!world.at("copy").exists());
    assert!(storage.names().is_empty(), "{:?}", storage.names());
}

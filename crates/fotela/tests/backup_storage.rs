//! A backup of originals that are in a storage, made by the real server: they are copied ahead
//! while joining, making a library and emptying the trash go on, putting files back keeps nothing
//! else waiting, and the trash is only emptied while the newest backup's copies are there. Every test needs restic; without it they say
//! `NOT TESTED` (and fail when `FOTELA_TEST_BACKUP=works`).
#![cfg(not(windows))]

use crate::common::*;
use crate::storage_behind::TUNED;
use fotela_media::testkit::{JpegSpec, jpeg};
use fotela_store::backup::{Busy, Taken};
use serde_json::{Value, json};
use std::ffi::OsStr;
use std::path::PathBuf;
use std::time::{Duration, Instant};

const PASSWORD: &str = "anna's long password";
const BEN: &str = "ben's long password";
/// Pauses once, after the first original that is copied.
const HELD: (&str, &str) = ("FOTELA_FAILPOINT", "backup.copied_one:pause=4000");
/// Longer, for the emptying, which runs restic.
const HELD_LONG: (&str, &str) = ("FOTELA_FAILPOINT", "backup.copied_one:pause=10000");

/// An encrypted library with its originals in a storage, an administrator and a backup folder.
struct World {
    cli: Cli,
    repo: PathBuf,
}

fn world() -> Option<World> {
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
    let cli = Cli::with_storage();
    cli.import().ok();
    let repo = cli.dir.path().join("backup");
    std::fs::create_dir(&repo).unwrap();
    let repo = repo.canonicalize().unwrap();
    cli.set_backup(&repo, false).ok();
    Some(World { cli, repo })
}

impl World {
    fn account(&self) {
        self.cli
            .run_with_input(&["account", "create", "anna", "--admin"], &format!("{PASSWORD}\n"))
            .ok();
    }

    /// Three more photos, which no backup has yet.
    fn more(&self) {
        for n in 0..3 {
            let bytes = jpeg(&JpegSpec {
                date_time_original: Some("2022:03:04 05:06:07"),
                payload: format!("more {n}").as_bytes(),
                ..Default::default()
            });
            self.cli.write(&format!("more/{n}.jpg"), &bytes);
        }
        self.cli.import().ok();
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

fn serve(cli: &Cli, tuning: &str, extra: &[(&str, &str)]) -> (Server, Captured) {
    let mut env = vec![
        ("FOTELA_DEBUG_TUNING", OsStr::new(tuning)),
        ("FOTELA_DEBUG_ORIGINALS", OsStr::new("on")),
    ];
    env.extend(extra.iter().map(|(name, value)| (*name, OsStr::new(value))));
    Server::start_captured(cli, &[], &env)
}

#[track_caller]
fn until(what: &str, mut done: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(120);
    while !done() {
        assert!(Instant::now() < end, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(25));
    }
}

/// A server and its administrator.
struct Page {
    server: Server,
    log: Captured,
    cookie: String,
}

impl Page {
    fn open(cli: &Cli, tuning: &str, extra: &[(&str, &str)]) -> Page {
        let (server, log) = serve(cli, tuning, extra);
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

    fn backup(&self) -> Value {
        self.get("/api/backup")
    }

    /// Start a backup, and wait until it is held up while it copies ahead.
    fn start_held(&self) {
        self.done("/api/backup/start", json!({}));
        until("the copying to be held up", || {
            self.log.has_said("failpoint backup.copied_one reached")
        });
        self.assert_copying();
    }

    #[track_caller]
    fn assert_copying(&self) {
        let now = self.backup();
        let running = &now["running"];
        assert_eq!(running["step"], "originals", "{now:#}");
        // The one that is held up is not counted yet.
        assert!(running["files_done"].as_u64() < running["files_total"].as_u64(), "{now:#}");
    }

    /// Somebody joins, a library is made and a watched folder is added.
    #[track_caller]
    fn others_go_on(&self, world: &World) {
        self.done("/api/admin/libraries", json!({ "slug": "pets" }));
        let invitation = json!({
            "name": "Ben",
            "role": "member",
            "grants": [{ "library": "family", "level": "reader" }],
            "own_library": false,
        });
        let token = self.done("/api/v1/invitations", invitation).json()["token"].clone();
        let joining = json!({ "token": token, "login": "ben", "name": "Ben", "password": BEN });
        let joined = self.server.post("/api/join", &joining.to_string(), &[]);
        assert!(joined.status < 300, "{}", String::from_utf8_lossy(&joined.body));
        let watched = world.cli.dir.path().join("watched");
        std::fs::create_dir(&watched).unwrap();
        let folder = json!({ "dir": watched, "library": "family", "delete_after_import": false, "password": PASSWORD });
        self.done("/api/admin/watch", folder);
    }

    /// Look for what is missing, and begin to put it back.
    fn put_back(&self) -> Value {
        self.done("/api/backup/look", json!({ "full": false }));
        until("the look to end", || self.get("/api/backup/look").get("look_id").is_some());
        let found = self.get("/api/backup/look");
        self.done("/api/backup/put-back", json!({ "look_id": found["look_id"] }));
        found
    }

    #[track_caller]
    fn assert_putting_back(&self) {
        let jobs = self.get("/api/admin/jobs");
        assert_eq!(jobs["beside"]["kind"], "put_back", "{jobs:#}");
    }

    /// How the backup that runs ended.
    fn finished(&self) -> Value {
        until("the backup to end", || self.backup().get("running").is_none());
        let now = self.backup();
        assert!(now.get("failed").is_none(), "{now:#}");
        now["last"].clone()
    }

    fn known(&self) {
        until("the last backup to be found", || self.backup().get("last").is_some());
    }

    fn trash(&self, asset: &str) {
        let op = json!({ "op_id": "01JDXN00000000000000000911", "op": "asset.trash", "args": { "assets": [asset] } });
        self.done("/api/v1/libraries/family/ops", op);
    }

    /// Empty the trash and say how that went.
    fn empty(&self) -> Value {
        self.done("/api/admin/trash/empty", json!({ "password": PASSWORD }));
        until("the emptying to end", || self.get("/api/admin/jobs").get("running").is_none());
        self.get("/api/admin/jobs")["last"]["trash"].clone()
    }
}

/// Nothing is kept in the trash for any time.
fn at_once() -> String {
    format!("{TUNED},trash_retention_s=0")
}

#[test]
fn while_originals_are_copied_ahead_somebody_joins_and_a_library_is_made() {
    let Some(world) = world() else { return };
    world.account();
    let page = Page::open(&world.cli, TUNED, &[HELD]);
    page.start_held();
    page.others_go_on(&world);
    page.assert_copying();
    assert_eq!(page.finished()["complete"], true);
}

#[test]
fn while_originals_are_copied_ahead_the_trash_is_emptied_and_the_backup_is_complete() {
    let Some(world) = world() else { return };
    world.account();
    world.cli.run(&["backup", "push"]).ok();
    let asset = world.cli.assets()[0].0.clone();
    world.more();
    let before = world.cli.sidecar_paths().len();
    let page = Page::open(&world.cli, &at_once(), &[HELD_LONG]);
    page.known();
    page.trash(&asset);
    page.start_held();
    let emptied = page.empty();
    assert_eq!(emptied["ok"], true, "{emptied}");
    assert_eq!(world.cli.sidecar_paths().len(), before - 1);
    page.assert_copying();
    let last = page.finished();
    assert_eq!(last["complete"], true, "{last:#}");
    assert_eq!(last["problem_count"], 0);
}

#[test]
fn while_originals_are_copied_ahead_a_second_backup_another_folder_a_copy_and_putting_back_are_told_that_one_runs() {
    let Some(world) = world() else { return };
    world.account();
    let page = Page::open(&world.cli, TUNED, &[HELD]);
    page.start_held();
    let (other, copy) = (world.cli.dir.path().join("other"), world.cli.dir.path().join("copy"));
    std::fs::create_dir(&other).unwrap();
    let asked = [
        ("/api/backup/start", json!({})),
        (
            "/api/backup/folder",
            json!({ "dir": other, "external": false, "password": PASSWORD, "backup_password": "of the backup" }),
        ),
        (
            "/api/backup/copy",
            json!({ "backup_id": "any", "dir": copy, "password": PASSWORD }),
        ),
        ("/api/backup/look", json!({ "full": false })),
        ("/api/backup/put-back", json!({ "look_id": "any" })),
    ];
    for (path, body) in asked {
        let reply = page.post(path, body);
        assert_eq!(
            (reply.status, &reply.json()["error"]),
            (409, &json!("a backup is running")),
            "{path}"
        );
    }
    // No job holds the desk meanwhile: it is the backup itself that they were told of.
    assert!(page.get("/api/admin/jobs").get("running").is_none());
    page.assert_copying();
    assert_eq!(page.finished()["complete"], true);
}

/// Only lease mode has a signal stop a backup before the process ends.
#[cfg(unix)]
#[test]
fn a_server_that_is_stopped_while_it_copies_ends_soon_and_the_next_backup_fetches_only_the_rest() {
    use fotela_store::s3::pretend::Trouble;
    let Some(world) = world() else { return };
    let storage = world.cli.storage.as_ref().unwrap();
    let away = Trouble {
        away: true,
        ..Default::default()
    };
    // What waits in the data directory is copied first. The rest then waits for the storage,
    // which holds the copying up: the failpoint holds up only one of those who copy.
    storage.trouble(away);
    world.more();
    // The way the lock's mode is changed, with every process stopped.
    std::fs::remove_file(world.cli.data().join(".fotela-lock/mode")).unwrap();
    let lease = [("FOTELA_LOCK", "lease")];
    let patient = format!("{TUNED},originals_pause_ms=60000");
    let (mut server, log) = serve(&world.cli, &patient, &lease);
    let reply = server.post("/api/backup/start", "{}", &[]);
    assert_eq!(reply.status, 202, "{}", String::from_utf8_lossy(&reply.body));
    until("those that wait to be copied", || world.copies().len() == 3);
    assert!(server.request("/api/backup", &[]).json().get("running").is_some());

    let asked = Instant::now();
    let kill = std::process::Command::new("kill")
        .args(["-s", "TERM", &server.child.id().to_string()])
        .status()
        .unwrap();
    assert!(kill.success());
    until("the server to end", || server.child.try_wait().unwrap().is_some());
    let taken = asked.elapsed();
    // It waits three seconds at most for a backup that does not stop.
    assert!(taken < Duration::from_millis(2500), "{taken:?}");
    let said = String::from_utf8_lossy(&log.finish()).into_owned();
    assert!(said.contains("stopping: "), "{said}");
    assert_eq!(world.copies().len(), 3, "what was copied stays");

    let kept = world.copies();
    let written = |copies: &[PathBuf]| -> Vec<_> {
        let of = |copy: &PathBuf| std::fs::metadata(copy).unwrap().modified().unwrap();
        copies.iter().map(of).collect()
    };
    let before = written(&kept);
    let mut there = storage.originals();
    there.retain(|name| !name.ends_with("/greeting"));
    assert!(!there.is_empty(), "nothing was left to fetch");

    storage.trouble(Trouble::default());
    let (server, _log) = serve(&world.cli, TUNED, &lease);
    storage.asked();
    let reply = server.post("/api/backup/start", "{}", &[]);
    assert_eq!(reply.status, 202, "{}", String::from_utf8_lossy(&reply.body));
    let status = || server.request("/api/backup", &[]).json();
    until("the next backup to end", || status().get("running").is_none());
    assert_eq!(status()["last"]["complete"], true, "{:#}", status());
    // Each of those in the storage once, and those that had a copy were not written again.
    let asked = storage.asked();
    for name in &there {
        let times = asked.iter().filter(|line| **line == format!("GET {name}")).count();
        assert_eq!(times, 1, "{name}: {asked:#?}");
    }
    assert_eq!(world.copies().len(), there.len() + 3);
    assert_eq!(written(&kept), before);
}

/// Holds putting back up after its first batch, while it has the claim on the copies.
const PUTTING_BACK: (&str, &str) = ("FOTELA_FAILPOINT", "backup.put_back_batch:pause=20000");

/// A backup of all, and then an original that the storage lost.
fn lost_one(world: &World) {
    world.account();
    world.cli.run(&["backup", "push"]).ok();
    let storage = world.cli.storage.as_ref().unwrap();
    storage.set_file(&photos(storage)[0], None);
}

fn photos(storage: &fotela_store::s3::pretend::Pretend) -> Vec<String> {
    let mut names = storage.originals();
    names.retain(|name| !name.ends_with("/greeting"));
    names
}

#[test]
fn while_files_are_put_back_somebody_joins_a_library_is_made_and_a_verify_and_a_backup_run_to_their_end() {
    let Some(world) = world() else { return };
    lost_one(&world);
    let page = Page::open(&world.cli, TUNED, &[PUTTING_BACK]);
    page.known();
    page.put_back();
    until("the putting back to be held up", || {
        page.log.has_said("failpoint backup.put_back_batch reached")
    });
    page.others_go_on(&world);
    page.done("/api/admin/verify", json!({ "full": false }));
    until("the verify to end", || page.get("/api/admin/jobs").get("running").is_none());
    let before = page.backup()["last"]["backup_id"].clone();
    page.done("/api/backup/start", json!({}));
    let last = page.finished();
    assert_eq!(last["complete"], true, "{last:#}");
    assert_ne!(last["backup_id"], before);
    page.assert_putting_back();
    // What the two of them claimed is kept until the later one has ended.
    let taken = |what| Busy::take(&world.repo, what).unwrap();
    assert!(matches!(taken("prune"), Taken::Held(held) if held.what == "put-back"));

    until("the putting back to end", || {
        page.get("/api/admin/jobs").get("beside").is_none()
    });
    let jobs = page.get("/api/admin/jobs");
    let ended = &jobs["last"]["put_back"];
    assert_eq!(
        (&ended["ok"], &ended["findings"]["done"]),
        (&json!(true), &json!(1)),
        "{ended:#}"
    );
    assert!(matches!(taken("prune"), Taken::Got(_)));
}

#[test]
fn while_files_are_put_back_a_look_a_second_putting_back_a_copy_and_another_folder_are_refused() {
    let Some(world) = world() else { return };
    lost_one(&world);
    let page = Page::open(&world.cli, TUNED, &[PUTTING_BACK]);
    let found = page.put_back();
    let (other, copy) = (world.cli.dir.path().join("other"), world.cli.dir.path().join("copy"));
    std::fs::create_dir(&other).unwrap();
    let asked = [
        (
            "/api/backup/folder",
            json!({ "dir": other, "external": false, "password": PASSWORD, "backup_password": "of the backup" }),
        ),
        (
            "/api/backup/copy",
            json!({ "backup_id": "any", "dir": copy, "password": PASSWORD }),
        ),
        ("/api/backup/look", json!({ "full": false })),
        ("/api/backup/put-back", json!({ "look_id": found["look_id"] })),
    ];
    for (path, body) in asked {
        let reply = page.post(path, body);
        assert_eq!(
            (reply.status, &reply.json()["error"]),
            (409, &json!("missing files are being put back")),
            "{path}"
        );
    }
    page.assert_putting_back();
}

/// Only lease mode has a signal stop a job before the process ends.
#[cfg(unix)]
#[test]
fn a_server_that_is_stopped_while_putting_back_waits_for_room_ends_soon_and_the_rest_follows() {
    use fotela_store::s3::pretend::Trouble;
    let Some(world) = world() else { return };
    world.more();
    world.cli.run(&["backup", "push"]).ok();
    let storage = world.cli.storage.as_ref().unwrap();
    let lost = photos(storage);
    lost.iter().for_each(|name| storage.set_file(name, None));
    std::fs::remove_file(world.cli.data().join(".fotela-lock/mode")).unwrap();
    let lease = [("FOTELA_LOCK", "lease")];
    // One original may wait for the storage, and nothing gives up.
    let tight = format!("{TUNED},originals_pause_ms=60000,originals_waiting_bytes=1");
    let (mut server, log) = serve(&world.cli, &tight, &lease);
    let get = |server: &Server, path: &str| server.request(path, &[]).json();
    let look = |server: &Server| {
        assert_eq!(server.post("/api/backup/look", r#"{"full":false}"#, &[]).status, 202);
        until("the look to end", || get(server, "/api/backup/look").get("look_id").is_some());
        get(server, "/api/backup/look")
    };
    let put = |server: &Server, found: &Value| {
        let body = json!({ "look_id": found["look_id"] }).to_string();
        assert_eq!(server.post("/api/backup/put-back", &body, &[]).status, 202);
    };
    let found = look(&server);
    assert_eq!(found["held"], lost.len(), "{found:#}");
    // It takes nothing, so that the first one keeps the room.
    storage.trouble(Trouble {
        away: true,
        ..Default::default()
    });
    put(&server, &found);
    until("the first one to be back", || {
        get(&server, "/api/admin/jobs")["beside"]["progress"]["done"] == 1
    });

    let asked = Instant::now();
    let kill = std::process::Command::new("kill")
        .args(["-s", "TERM", &server.child.id().to_string()])
        .status()
        .unwrap();
    assert!(kill.success());
    until("the server to end", || server.child.try_wait().unwrap().is_some());
    let taken = asked.elapsed();
    assert!(taken < Duration::from_millis(2500), "{taken:?}");
    drop(log);

    storage.trouble(Trouble::default());
    let (server, _log) = serve(&world.cli, TUNED, &lease);
    let found = look(&server);
    assert_eq!(found["held"], lost.len() - 1, "{found:#}");
    put(&server, &found);
    until("the rest to be back", || {
        get(&server, "/api/admin/jobs").get("beside").is_none()
    });
    let ended = get(&server, "/api/admin/jobs");
    assert_eq!(ended["last"]["put_back"]["ok"], true, "{ended:#}");
    until("all to be in the storage", || photos(storage) == lost);
}

/// The newest backup lacks a copy: nothing is emptied until the next backup.
fn kept_until_the_next_backup(world: &World) {
    let asset = world.cli.assets()[0].0.clone();
    let before = world.cli.sidecar_paths().len();
    let page = Page::open(&world.cli, &at_once(), &[]);
    page.known();
    page.trash(&asset);
    let kept = page.empty();
    let said = kept["summary"].as_str().unwrap();
    let why = format!(
        "nothing more was emptied: the newest backup in {} lacks originals it had; \
         nothing is deleted for good until a backup is complete",
        world.repo.display()
    );
    assert_eq!((&kept["ok"], said), (&json!(false), &*why));
    assert_eq!(world.cli.sidecar_paths().len(), before);

    page.done("/api/backup/start", json!({}));
    assert_eq!(page.finished()["complete"], true);
    let emptied = page.empty();
    assert_eq!(emptied["ok"], true, "{emptied}");
    assert_eq!(world.cli.sidecar_paths().len(), before - 1);
}

#[test]
fn the_trash_waits_while_a_copy_of_the_newest_backup_is_missing_and_goes_on_after_the_next_backup() {
    let Some(world) = world() else { return };
    world.account();
    world.cli.run(&["backup", "push"]).ok();
    std::fs::remove_file(&world.copies()[0]).unwrap();
    kept_until_the_next_backup(&world);
}

#[test]
fn a_daily_round_kept_by_a_missing_copy_is_recorded_once_and_empties_after_the_next_backup() {
    let Some(world) = world() else { return };
    world.account();
    world.cli.run(&["backup", "push"]).ok();
    std::fs::remove_file(&world.copies()[0]).unwrap();
    let asset = world.cli.assets()[0].0.clone();
    let before = world.cli.sidecar_paths().len();
    let tuning = format!("{},trash_empty_first_ms=0,trash_empty_every_ms=200", at_once());
    let env = [
        ("FOTELA_DEBUG_TUNING", OsStr::new(&tuning)),
        ("FOTELA_DEBUG_ORIGINALS", OsStr::new("on")),
    ];
    let (server, log) = Server::start_captured(&world.cli, &["--empty-trash"], &env);
    let cookie = server.login("anna", PASSWORD);
    let page = Page { server, log, cookie };
    page.known();
    page.trash(&asset);
    // The log of an encrypted library says no more.
    const SAID: &str = "trash: nothing more was emptied";
    until("the daily round to say that it emptied nothing", || page.log.has_said(SAID));
    let round = || page.get("/api/admin/jobs")["last"]["trash"].clone();
    until("the round to be recorded", || round().get("summary").is_some());
    let first = round();
    assert_eq!(first["ok"], false, "{first}");
    assert!(
        first["summary"].as_str().unwrap().contains("lacks originals it had"),
        "{first}"
    );
    std::thread::sleep(Duration::from_secs(5));
    assert_eq!(round(), first, "several rounds later");

    page.done("/api/backup/start", json!({}));
    assert_eq!(page.finished()["complete"], true);
    until("the daily round to empty the trash", || round()["ok"] == true);
    assert_eq!(world.cli.sidecar_paths().len(), before - 1);
    let Page { server, log, .. } = page;
    drop(server);
    let said = String::from_utf8_lossy(&log.finish()).into_owned();
    assert_eq!(said.matches(SAID).count(), 1, "said once: {said}");
}

#[test]
fn the_trash_waits_after_a_full_verify_put_a_copy_aside_and_goes_on_after_the_next_backup() {
    let Some(world) = world() else { return };
    world.account();
    world.cli.run(&["backup", "push"]).ok();
    let copy = world.copies()[0].clone();
    let mut bytes = std::fs::read(&copy).unwrap();
    let middle = bytes.len() / 2;
    bytes[middle] ^= 1;
    std::fs::write(&copy, bytes).unwrap();
    let repo = world.repo.to_str().unwrap();
    let verify = ["backup", "verify", "--from", repo, "--full", "--password-stdin"];
    let found = world.cli.run_with_input(&verify, "of the backup\n");
    assert_eq!(found.code, 1, "{}{}", found.stdout, found.stderr);
    assert!(!copy.exists(), "it was put aside");
    kept_until_the_next_backup(&world);
}

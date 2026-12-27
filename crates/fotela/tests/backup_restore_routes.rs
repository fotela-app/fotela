//! What the page shows of the backups and does with them, asked of the real
//! binary: the list, a copy in a new folder, and looking for and putting back
//! what is missing. Past the first checks restic is needed; without it they
//! say `NOT TESTED` (and fail when `FOTELA_TEST_BACKUP=works`).

use crate::common;
use common::*;
use fotela_store::backup::{Busy, Taken};
use serde_json::{Value, json};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const PASSWORD: &str = "correct horse";
const TUNED: &str = "durable=0,password_memory_kib=64,password_passes=1";

fn restic() -> bool {
    let found = std::env::var_os("FOTELA_BACKUP_TOOL_DIR")
        .map(|d| PathBuf::from(d).join(format!("restic{}", std::env::consts::EXE_SUFFIX)))
        .is_some_and(|p| p.is_file());
    if !found {
        eprintln!("no restic found: NOT TESTED");
        assert!(
            std::env::var("FOTELA_TEST_BACKUP").as_deref() != Ok("works"),
            "no restic was found"
        );
    }
    found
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

/// A server with the administrator `anna`, an external library `trips`, and a
/// backup folder.
struct World {
    cli: Cli,
    server: Server,
    cookie: String,
}

impl World {
    fn new(external: bool, env: &[(&str, &OsStr)]) -> World {
        World::of(Cli::new(), external, env)
    }

    fn of(cli: Cli, external: bool, env: &[(&str, &OsStr)]) -> World {
        for n in 0..3u8 {
            let mut bytes = fotela_media::testkit::photo_jpeg(&Default::default(), 64, 32);
            bytes.push(n);
            cli.write(&format!("{n}.jpg"), &bytes);
        }
        let trips = cli.dir.path().join("trips");
        std::fs::create_dir(&trips).unwrap();
        let photo = fotela_media::testkit::photo_jpeg(&Default::default(), 96, 32);
        std::fs::write(trips.join("theirs.jpg"), photo).unwrap();
        for args in [
            vec!["import", cli.src().to_str().unwrap(), "--library", "family"],
            vec!["library", "create", "trips", "--external", trips.to_str().unwrap()],
            vec!["scan", "--library", "trips"],
        ] {
            cli.run_with(&args, env).ok();
        }
        let mut all = vec![("FOTELA_DEBUG_TUNING", OsStr::new(TUNED))];
        all.extend_from_slice(env);
        let server = Server::start_plain_args(&cli, &[], &all).0;
        let cookie = server.setup("anna", "Anna", PASSWORD);
        let world = World { cli, server, cookie };
        world.set_folder("repo", external);
        world
    }

    /// Stop the server, if it still runs, and start it again, logged in: the cookie is by port.
    fn again(self, env: &[(&str, &OsStr)]) -> World {
        let World { cli, server, .. } = self;
        drop(server);
        let mut all = vec![("FOTELA_DEBUG_TUNING", OsStr::new(TUNED))];
        all.extend_from_slice(env);
        let server = Server::start_plain_args(&cli, &[], &all).0;
        let cookie = server.login("anna", PASSWORD);
        World { cli, server, cookie }
    }

    fn at(&self, name: &str) -> PathBuf {
        self.cli.dir.path().join(name)
    }

    fn set_folder(&self, name: &str, external: bool) {
        std::fs::create_dir(self.at(name)).unwrap();
        let mut body = json!({ "dir": self.at(name), "external": external, "password": PASSWORD });
        if let (true, Some(password)) = (external, self.cli.backup_password()) {
            body["backup_password"] = json!(password);
        }
        let set = self.post("/api/backup/folder", body);
        assert_eq!(set.status, 200, "{}", text(&set));
    }

    fn get(&self, path: &str) -> Value {
        let reply = self.server.request(path, &[("Cookie", &self.cookie)]);
        assert_eq!(reply.status, 200, "{path}: {}", text(&reply));
        reply.json()
    }

    fn post(&self, path: &str, body: Value) -> Reply {
        self.server.post(path, &body.to_string(), &[("Cookie", &self.cookie)])
    }

    /// Start a job and wait for it; how it ended.
    fn job(&self, kind: &str, path: &str, body: Value) -> Value {
        let begun = self.post(path, body);
        assert_eq!(begun.status, 202, "{}", text(&begun));
        self.ended(kind)
    }

    fn ended(&self, kind: &str) -> Value {
        // A backup that copies originals ahead is in the list of jobs only after that.
        // Putting back runs beside the desk.
        until("the job did not end", || {
            let jobs = || self.get("/api/admin/jobs");
            self.get("/api/backup").get("running").is_none() && jobs().get("running").is_none() && jobs().get("beside").is_none()
        });
        self.get("/api/admin/jobs")["last"][kind].clone()
    }

    /// Make a backup; the list once it has it.
    fn backup(&self) -> Value {
        let before = self.settled()["backups"].as_array().map_or(0, Vec::len);
        assert_eq!(self.job("backup", "/api/backup/start", json!({}))["ok"], true);
        until("the list did not get the backup", || {
            self.settled()["backups"].as_array().map_or(0, Vec::len) == before + 1
        });
        self.settled()
    }

    fn settled(&self) -> Value {
        until("the list was not read", || {
            self.get("/api/backup/backups")["looking"] == false
        });
        self.get("/api/backup/backups")
    }

    fn copy(&self, id: &Value, dir: &Path, external: Option<&Path>, password: &str) -> Reply {
        let mut body = json!({ "backup_id": id, "dir": dir, "password": password });
        if let Some(external) = external {
            body["external_dir"] = json!(external);
        }
        self.post("/api/backup/copy", body)
    }

    /// Where an original of `family` lies, or would if it were not in a storage.
    fn original(&self) -> PathBuf {
        let Some(storage) = &self.cli.storage else {
            return self.cli.original_paths().remove(0);
        };
        let name = storage.originals().remove(0);
        let name = name.rsplit('/').next().unwrap();
        let folder = self.cli.data().join("originals").join(self.cli.family_folder());
        folder.join(&name[..2]).join(name)
    }

    /// The name in the storage of the original at `path`, when it lies there.
    fn there(&self, path: &Path) -> Option<String> {
        let end = format!("/{}", path.file_name().unwrap().to_str().unwrap());
        let names = self.cli.storage.as_ref()?.originals();
        names.into_iter().find(|name| name.ends_with(&end))
    }

    /// Whether the original at `path` is here or in the storage.
    fn has(&self, path: &Path) -> bool {
        path.exists() || self.there(path).is_some()
    }

    /// Removes the original at `path`, where it lies.
    fn lose(&self, path: &Path) {
        match self.there(path).filter(|_| !path.exists()) {
            Some(name) => self.cli.storage.as_ref().unwrap().set_file(&name, None),
            None => std::fs::remove_file(path).unwrap(),
        }
    }
}

#[test]
fn the_list_has_each_backup_with_what_it_added_and_the_room_they_take() {
    if !restic() {
        return;
    }
    let w = World::new(true, &[]);
    assert_eq!(w.settled()["backups"], json!([]));
    w.backup();
    let found = w.backup();
    let backups = found["backups"].as_array().unwrap();
    assert_eq!(backups.len(), 2, "{found}");
    assert!(backups[0]["time"].as_str() >= backups[1]["time"].as_str());
    assert_eq!(backups[0]["complete"], true);
    let added = |n: usize| backups[n]["figures"]["added"].as_u64().unwrap();
    assert!(added(0) < added(1), "the second had nothing new: {found}");
    assert_eq!(backups[0]["external"]["libraries"], json!(["trips"]));
    assert!(
        found["bytes"].as_u64().unwrap() > 0 && found["disk"]["free"].is_u64(),
        "{found}"
    );
    assert!(found.get("problem").is_none(), "{found}");
}

#[test]
fn a_copy_is_made_beside_the_running_library_also_with_a_cache_folder_of_its_own() {
    if !restic() {
        return;
    }
    let cache = tempfile::tempdir().unwrap();
    let w = World::new(true, &[("FOTELA_CACHE", cache.path().as_os_str())]);
    let id = w.backup()["backups"][0]["backup_id"].clone();
    let cached = || std::fs::read_dir(cache.path()).unwrap().count();
    let before = cached();
    let (dir, external) = (w.at("copy"), w.at("their-files"));
    let refused = |dir: &Path, external: Option<&Path>, password: &str| {
        let reply = w.copy(&id, dir, external, password);
        assert!(!dir.exists() || dir.starts_with(w.cli.data()), "nothing is made");
        (reply.status, reply.json()["error"].as_str().unwrap().to_owned())
    };
    assert_eq!(refused(&dir, None, "wrong").0, 403);
    assert_eq!(refused(&w.cli.data().join("copy"), None, PASSWORD).0, 400);
    assert_eq!(refused(&w.at("trips").join("copy"), None, PASSWORD).0, 400);
    assert_eq!(refused(&dir, Some(&dir.join("inside")), PASSWORD).0, 400);
    assert_eq!(w.copy(&json!("nonesuch"), &dir, None, PASSWORD).status, 400);
    assert_eq!(w.get("/api/admin/jobs")["last"].get("copy"), None, "a refusal leaves no job");

    let begun = w.copy(&id, &dir, Some(&external), PASSWORD);
    assert_eq!(begun.status, 202, "{}", text(&begun));
    let ended = w.ended("copy");
    assert_eq!(
        (&ended["ok"], &ended["summary"]),
        (&json!(true), &json!("copied and checked")),
        "{ended}"
    );
    assert_eq!(ended["findings"]["dir"], json!(dir));
    assert_eq!(ended["findings"]["external_not_restored"], json!([]));
    assert!(dir.join("instance.json").is_file() && dir.join("db/index.db").is_file());
    assert!(external.join("trips/theirs.jpg").is_file());
    assert_eq!(cached(), before, "the copy keeps its index in itself");
    assert_eq!(list(&dir.join("originals")), list(&w.cli.data().join("originals")));
    // The server goes on with its own library.
    assert_eq!(w.backup()["backups"].as_array().unwrap().len(), 2);
}

#[test]
fn a_folder_for_external_files_is_refused_when_the_backup_has_none() {
    if !restic() {
        return;
    }
    let w = World::new(false, &[]);
    let id = w.backup()["backups"][0]["backup_id"].clone();
    let reply = w.copy(&id, &w.at("copy"), Some(&w.at("theirs")), PASSWORD);
    assert_eq!(reply.status, 400, "{}", text(&reply));
    assert!(!w.at("copy").exists());
}

#[test]
fn what_a_look_found_is_put_back_once_and_only_as_the_last_look_found_it() {
    if !restic() {
        return;
    }
    let w = World::new(false, &[]);
    w.backup();
    assert_eq!(w.get("/api/backup/look"), json!({}));
    let path = w.original();
    let bytes = w.cli.opened(&path);
    w.lose(&path);
    w.job("look", "/api/backup/look", json!({ "full": false }));
    let old = w.get("/api/backup/look")["look_id"].clone();
    w.job("look", "/api/backup/look", json!({ "full": true }));
    let found = w.get("/api/backup/look");
    assert_eq!((&found["count"], &found["held"]), (&json!(1), &json!(1)), "{found}");
    assert_eq!(found["files"][0]["wrong"], "missing");
    assert!(!w.has(&path), "a look changes nothing");

    let put = |id: &Value| w.post("/api/backup/put-back", json!({ "look_id": id }));
    assert_eq!(put(&old).status, 409, "an older look is not acted on");
    assert_eq!(put(&found["look_id"]).status, 202);
    let ended = w.ended("put_back");
    assert_eq!(
        ended["findings"],
        json!({ "done": 1, "bare": 0, "left": [], "left_count": 0 })
    );
    assert_eq!(w.cli.opened(&path), bytes);
    assert_eq!(put(&found["look_id"]).status, 409, "it is done once");
    assert_eq!(w.backup()["backups"][0]["complete"], true);
}

#[test]
fn putting_back_that_could_not_begin_can_be_asked_for_again_with_the_same_look() {
    if !restic() {
        return;
    }
    // With its originals in a storage, however the tests are run: only copies are claimed.
    let w = World::of(Cli::with_storage(), false, &[]);
    w.backup();
    let path = w.original();
    let bytes = w.cli.opened(&path);
    w.lose(&path);
    w.job("look", "/api/backup/look", json!({ "full": false }));
    let found = w.get("/api/backup/look");
    assert_eq!((&found["count"], &found["held"]), (&json!(1), &json!(1)), "{found}");
    let body = json!({ "look_id": found["look_id"] });

    let Taken::Got(other) = Busy::take(&w.at("repo"), "prune").unwrap() else {
        panic!("nobody works there");
    };
    let ended = w.job("put_back", "/api/backup/put-back", body.clone());
    assert_eq!(ended["ok"], false, "{ended}");
    let said = ended["summary"].as_str().unwrap();
    assert!(said.contains("another program (prune)"), "{ended}");
    assert!(!w.has(&path));
    assert_eq!(w.get("/api/backup/look")["look_id"], found["look_id"]);
    drop(other);

    let ended = w.job("put_back", "/api/backup/put-back", body);
    assert_eq!(ended["ok"], true, "{ended}");
    assert_eq!(ended["findings"]["done"], 1, "{ended}");
    assert_eq!(w.cli.opened(&path), bytes);
}

#[test]
fn what_is_known_of_one_backup_folder_is_forgotten_when_another_is_set() {
    if !restic() {
        return;
    }
    let w = World::new(false, &[]);
    w.backup();
    w.lose(&w.original());
    w.job("look", "/api/backup/look", json!({ "full": false }));
    let id = w.get("/api/backup/look")["look_id"].clone();
    w.set_folder("other", false);
    assert_eq!(w.settled()["backups"], json!([]));
    assert_eq!(w.get("/api/backup/look"), json!({}));
    assert_eq!(w.post("/api/backup/put-back", json!({ "look_id": id })).status, 409);
}

#[test]
fn a_server_killed_between_two_batches_keeps_what_was_put_back_and_the_rest_follows() {
    if !restic() {
        return;
    }
    let mut w = World::new(false, &[]);
    w.backup();
    let original = w.original();
    let sidecar = w.cli.sidecar_paths().remove(0);
    let (photo, words) = (w.cli.opened(&original), w.cli.opened(&sidecar));
    let dump = |cli: &Cli| cli.run(&["debug", "dump"]).ok().stdout;

    w = w.again(&[("FOTELA_FAILPOINT", OsStr::new("backup.put_back_batch"))]);
    w.lose(&original);
    std::fs::remove_file(&sidecar).unwrap();
    w.job("look", "/api/backup/look", json!({ "full": false }));
    let found = w.get("/api/backup/look");
    assert_eq!(found["held"], 2, "{found}");
    let body = json!({ "look_id": found["look_id"] });
    assert_eq!(w.post("/api/backup/put-back", body).status, 202);
    assert_eq!(w.server.child.wait().unwrap().code(), Some(86));
    assert_eq!(w.cli.opened(&original), photo, "the originals go first");
    assert!(!sidecar.exists());

    w = w.again(&[]);
    w.job("look", "/api/backup/look", json!({ "full": true }));
    let found = w.get("/api/backup/look");
    assert_eq!((&found["count"], &found["held"]), (&json!(1), &json!(1)), "{found}");
    w.job("put_back", "/api/backup/put-back", json!({ "look_id": found["look_id"] }));
    assert_eq!(w.cli.opened(&sidecar), words);
    let World { cli, server, .. } = w;
    drop(server);
    cli.run(&["verify", "--full"]).ok();
    let live = dump(&cli);
    cli.run(&["rebuild"]).ok();
    assert_eq!(dump(&cli), live);
}

#[test]
fn a_photo_the_index_forgot_is_back_after_a_kill_before_the_rows_are_built() {
    if !restic() {
        return;
    }
    let mut w = World::new(false, &[]);
    w.backup();
    let sidecar = w.cli.sidecar_paths().remove(0);
    let words = w.cli.opened(&sidecar);
    let dump = |cli: &Cli| cli.run(&["debug", "dump"]).ok().stdout;
    let photos = |w: &World| w.get("/api/admin/server")["libraries"][0]["assets"].clone();
    let all = photos(&w).as_u64().unwrap();

    let World { cli, server, .. } = w;
    drop(server);
    let whole = dump(&cli);
    std::fs::remove_file(&sidecar).unwrap();
    cli.run(&["rebuild"]).ok();
    let server = Server::start_plain_args(&cli, &[], &[]).0;
    let cookie = server.login("anna", PASSWORD);
    w = World { cli, server, cookie }.again(&[("FOTELA_FAILPOINT", OsStr::new("backup.sidecars_returned"))]);
    assert_eq!(photos(&w), all - 1);
    w.job("look", "/api/backup/look", json!({ "full": false }));
    let found = w.get("/api/backup/look");
    assert_eq!((&found["count"], &found["held"]), (&json!(1), &json!(1)), "{found}");
    let body = json!({ "look_id": found["look_id"] });
    assert_eq!(w.post("/api/backup/put-back", body).status, 202);
    assert_eq!(w.server.child.wait().unwrap().code(), Some(86));
    assert_eq!(w.cli.opened(&sidecar), words);

    w = w.again(&[]);
    assert_eq!(photos(&w), all, "the start built the index again");
    let World { cli, server, .. } = w;
    drop(server);
    assert_eq!(dump(&cli), whole);
    assert!(!cli.data().join("meta").join(cli.family_folder()).join(".returning").exists());
    cli.run(&["verify", "--full"]).ok();
}

#[test]
fn a_photo_whose_metadata_is_nowhere_comes_back_and_the_answer_says_without_what() {
    if !restic() {
        return;
    }
    let w = World::new(false, &[]);
    let photos = |w: &World| w.get("/api/admin/server")["libraries"][0]["assets"].clone();
    let all = photos(&w);
    let World { cli, server, .. } = w;
    drop(server);
    // Not that of the Live Photo, which is two files; the names of an encrypted library are in no order.
    let one_file = |at: &PathBuf| {
        let sidecar: Value = serde_json::from_slice(&cli.opened(at)).unwrap();
        sidecar["blobs"].as_array().unwrap().len() == 1
    };
    let sidecar = cli.sidecar_paths().into_iter().find(one_file).unwrap();
    std::fs::remove_file(&sidecar).unwrap();
    cli.run(&["rebuild"]).ok();
    let server = Server::start_plain_args(&cli, &[], &[]).0;
    let cookie = server.login("anna", PASSWORD);
    let w = World { cli, server, cookie };
    w.job("look", "/api/backup/look", json!({ "full": false }));
    let found = w.get("/api/backup/look");
    let counts = ["count", "held", "remade", "bare", "again"].map(|key| found[key].clone());
    assert_eq!(counts, [1, 0, 1, 1, 0].map(|n| json!(n)), "{found}");
    assert_eq!(found["files"][0]["wrong"], "unlisted");
    let ended = w.job("put_back", "/api/backup/put-back", json!({ "look_id": found["look_id"] }));
    assert_eq!(
        ended["findings"],
        json!({ "done": 1, "bare": 1, "left": [], "left_count": 0 })
    );
    assert_eq!(photos(&w), all);
}

#[test]
fn a_server_killed_during_a_copy_leaves_no_data_directory_there_and_its_own_as_it_was() {
    if !restic() {
        return;
    }
    let mut w = World::new(false, &[]);
    let id = w.backup()["backups"][0]["backup_id"].clone();
    w = w.again(&[("FOTELA_FAILPOINT", OsStr::new("backup.restored_files"))]);
    let dir = w.at("copy");
    w.settled();
    assert_eq!(w.copy(&id, &dir, None, PASSWORD).status, 202);
    assert_eq!(w.server.child.wait().unwrap().code(), Some(86));
    assert!(dir.join("originals").is_dir() && !dir.join("instance.json").exists());
    let opened = w.cli.run_with(&["status"], &[("FOTELA_DATA", dir.as_os_str())]);
    assert_eq!(opened.code, 2, "{}{}", opened.stdout, opened.stderr);
    w.cli.run(&["verify", "--full"]).ok();
}

/// restic as it is, but `snapshots` does not answer while a file is there: a
/// share that hangs.
#[cfg(unix)]
#[test]
fn a_backup_folder_that_does_not_answer_holds_up_neither_the_list_nor_a_change() {
    use std::os::unix::fs::PermissionsExt;
    if !restic() {
        return;
    }
    let tool = tempfile::tempdir().unwrap();
    let hang = tool.path().join("hang");
    let real = PathBuf::from(std::env::var_os("FOTELA_BACKUP_TOOL_DIR").unwrap()).join("restic");
    let script = format!(
        "#!/bin/sh\ncase \" $* \" in *\" snapshots \"*) while [ -e '{}' ]; do /bin/sleep 0.05; done;; esac\nexec '{}' \"$@\"\n",
        hang.display(),
        real.display()
    );
    let stand_in = tool.path().join("restic");
    std::fs::write(&stand_in, script).unwrap();
    std::fs::set_permissions(&stand_in, std::fs::Permissions::from_mode(0o755)).unwrap();
    let env = [("FOTELA_BACKUP_TOOL_DIR", tool.path().as_os_str())];
    let mut w = World::new(false, &env);
    let before = w.backup()["backups"].clone();

    // Nothing is known yet after a start, and the page is told so at once.
    std::fs::write(&hang, b"").unwrap();
    w = w.again(&env);
    let begun = Instant::now();
    let first = w.get("/api/backup/backups");
    assert!(first["looking"] == true && first.get("backups").is_none(), "{first:#}");
    // A backup not read yet is not one that is not there.
    let early = w.copy(&before[0]["backup_id"], &w.at("copy"), None, PASSWORD);
    assert_eq!(early.status, 409, "{}", text(&early));
    let asset = w.cli.assets()[0].0.clone();
    let change = json!({
        "op_id": "01JDXM00000000000000000001",
        "op": "favorite.set",
        "args": { "assets": [asset], "value": true },
    });
    let recorded = w.post("/api/v1/libraries/family/ops", change);
    assert_eq!(recorded.status, 200, "{}", text(&recorded));
    assert_eq!(w.get("/api/backup/backups")["looking"], true);
    assert!(begun.elapsed() < Duration::from_secs(20), "{:?}", begun.elapsed());

    // It answers again: the same figures as before the restart.
    std::fs::remove_file(&hang).unwrap();
    assert_eq!(w.settled()["backups"], before);
}

#[test]
fn bodies_that_are_not_what_is_asked_are_400_and_no_folder_is_409_or_503() {
    let cli = Cli::new();
    cli.import().ok();
    let server = Server::start_plain_args(&cli, &["--no-login"], &[("FOTELA_DEBUG_TUNING", OsStr::new(TUNED))]).0;
    let post = |path: &str, body: &str| server.post(path, body, &[]).status;
    for (path, body) in [
        ("/api/backup/look", "{}"),
        ("/api/backup/look", r#"{"full":1}"#),
        ("/api/backup/look", r#"{"full":true,"more":1}"#),
        ("/api/backup/put-back", "{}"),
        ("/api/backup/copy", r#"{"backup_id":"x","dir":"relative","password":"p"}"#),
        ("/api/backup/copy", r#"{"backup_id":"x","password":"p"}"#),
    ] {
        assert_eq!(post(path, body), 400, "{path} {body}");
    }
    // Nobody proved who they are, so no folder is written to.
    let dir = cli.dir.path().join("copy");
    let body = json!({ "backup_id": "x", "dir": dir, "password": "p" }).to_string();
    assert_eq!(post("/api/backup/copy", &body), 403);
    assert!([409, 503].contains(&post("/api/backup/look", r#"{"full":false}"#)));
    let list = server.request("/api/backup/backups", &[]);
    assert_eq!(list.json(), json!({ "looking": false }));
}

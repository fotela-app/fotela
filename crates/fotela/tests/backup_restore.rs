//! `fotela backup restore` on the real binary, against the real restic: the
//! copy equals the source, and nothing half-restored can be taken for a data
//! directory. The tests need restic: without it they say `NOT TESTED` (and
//! fail when `FOTELA_TEST_BACKUP=works`).

use crate::common;
use common::*;
use fotela_store::DocScope;
use fotela_store::s3::pretend::Pretend;
use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

const EXIT_FAILPOINT: i32 = 86;
const PASSWORD: &str = "correct horse battery staple";
/// A valid ULID that is no instance of ours.
const OTHER_INSTANCE: &str = "01ARZ3NDEKTSV4RRFFQ69G5FAV";

/// The folder holding the real restic, or `None` after saying `NOT TESTED`.
pub(crate) fn restic() -> Option<PathBuf> {
    let dir = std::env::var_os("FOTELA_BACKUP_TOOL_DIR").map(PathBuf::from);
    let works = dir.as_ref().is_some_and(|d| {
        Command::new(d.join("restic"))
            .arg("version")
            .output()
            .is_ok_and(|o| o.status.success())
    });
    if works {
        eprintln!("exercised the restic in {}", dir.as_ref().unwrap().display());
        return dir;
    }
    eprintln!("no restic found: NOT TESTED");
    assert!(
        std::env::var("FOTELA_TEST_BACKUP").as_deref() != Ok("works"),
        "FOTELA_TEST_BACKUP=works but no restic was found"
    );
    None
}

fn restic_run(tool: &Path, repo: &Path, args: &[&str]) -> std::process::Output {
    let out = Command::new(tool.join("restic"))
        .env_clear()
        .args(["--no-cache", "--insecure-no-password", "-r"])
        .arg(repo)
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "restic {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    out
}

fn no_nulls(value: &Value) {
    match value {
        Value::Null => panic!("a null in the answer"),
        Value::Array(items) => items.iter().for_each(no_nulls),
        Value::Object(map) => map.values().for_each(no_nulls),
        _ => {}
    }
}

fn jpeg_with(text: &str) -> Vec<u8> {
    use fotela_media::testkit::{JpegSpec, jpeg};
    jpeg(&JpegSpec {
        date_time_original: Some("2021:03:04 05:06:07"),
        payload: text.as_bytes(),
        ..Default::default()
    })
}

/// Names and bytes of the files below a folder.
fn folder_files(root: &Path) -> Vec<(String, Vec<u8>)> {
    fn walk(dir: &Path, root: &Path, out: &mut Vec<(String, Vec<u8>)>) {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk(&path, root, out);
            } else {
                out.push((
                    path.strip_prefix(root).unwrap().to_string_lossy().into_owned(),
                    fs::read(&path).unwrap(),
                ));
            }
        }
    }
    let mut out = Vec::new();
    walk(root, root, &mut out);
    out.sort();
    out
}

/// Everything below `root`: name, size, modification time and content.
fn folder_snapshot(root: &Path) -> Vec<(String, u64, std::time::SystemTime, Vec<u8>)> {
    fn walk(dir: &Path, root: &Path, out: &mut Vec<(String, u64, std::time::SystemTime, Vec<u8>)>) {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let meta = fs::symlink_metadata(&path).unwrap();
            let rel = path.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/");
            if meta.is_dir() {
                out.push((format!("{rel}/"), 0, meta.modified().unwrap(), Vec::new()));
                walk(&path, root, out);
            } else {
                out.push((rel, meta.len(), meta.modified().unwrap(), fs::read(&path).unwrap()));
            }
        }
    }
    let mut out = Vec::new();
    walk(root, root, &mut out);
    out.sort();
    out
}

pub(crate) struct Set {
    pub(crate) cli: Cli,
    pub(crate) tool: PathBuf,
    pub(crate) repo: PathBuf,
}

impl Set {
    /// A library with its files imported, backing up into an empty folder.
    fn new(password: Option<&str>) -> Option<Set> {
        let tool = restic()?;
        let cli = Cli::new();
        cli.import().ok();
        let repo = cli.dir.path().join("repo");
        fs::create_dir(&repo).unwrap();
        let set = match password {
            Some(p) => cli.run_with_input(
                &["backup", "set", repo.to_str().unwrap(), "--password-stdin"],
                &format!("{p}\n"),
            ),
            None => cli.run(&["backup", "set", repo.to_str().unwrap()]),
        };
        set.ok();
        Some(Set { cli, tool, repo })
    }

    pub(crate) fn push(&self) -> String {
        let run = self.cli.run_with_input(&["backup", "push", "--json"], "");
        assert_eq!(run.code, 0, "{}\n{}", run.stdout, run.stderr);
        let report = run.json();
        assert_eq!(report["complete"], true, "{report:#}");
        report["backup_id"].as_str().unwrap().to_owned()
    }

    pub(crate) fn copy(&self, name: &str) -> PathBuf {
        self.cli.dir.path().join(name)
    }

    pub(crate) fn restore(&self, target: &Path, extra: &[&str]) -> Run {
        let mut args = vec![
            "backup",
            "restore",
            "--from",
            self.repo.to_str().unwrap(),
            target.to_str().unwrap(),
        ];
        args.extend_from_slice(extra);
        self.cli.run(&args)
    }

    /// The same from the folder of [`externals`].
    fn restore_externals(&self, target: &Path, extra: &[&str]) -> Run {
        let Some(password) = self.cli.backup_password() else {
            return self.restore(target, extra);
        };
        let from = ["backup", "restore", "--from", self.repo.to_str().unwrap()];
        let args = [&from[..], &[target.to_str().unwrap(), "--password-stdin"], extra].concat();
        self.cli.run_with_input(&args, &format!("{password}\n"))
    }
}

/// Run a command on another data directory than the source's.
pub(crate) fn on(cli: &Cli, data: &Path, args: &[&str]) -> Run {
    cli.run_with(args, &[("FOTELA_DATA", data.as_os_str())])
}

fn dump(cli: &Cli, data: &Path) -> String {
    on(cli, data, &["debug", "dump"]).ok().stdout
}

#[test]
fn the_copy_has_the_sources_index_tags_albums_trash_and_accounts_and_verifies_clean() {
    let Some(s) = Set::new(None) else { return };
    let asset = s.cli.assets()[0].0.clone();
    let other = s.cli.assets()[1].0.clone();
    for (op, args) in [
        ("album.create", json!({ "album_id": "A1", "title": "Holiday" })),
        ("album.add", json!({ "album_id": "A1", "assets": [asset] })),
        ("tag.add", json!({ "assets": [asset], "tag": "海边" })),
        ("favorite.set", json!({ "assets": [asset], "value": true })),
        ("field.set", json!({ "asset": asset, "name": "title", "value": "First" })),
    ] {
        s.cli.run(&["debug", "op", "--library", "family", op, &args.to_string()]).ok();
    }
    s.cli.run(&["trash", "add", &other, "--library", "family"]).ok();
    s.cli
        .run_with_input(&["account", "create", "anna", "--admin"], "the password\n")
        .ok();
    s.push();

    let target = s.copy("copy");
    let run = s.cli.run(&[
        "backup",
        "restore",
        "--from",
        s.repo.to_str().unwrap(),
        target.to_str().unwrap(),
        "--full",
        "--json",
    ]);
    assert_eq!(run.code, 0, "{}\n{}", run.stdout, run.stderr);
    let report = run.json();
    no_nulls(&report);
    assert_eq!(report["complete"], true);
    assert_eq!(report["watched"], json!([]));
    assert_eq!(report["verify"]["errors"], json!([]));
    assert_eq!(report["verify"]["blobs"], report["verify"]["blobs_hashed"]);
    assert!(report["verify"]["blobs"].as_u64().unwrap() > 10);

    let again = on(&s.cli, &target, &["verify", "--full"]);
    assert_eq!(again.code, 0, "{}\n{}", again.stdout, again.stderr);
    let (theirs, ours) = (dump(&s.cli, &s.cli.data()), dump(&s.cli, &target));
    assert!(theirs.contains("海边") && theirs.contains("Holiday"), "{theirs}");
    assert_eq!(ours, theirs, "the index dump differs");
    assert_eq!(
        fs::read(target.join("meta/system/accounts.json")).unwrap(),
        fs::read(s.cli.data().join("meta/system/accounts.json")).unwrap()
    );
    let trash = |data: &Path| {
        on(&s.cli, data, &["trash", "list", "--library", "family", "--json"])
            .ok()
            .stdout
    };
    assert_eq!(trash(&target), trash(&s.cli.data()));
    assert!(trash(&target).contains(&other));
    assert!(!target.join("backup.json").exists());
    assert!(!target.join(".restoring").exists());
}

#[test]
fn a_backup_holds_no_kept_session() {
    let Some(s) = Set::new(None) else { return };
    // The file `serve` keeps its sessions in, beside the index: a cache, never backed up.
    let marker = "a0b1c2d3e4f5a6b7c8d9e0f1a2b3c4d5e6f7a8b9c0d1e2f3a4b5c6d7e8f9a0b1";
    let kept = s.cli.data().join("db/sessions.json");
    fs::create_dir_all(kept.parent().unwrap()).unwrap();
    fs::write(&kept, format!("{{\"version\":1,\"sessions\":[{{\"hash\":\"{marker}\"}}]}}")).unwrap();
    s.push();

    let target = s.copy("copy");
    let run = s.restore(&target, &["--full"]);
    assert_eq!(run.code, 0, "{}\n{}", run.stdout, run.stderr);
    assert!(!target.join("db/sessions.json").exists());
    for (name, bytes) in folder_files(&target) {
        assert!(
            !String::from_utf8_lossy(&bytes).contains(marker),
            "{name} holds a kept session"
        );
    }
}

#[test]
fn the_timeline_of_the_copy_equals_the_sources() {
    let Some(s) = Set::new(None) else { return };
    s.push();
    let target = s.copy("copy");
    s.restore(&target, &[]).ok();
    let timeline = |data: &Path| {
        let server = Server::start_listening(&s.cli, &["--port", "0"], &[("FOTELA_DATA", data.as_os_str())]);
        let reply = server.get("/api/v1/libraries/family/timeline");
        assert_eq!(reply.status, 200);
        reply.json()
    };
    let theirs = timeline(&s.cli.data());
    assert!(!theirs["items"].as_array().unwrap().is_empty(), "{theirs}");
    assert_eq!(timeline(&target), theirs);
}

#[cfg(unix)]
#[test]
fn a_restored_copy_connects_to_no_worker() {
    let Some(s) = Set::new(None) else { return };
    let worker = fotela_media::testkit::worker::StandIn::start();
    s.cli
        .write("one.jpg", &fotela_media::testkit::photo_jpeg(&Default::default(), 300, 200));
    s.cli.import().ok();
    crate::workers::pair(&s.cli.data(), &worker, 1);
    s.push();
    let target = s.copy("copy");
    s.restore(&target, &[]).ok();
    let serve = |data: &Path| {
        let env = [
            ("FOTELA_DATA", data.as_os_str()),
            ("FOTELA_DEBUG_TUNING", std::ffi::OsStr::new(crate::workers::TUNING)),
        ];
        Server::start_listening(&s.cli, &["--port", "0"], &env)
    };
    let has_workers = |server: &Server| {
        let reply = server.get("/api/admin/search/model");
        assert_eq!(reply.status, 200);
        reply.json()["workers"] == true
    };
    let copy = serve(&target);
    assert!(!has_workers(&copy), "none was read, so none is connected to");
    std::thread::sleep(std::time::Duration::from_secs(4));
    assert_eq!(worker.connections(), 0);
    drop(copy);
    let source = serve(&s.cli.data());
    assert!(has_workers(&source));
    let began = std::time::Instant::now();
    while worker.jobs().is_empty() {
        assert!(
            began.elapsed() < std::time::Duration::from_secs(60),
            "the source sends its photo"
        );
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}

#[test]
fn an_older_backup_is_restored_to_the_state_it_was_made_in() {
    let Some(s) = Set::new(None) else { return };
    let first = s.push();
    let then = dump(&s.cli, &s.cli.data());
    let asset = s.cli.assets()[0].0.clone();
    s.cli
        .run(&[
            "debug",
            "op",
            "--library",
            "family",
            "tag.add",
            &json!({ "assets": [asset], "tag": "later" }).to_string(),
        ])
        .ok();
    s.cli.write("later.jpg", &jpeg_with("later"));
    s.cli.import().ok();
    let second = s.push();
    assert_ne!(first, second);
    let now = dump(&s.cli, &s.cli.data());
    assert_ne!(now, then);

    let old = s.copy("old");
    let run = s.restore(&old, &["--at", &first, "--json"]);
    assert_eq!(run.code, 0, "{}\n{}", run.stdout, run.stderr);
    assert_eq!(run.json()["backup_id"], first.as_str());
    assert_eq!(dump(&s.cli, &old), then);
    // Without --at it is the newest.
    let new = s.copy("new");
    assert_eq!(s.restore(&new, &["--json"]).ok().json()["backup_id"], second.as_str());
    assert_eq!(dump(&s.cli, &new), now);
}

#[test]
fn a_backup_that_is_not_there_is_refused_by_name_and_two_data_directories_need_one_named() {
    let Some(s) = Set::new(None) else { return };
    let first = s.push();
    let second = s.push();
    let missing = "01ARZ3NDEKTSV4RRFFQ69G5FAW";
    let target = s.copy("copy");
    let run = s.restore(&target, &["--at", missing]);
    assert_eq!(run.code, 2, "{}\n{}", run.stdout, run.stderr);
    assert!(run.stderr.contains(missing), "{}", run.stderr);
    assert!(!target.exists());

    // The second backup now looks like another data directory's.
    let listing = restic_run(&s.tool, &s.repo, &["snapshots", "--json"]);
    let list: Value = serde_json::from_slice(&listing.stdout).unwrap();
    for snap in list.as_array().unwrap() {
        let tags: Vec<&str> = snap["tags"].as_array().unwrap().iter().map(|t| t.as_str().unwrap()).collect();
        if tags.contains(&format!("backup={second}").as_str()) {
            let old = tags.iter().find(|t| t.starts_with("instance=")).unwrap();
            restic_run(
                &s.tool,
                &s.repo,
                &[
                    "tag",
                    "--remove",
                    old,
                    "--add",
                    &format!("instance={OTHER_INSTANCE}"),
                    snap["id"].as_str().unwrap(),
                ],
            );
        }
    }
    let run = s.restore(&target, &[]);
    assert_eq!(run.code, 2, "{}\n{}", run.stdout, run.stderr);
    assert!(run.stderr.contains("--at"), "{}", run.stderr);
    assert!(!target.exists());
    let run = s.restore(&target, &["--at", &first, "--json"]);
    assert_eq!(run.code, 0, "{}\n{}", run.stdout, run.stderr);
    assert_eq!(run.json()["backup_id"], first.as_str());
}

#[test]
fn a_backup_made_after_more_files_came_in_restores_whole_with_every_original_hashed() {
    // The race with a running import is in fotela-core/tests/backup_restore.rs.
    let Some(s) = Set::new(None) else { return };
    s.push();
    s.cli.write("late.jpg", &jpeg_with("late"));
    s.cli.import().ok();
    let second = s.push();
    let target = s.copy("copy");
    let run = s.restore(&target, &["--full", "--json"]);
    assert_eq!(run.code, 0, "{}\n{}", run.stdout, run.stderr);
    assert_eq!(run.json()["backup_id"], second.as_str());
    assert_eq!(run.json()["verify"]["blobs"], run.json()["verify"]["blobs_hashed"]);
}

#[test]
fn a_target_with_anything_in_it_and_overlapping_folders_are_refused_and_nothing_changes() {
    let Some(s) = Set::new(None) else { return };
    s.push();
    let before_repo = folder_files(&s.repo);

    let full = s.copy("full");
    fs::create_dir(&full).unwrap();
    fs::write(full.join(".DS_Store"), b"nothing is ignored").unwrap();
    let before_full = folder_snapshot(&full);
    let run = s.restore(&full, &[]);
    assert_eq!(run.code, 2, "{}\n{}", run.stdout, run.stderr);
    assert!(run.stderr.contains("not empty"), "{}", run.stderr);
    assert_eq!(folder_snapshot(&full), before_full);

    let file = s.copy("a-file");
    fs::write(&file, b"x").unwrap();
    assert_eq!(s.restore(&file, &[]).code, 2);

    let inside = s.repo.join("inside");
    let run = s.restore(&inside, &[]);
    assert_eq!(run.code, 2, "{}\n{}", run.stdout, run.stderr);
    assert!(!inside.exists());
    // A target that would contain the backup folder.
    let outer = s.cli.dir.path().join("outer");
    let run = s.cli.run(&[
        "backup",
        "restore",
        "--from",
        s.repo.to_str().unwrap(),
        s.cli.dir.path().to_str().unwrap(),
    ]);
    assert_eq!(run.code, 2, "{}\n{}", run.stdout, run.stderr);
    assert!(!outer.exists());

    let target = s.copy("copy");
    for (external, why) in [
        (s.repo.join("ext"), "the backup folder"),
        (target.join("ext"), "the new data directory"),
        (target.clone(), "the new data directory"),
    ] {
        let run = s.restore(&target, &["--external-to", external.to_str().unwrap()]);
        assert_eq!(run.code, 2, "{why}: {}\n{}", run.stdout, run.stderr);
        assert!(!target.exists(), "{why}");
        assert!(!external.exists(), "{why}");
    }
    let ext_full = s.copy("ext-full");
    fs::create_dir(&ext_full).unwrap();
    fs::write(ext_full.join("x"), b"x").unwrap();
    assert_eq!(s.restore(&target, &["--external-to", ext_full.to_str().unwrap()]).code, 2);
    assert!(!target.exists());
    assert_eq!(folder_files(&s.repo), before_repo);
}

#[test]
fn a_restored_copy_has_its_watched_folders_set_aside_and_serving_it_imports_and_removes_nothing() {
    let Some(s) = Set::new(None) else { return };
    let watched = s.cli.dir.path().join("phone");
    fs::create_dir(&watched).unwrap();
    s.cli
        .run(&[
            "watch",
            "add",
            watched.to_str().unwrap(),
            "--library",
            "family",
            "--delete-after-import",
        ])
        .ok();
    s.push();
    let target = s.copy("copy");
    let run = s.restore(&target, &["--json"]);
    assert_eq!(run.code, 0, "{}\n{}", run.stdout, run.stderr);
    let report = run.json();
    no_nulls(&report);
    assert_eq!(report["watched"][0]["library"], "family");
    assert_eq!(report["watched"][0]["delete_after_import"], true);
    assert!(report["watched"][0]["dir"].as_str().unwrap().ends_with("phone"), "{report:#}");
    assert!(!target.join("watch.json").exists());
    assert!(target.join("watch.json.restored").is_file());
    assert!(!target.join("backup.json").exists());
    let human = s.restore(&s.copy("copy2"), &[]).ok();
    assert!(
        human.stdout.contains("delete") || human.stdout.contains("removes files"),
        "{}",
        human.stdout
    );
    let list = on(&s.cli, &target, &["watch", "list", "--json"]);
    assert_eq!(list.code, 0, "{}\n{}", list.stdout, list.stderr);
    assert!(!list.stdout.contains("phone"), "{}", list.stdout);

    // New files in the watched folder: neither serving nor `watch run` takes them.
    fs::write(watched.join("new.jpg"), jpeg_with("new")).unwrap();
    let before = dump(&s.cli, &target);
    let before_folder = folder_snapshot(&watched);
    {
        let server = Server::start_listening(&s.cli, &["--port", "0"], &[("FOTELA_DATA", target.as_os_str())]);
        std::thread::sleep(Duration::from_millis(1500));
        assert_eq!(server.get("/api/v1/libraries/family/timeline").status, 200);
    }
    on(&s.cli, &target, &["watch", "run", "--once"]);
    assert_eq!(folder_snapshot(&watched), before_folder);
    assert_eq!(dump(&s.cli, &target), before);
    assert!(!target.join("backup.json").exists());
}

#[test]
fn a_restored_copy_listens_on_the_default_and_has_the_original_s_setting_set_aside() {
    let Some(s) = Set::new(None) else { return };
    let original = s.cli.data().join("config.toml");
    let mine = "# Mine.\n\nlater = \"a key of a later version\"\n";
    fs::write(&original, mine).unwrap();
    s.cli
        .run_with_input(&["account", "create", "anna", "--admin"], "the password\n")
        .ok();
    let saved = [
        "listen",
        "set",
        "--listen",
        "0.0.0.0:8471",
        "--origin",
        "http://nas.local:8471",
        "--trust-proxy",
        "10.0.0.2",
    ];
    s.cli.run(&saved).ok();
    s.push();

    let target = s.copy("copy");
    let run = s.restore(&target, &["--json"]);
    assert_eq!(run.code, 0, "{}\n{}", run.stdout, run.stderr);
    assert_eq!(run.json()["listening_set_aside"], true);
    assert_eq!(run.json()["search_helper_set_aside"], false);
    assert_eq!(
        fs::read_to_string(target.join("config.toml")).unwrap(),
        "# Mine.\n\nlater = \"a key of a later version\"\n",
        "the rest of the file is the copy's"
    );
    assert_eq!(
        fs::read_to_string(target.join("config.toml.restored")).unwrap(),
        "# Mine.\n\n[serve]\nlisten = \"0.0.0.0:8471\"\norigins = [\"http://nas.local:8471\"]\ntrust_proxy = [\"10.0.0.2\"]\n"
    );
    let show = on(&s.cli, &target, &["listen", "show", "--json"]).ok().json();
    assert_eq!(
        (show["listen"].as_str(), show["from"].as_str()),
        (Some("127.0.0.1:8470"), Some("default"))
    );
    assert_eq!(
        on(&s.cli, &s.cli.data(), &["listen", "show", "--json"]).ok().json()["from"],
        "saved"
    );

    let human = s.restore(&s.copy("copy2"), &[]).ok();
    assert!(human.stdout.contains("config.toml.restored"), "{}", human.stdout);

    // With nothing saved, nothing is set aside.
    let plain = Set::new(None).unwrap();
    plain.push();
    let target = plain.copy("copy");
    let run = plain.restore(&target, &["--json"]);
    assert_eq!(run.json()["listening_set_aside"], false);
    assert!(!target.join("config.toml.restored").exists());
    assert_eq!(
        fs::read(target.join("config.toml")).unwrap(),
        fs::read(plain.cli.data().join("config.toml")).unwrap()
    );
}

#[test]
fn a_restored_copy_does_not_search_as_the_household_of_the_original() {
    let Some(s) = Set::new(None) else { return };
    let helper = format!(
        "[search_helper]\naddress = \"search:8471\"\nfingerprint = \"{}\"\ntoken_file = \"/run/secrets/search\"\n",
        "ab".repeat(32)
    );
    fs::write(s.cli.data().join("config.toml"), format!("# Mine.\n\n{helper}")).unwrap();
    s.push();
    let target = s.copy("copy");
    let report = s.restore(&target, &["--json"]).ok().json();
    assert_eq!(
        (&report["listening_set_aside"], &report["search_helper_set_aside"]),
        (&false.into(), &true.into())
    );
    assert_eq!(fs::read_to_string(target.join("config.toml")).unwrap(), "# Mine.\n");
    assert_eq!(
        fs::read_to_string(target.join("config.toml.restored")).unwrap(),
        format!("# Mine.\n\n{helper}")
    );
    let human = s.restore(&s.copy("copy2"), &[]).ok();
    assert!(human.stdout.contains("the search helper"), "{}", human.stdout);
}

#[test]
fn a_restored_copy_has_no_photo_workers_and_says_where_their_settings_are() {
    let Some(s) = Set::new(None) else { return };
    let worker = |address: &str| {
        format!(
            "[[workers]]\naddress = \"{address}\"\nfingerprint = \"{}\"\ntoken_file = \"/run/secrets/worker\"\n",
            "ab".repeat(32)
        )
    };
    let workers = format!("{}\n{}", worker("one:8472"), worker("two:8472"));
    fs::write(s.cli.data().join("config.toml"), format!("# Mine.\n\n{workers}")).unwrap();
    s.push();
    let target = s.copy("copy");
    let report = s.restore(&target, &["--json"]).ok().json();
    assert_eq!(
        (&report["search_helper_set_aside"], &report["workers_set_aside"]),
        (&false.into(), &true.into())
    );
    assert_eq!(fs::read_to_string(target.join("config.toml")).unwrap(), "# Mine.\n");
    assert_eq!(
        fs::read_to_string(target.join("config.toml.restored")).unwrap(),
        format!("# Mine.\n\n{workers}")
    );
    let human = s.restore(&s.copy("copy2"), &[]).ok();
    assert!(human.stdout.contains("the photo workers"), "{}", human.stdout);
}

#[test]
fn a_restored_copy_has_nothing_fixed_and_no_operator() {
    let Some(s) = Set::new(None) else { return };
    let fixed = "[fixed]\nsettings = [\"all\"]\n\n[operator]\nsocket = \"/run/fotela/operator.sock\"\n";
    fs::write(s.cli.data().join("config.toml"), format!("# Mine.\n\n{fixed}")).unwrap();
    s.push();
    let target = s.copy("copy");
    let report = s.restore(&target, &["--json"]).ok().json();
    assert_eq!(
        (
            &report["listening_set_aside"],
            &report["fixed_set_aside"],
            &report["operator_set_aside"]
        ),
        (&false.into(), &true.into(), &true.into())
    );
    assert_eq!(fs::read_to_string(target.join("config.toml")).unwrap(), "# Mine.\n");
    assert_eq!(
        fs::read_to_string(target.join("config.toml.restored")).unwrap(),
        format!("# Mine.\n\n{fixed}")
    );
    let human = s.restore(&s.copy("copy2"), &[]).ok();
    assert!(
        human.stdout.contains("had fixed") && human.stdout.contains("on the socket"),
        "{}",
        human.stdout
    );
}

#[test]
fn a_restored_copy_keeps_its_originals_itself_and_asks_no_storage() {
    let Some(tool) = restic() else { return };
    let cli = Cli::with_storage();
    let repo = cli.dir.path().join("repo");
    fs::create_dir(&repo).unwrap();
    let s = Set { cli, tool, repo };
    // Nothing moves an original: that is the server's to do.
    let waiting = |args: &[&str]| {
        s.cli
            .run_with(args, &[("FOTELA_DEBUG_ORIGINALS", std::ffi::OsStr::new("on"))])
            .ok()
    };
    waiting(&["import", s.cli.src().to_str().unwrap(), "--library", "family"]);
    waiting(&["backup", "set", s.repo.to_str().unwrap()]);
    waiting(&["backup", "push"]);
    let target = s.copy("copy");
    let report = s.restore(&target, &["--originals", "disk", "--json"]).ok().json();
    assert_eq!(report["originals_set_aside"], true);
    let aside = fs::read_to_string(target.join("config.toml.restored")).unwrap();
    assert!(aside.contains("[originals]") && aside.contains("key_file"), "{aside}");
    let kept = fs::read_to_string(target.join("config.toml")).unwrap();
    assert!(!kept.contains("[originals]"), "{kept}");
    let of = |dir: &Path| fs::read_to_string(dir.join("instance.json")).unwrap();
    assert!(of(&s.cli.data()).contains("originals_elsewhere") && !of(&target).contains("originals_elsewhere"));

    let storage = s.cli.storage.as_ref().unwrap();
    storage.asked();
    let data = target.to_str().unwrap();
    let verified = s.cli.run(&["--data", data, "verify", "--full"]);
    assert_eq!(verified.code, 0, "{}{}", verified.stdout, verified.stderr);
    assert_eq!(storage.asked(), Vec::<String>::new());
    let table = &aside[aside.find("[originals]").unwrap()..];
    fs::write(target.join("config.toml"), format!("{kept}\n{table}")).unwrap();
    let refused = s.cli.run_with(
        &["--data", data, "verify"],
        &[("FOTELA_DEBUG_ORIGINALS", std::ffi::OsStr::new("on"))],
    );
    assert_eq!(refused.code, 2, "{}", refused.stderr);
    assert!(refused.stderr.contains("has its photos on the disk"), "{}", refused.stderr);
    let human = s.restore(&s.copy("copy2"), &["--originals", "disk"]).ok();
    assert!(
        human.stdout.contains("restore that backup with --originals storage"),
        "{}",
        human.stdout
    );
}

#[test]
fn the_command_restores_into_the_storage_of_the_backup_and_into_another_folder() {
    let Some(tool) = restic() else { return };
    let cli = Cli::with_storage();
    let repo = cli.dir.path().join("repo");
    fs::create_dir(&repo).unwrap();
    let s = Set { cli, tool, repo };
    s.cli
        .run(&["import", s.cli.src().to_str().unwrap(), "--library", "family"])
        .ok();
    s.cli.run(&["backup", "set", s.repo.to_str().unwrap()]).ok();
    s.push();
    let storage = s.cli.storage.as_ref().unwrap();
    let (there, access) = (storage.originals(), storage.access("elsewhere"));
    let restore = |name: &str, extra: &[&str]| {
        let target = s.copy(name);
        let from = [
            "backup",
            "restore",
            "--from",
            s.repo.to_str().unwrap(),
            target.to_str().unwrap(),
        ];
        let tuning = "durable=0,password_memory_kib=64,password_passes=1,restore_wait_ms=1000";
        let args = [&from[..], &["--originals", "storage"], extra].concat();
        let run = s
            .cli
            .run_with(&args, &[("FOTELA_DEBUG_TUNING", std::ffi::OsStr::new(tuning))]);
        (target.clone(), run.ok())
    };
    let key = s.cli.dir.path().join("storage-key");
    let elsewhere = [
        "--endpoint",
        &access.endpoint,
        "--bucket",
        &access.bucket,
        "--folder",
        "elsewhere",
    ];
    let (copy, said) = restore(
        "copy",
        &[&elsewhere[..], &["--key-file", key.to_str().unwrap(), "--full"]].concat(),
    );
    let count = there.len();
    let sent = format!("in folder elsewhere of bucket bucket: 0 were there, {count} were sent");
    assert!(said.stdout.contains(&sent), "{}", said.stdout);
    assert!(said.stdout.contains("config.toml.restored"), "{}", said.stdout);
    assert!(
        said.stderr.contains(&format!("--full: at the end {count} originals")),
        "{}",
        said.stderr
    );
    assert!(!said.stderr.contains("waiting"), "nobody had it: {}", said.stderr);
    on(&s.cli, &copy, &["verify", "--full"]).ok();
    assert_eq!(storage.originals().len(), 2 * count);

    let (_, said) = restore("copy2", &["--take-over"]);
    let sent = format!("in folder photos of bucket bucket: {count} were there, 0 were sent");
    assert!(said.stdout.contains(&sent), "{}", said.stdout);
    assert!(said.stderr.contains("waiting 1 seconds"), "{}", said.stderr);
    assert!(!said.stdout.contains("config.toml.restored"), "{}", said.stdout);
    for text in [&said.stdout, &said.stderr] {
        assert!(!text.contains(&access.key_id) && !text.contains(&*access.secret), "{text}");
    }

    // A damaged one does not come back into a storage, and the text does not say it did.
    let mut below = vec![s.repo.join("originals")];
    let copy_file = loop {
        let path = below.pop().expect("a copy");
        if path.ends_with(".busy") {
        } else if path.is_dir() {
            below.extend(fs::read_dir(&path).unwrap().map(|e| e.unwrap().path()));
        } else {
            break path;
        }
    };
    let mut bytes = fs::read(&copy_file).unwrap();
    let middle = bytes.len() / 2;
    bytes[middle] ^= 1;
    fs::write(&copy_file, bytes).unwrap();
    let third = s.copy("copy3");
    let extra = [
        "--originals",
        "storage",
        "--endpoint",
        &access.endpoint,
        "--bucket",
        &access.bucket,
    ];
    let more = ["--folder", "third", "--key-file", key.to_str().unwrap()];
    let said = s.restore(&third, &[&extra[..], &more[..]].concat());
    assert_eq!(said.code, 1, "{}{}", said.stdout, said.stderr);
    assert!(said.stdout.contains("no damaged copy was sent"), "{}", said.stdout);
    assert!(!said.stdout.contains("came back"), "{}", said.stdout);
}

#[test]
fn the_command_restores_a_backup_with_copies_with_originals_disk_and_refuses_without_it() {
    let Some(tool) = restic() else { return };
    let cli = Cli::with_storage();
    let repo = cli.dir.path().join("repo");
    fs::create_dir(&repo).unwrap();
    let s = Set { cli, tool, repo };
    s.cli
        .run(&["import", s.cli.src().to_str().unwrap(), "--library", "family"])
        .ok();
    s.cli.run(&["backup", "set", s.repo.to_str().unwrap()]).ok();
    s.push();
    let target = s.copy("copy");

    for (extra, why) in [
        (&[][..], "--originals disk or --originals storage"),
        (&["--originals", "storage"][..], "--take-over"),
        (&["--originals", "disk", "--take-over"][..], "are for --originals storage"),
        (&["--key-file", "key"][..], "are for --originals storage"),
        (&["--originals", "storage", "--bucket", "b"][..], "--endpoint"),
        (
            &["--originals", "storage", "--endpoint", "https://s3.example", "--bucket", "b"][..],
            "--key-file",
        ),
    ] {
        let refused = s.restore(&target, extra);
        assert_eq!(refused.code, 2, "{}{}", refused.stdout, refused.stderr);
        assert!(refused.stderr.contains(why), "{}", refused.stderr);
        assert!(!target.exists());
    }

    // As long as a data directory may have no storage without this.
    let from = [
        "backup",
        "restore",
        "--from",
        s.repo.to_str().unwrap(),
        target.to_str().unwrap(),
    ];
    let refused = s.cli.run_with(
        &[&from[..], &["--originals", "storage"]].concat(),
        &[("FOTELA_DEBUG_ORIGINALS", std::ffi::OsStr::new(""))],
    );
    assert_eq!(refused.code, 2);
    assert!(
        refused
            .stderr
            .contains("this version of fotela cannot restore into a storage yet"),
        "{}",
        refused.stderr
    );
    assert!(!target.exists());

    let report = s.restore(&target, &["--originals", "disk", "--full", "--json"]).ok().json();
    no_nulls(&report);
    assert_eq!(report["verify"]["errors"], json!([]));
    assert!(report["verify"]["blobs_hashed"].as_u64().unwrap() > 0);
    assert!(report.get("originals_missing").is_none() && report.get("originals_damaged").is_none());

    // A copy that is gone: named, and the command says that something is wrong.
    let copies = s.repo.join("originals");
    let (gone, _) = folder_files(&copies)
        .into_iter()
        .find(|(name, _)| !name.starts_with(".busy"))
        .unwrap();
    fs::remove_file(copies.join(&gone)).unwrap();
    let lacking = s.restore(&s.copy("copy2"), &["--originals", "disk"]);
    assert_eq!(lacking.code, 1, "{}{}", lacking.stdout, lacking.stderr);
    let name = gone.rsplit(['/', '\\']).next().unwrap();
    assert!(
        lacking.stdout.contains("1 originals are missing") && lacking.stdout.contains(name),
        "{}",
        lacking.stdout
    );
}

#[test]
fn a_backup_of_originals_on_the_disk_goes_to_a_storage_when_asked_and_else_to_the_disk() {
    let Some(tool) = restic() else { return };
    let cli = Cli::on_the_disk();
    let repo = cli.dir.path().join("repo");
    fs::create_dir(&repo).unwrap();
    let s = Set { cli, tool, repo };
    s.cli
        .run(&["import", s.cli.src().to_str().unwrap(), "--library", "family"])
        .ok();
    s.cli.run(&["backup", "set", s.repo.to_str().unwrap()]).ok();
    s.push();
    let storage = Pretend::start();
    let (access, key) = (storage.access("moved"), s.cli.dir.path().join("storage-key"));
    fs::write(&key, format!("{}\n{}\n", access.key_id, *access.secret)).unwrap();

    let count = s.cli.originals().len();
    let target = s.copy("copy");
    let from = [
        "backup",
        "restore",
        "--from",
        s.repo.to_str().unwrap(),
        target.to_str().unwrap(),
    ];
    let to = ["--originals", "storage", "--endpoint", &access.endpoint];
    let more = ["--bucket", &access.bucket, "--folder", "moved"];
    let args = [&from[..], &to, &more, &["--key-file", key.to_str().unwrap()]].concat();
    let tuning = "durable=0,password_memory_kib=64,password_passes=1,restore_wait_ms=1000";
    let said = s
        .cli
        .run_with(&args, &[("FOTELA_DEBUG_TUNING", std::ffi::OsStr::new(tuning))])
        .ok();
    let sent = format!("in folder moved of bucket bucket: 0 were there, {count} were sent");
    assert!(said.stdout.contains(&sent), "{}", said.stdout);
    assert_eq!(storage.originals().len(), count);
    assert_eq!(folder_files(&target.join("originals")), []);
    on(&s.cli, &target, &["verify", "--full"]).ok();

    // No terminal, and nobody said: to the disk, without a word.
    storage.asked();
    let disk = s.copy("copy2");
    let said = s.restore(&disk, &[]).ok();
    assert!(!said.stderr.contains("originals"), "{}", said.stderr);
    assert_eq!(folder_files(&disk.join("originals")).len(), count);
    on(&s.cli, &disk, &["verify", "--full"]).ok();
    assert_eq!(storage.asked(), Vec::<String>::new());
}

#[test]
fn a_restored_copy_names_no_sign_in_service_and_a_tied_account_there_can_be_given_a_password() {
    let Some(s) = Set::new(None) else { return };
    let create = ["account", "create", "anna", "--admin", "--outside-id", "user-0001"];
    assert_eq!(s.cli.run(&create).code, 0);
    let service = "[sign_in]\nauthorize = \"https://id.example/authorize\"\nissuer = \"https://id.example\"\njwks = \"{}\"\nname = \"Example sign-in\"\n";
    fs::write(s.cli.data().join("config.toml"), format!("# Mine.\n\n{service}")).unwrap();
    s.push();
    let target = s.copy("copy");
    let report = s.restore(&target, &["--json"]).ok().json();
    assert_eq!(
        (&report["operator_set_aside"], &report["sign_in_set_aside"]),
        (&false.into(), &true.into())
    );
    assert_eq!(fs::read_to_string(target.join("config.toml")).unwrap(), "# Mine.\n");
    assert_eq!(
        fs::read_to_string(target.join("config.toml.restored")).unwrap(),
        format!("# Mine.\n\n{service}")
    );
    let human = s.restore(&s.copy("copy2"), &[]).ok();
    assert!(human.stdout.contains("fotela account password"), "{}", human.stdout);

    let accounts = || s.cli.document(&target, DocScope::System, "accounts.json");
    assert!(accounts().contains("\"password\": \"outside\""));
    let data = target.to_str().unwrap();
    let given = s
        .cli
        .run_with_input(&["--data", data, "account", "password", "anna"], "a new password\n");
    assert_eq!(given.code, 0, "{}\n{}", given.stdout, given.stderr);
    assert!(accounts().contains("$argon2id$") && !accounts().contains("user-0001"));
}

#[test]
fn the_right_password_restores_and_a_missing_or_wrong_one_creates_nothing_and_is_never_shown() {
    let Some(s) = Set::new(Some(PASSWORD)) else { return };
    s.push();
    let target = s.copy("copy");

    let none = s.restore(&target, &[]);
    assert_eq!(none.code, 2, "{}\n{}", none.stdout, none.stderr);
    assert!(!target.exists());

    let wrong = s.cli.run_with_input(
        &[
            "backup",
            "restore",
            "--from",
            s.repo.to_str().unwrap(),
            target.to_str().unwrap(),
            "--password-stdin",
        ],
        "not the password\n",
    );
    assert_eq!(wrong.code, 2, "{}\n{}", wrong.stdout, wrong.stderr);
    assert!(!target.exists());
    assert!(!wrong.stdout.contains("not the password") && !wrong.stderr.contains("not the password"));

    let right = s.cli.run_with_input(
        &[
            "backup",
            "restore",
            "--from",
            s.repo.to_str().unwrap(),
            target.to_str().unwrap(),
            "--password-stdin",
            "--json",
        ],
        &format!("{PASSWORD}\n"),
    );
    assert_eq!(right.code, 0, "{}\n{}", right.stdout, right.stderr);
    assert!(!right.stdout.contains(PASSWORD) && !right.stderr.contains(PASSWORD));
    assert_eq!(dump(&s.cli, &target), dump(&s.cli, &s.cli.data()));
    assert!(!target.join("backup.json").exists());
}

/// Photos in external libraries of their own, scanned, with the backup folder set to take their files.
fn externals() -> Option<(Set, PathBuf, PathBuf)> {
    let s = Set::new(Cli::new().backup_password())?;
    let make = |name: &str, text: &str| {
        let dir = s.cli.dir.path().join(name);
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join(format!("{name}.jpg")), jpeg_with(text)).unwrap();
        fs::create_dir(dir.join("sub")).unwrap();
        fs::write(dir.join("sub").join("deep.jpg"), jpeg_with(&format!("{text} deep"))).unwrap();
        s.cli
            .run(&["library", "create", name, "--external", dir.to_str().unwrap()])
            .ok();
        s.cli.run(&["scan", "--library", name]).ok();
        dir
    };
    let trips = make("trips", "trips");
    let more = make("more", "more");
    s.cli.set_backup(&s.repo, true).ok();
    Some((s, trips, more))
}

#[test]
fn external_files_land_in_a_folder_per_library_under_external_to_and_the_originals_folders_are_untouched() {
    let Some((s, trips, more)) = externals() else { return };
    let (before_trips, before_more) = (folder_snapshot(&trips), folder_snapshot(&more));
    s.push();

    // Without --external-to the files are named as not restored.
    let plain = s.copy("plain");
    let run = s.restore_externals(&plain, &["--json"]);
    assert_eq!(run.code, 0, "{}\n{}", run.stdout, run.stderr);
    assert_eq!(run.json()["external"], json!([]));
    assert_eq!(run.json()["external_not_restored"], json!(["more", "trips"]));
    no_nulls(&run.json());
    let human = s.restore_externals(&s.copy("plain2"), &[]).ok();
    assert!(human.stdout.contains("--external-to"), "{}", human.stdout);

    let target = s.copy("copy");
    let ext = s.copy("ext");
    let run = s.restore_externals(&target, &["--external-to", ext.to_str().unwrap(), "--json"]);
    assert_eq!(run.code, 0, "{}\n{}", run.stdout, run.stderr);
    let report = run.json();
    no_nulls(&report);
    assert_eq!(report["external"], json!(["more", "trips"]));
    assert_eq!(report["external_not_restored"], json!([]));
    for (slug, dir) in [("trips", &trips), ("more", &more)] {
        let theirs: Vec<_> = folder_files(dir);
        assert!(theirs.len() == 2);
        assert_eq!(folder_files(&ext.join(slug)), theirs, "{slug}");
    }
    // library.json still names the original folder.
    let listed = on(&s.cli, &target, &["library", "list", "--json"]).ok().stdout;
    let folder = json!(fs::canonicalize(&trips).unwrap()).to_string();
    assert!(listed.contains(&folder), "{folder}: {listed}");
    assert_eq!(folder_snapshot(&trips), before_trips);
    assert_eq!(folder_snapshot(&more), before_more);
}

#[test]
fn external_to_is_accepted_when_the_backup_holds_no_external_files_and_says_so() {
    let Some(s) = Set::new(None) else { return };
    s.push();
    let ext = s.copy("ext");
    let run = s.restore(&s.copy("copy"), &["--external-to", ext.to_str().unwrap()]);
    assert_eq!(run.code, 0, "{}\n{}", run.stdout, run.stderr);
    assert!(run.stdout.contains("no files of external libraries"), "{}", run.stdout);
}

#[test]
fn a_restore_killed_at_either_point_leaves_a_folder_no_command_takes_for_a_data_directory() {
    for point in ["backup.restored_files", "backup.restored_cut"] {
        let Some(s) = Set::new(None) else { return };
        let watched = s.cli.dir.path().join("phone");
        fs::create_dir(&watched).unwrap();
        s.cli
            .run(&["watch", "add", watched.to_str().unwrap(), "--library", "family"])
            .ok();
        s.push();
        let target = s.copy("copy");
        let crashed = s.cli.crash(
            point,
            &[
                "backup",
                "restore",
                "--from",
                s.repo.to_str().unwrap(),
                target.to_str().unwrap(),
            ],
        );
        assert_eq!(crashed.code, EXIT_FAILPOINT, "{point}: {}", crashed.stderr);
        assert!(!target.join("instance.json").exists(), "{point}");
        assert!(!target.join("watch.json").exists(), "{point}");
        let before = folder_snapshot(&target);
        for args in [
            vec!["verify"],
            vec!["status"],
            vec!["library", "list"],
            vec!["rebuild"],
            vec!["debug", "dump"],
            vec!["import", s.cli.src().to_str().unwrap(), "--library", "family"],
            vec!["backup", "status"],
        ] {
            let run = on(&s.cli, &target, &args);
            assert_eq!(run.code, 2, "{point} {args:?}: {}\n{}", run.stdout, run.stderr);
        }
        let again = s.restore(&target, &[]);
        assert_eq!(again.code, 2, "{point}: {}\n{}", again.stdout, again.stderr);
        assert!(again.stderr.contains("remove"), "{point}: {}", again.stderr);
        assert_eq!(folder_snapshot(&target), before, "{point}");
    }
}

#[test]
fn a_cache_folder_shared_with_the_source_refuses_the_restore_before_anything_is_written() {
    let Some(s) = Set::new(None) else { return };
    let cache = s.cli.dir.path().join("cache");
    let with_cache = |args: &[&str]| s.cli.run_with(args, &[("FOTELA_CACHE", cache.as_os_str())]);
    with_cache(&["rebuild"]).ok();
    s.push();
    let before = folder_snapshot(&cache);
    assert!(!before.is_empty());

    let target = s.copy("copy");
    let run = with_cache(&[
        "backup",
        "restore",
        "--from",
        s.repo.to_str().unwrap(),
        target.to_str().unwrap(),
    ]);
    assert_eq!(run.code, 2, "{}\n{}", run.stdout, run.stderr);
    assert!(run.stderr.contains("FOTELA_CACHE"), "{}", run.stderr);
    assert!(!target.exists());
    assert_eq!(folder_snapshot(&cache), before);

    // Another cache folder is fine.
    let other = s.cli.dir.path().join("other-cache");
    let run = s.cli.run_with(
        &[
            "backup",
            "restore",
            "--from",
            s.repo.to_str().unwrap(),
            target.to_str().unwrap(),
        ],
        &[("FOTELA_CACHE", other.as_os_str())],
    );
    assert_eq!(run.code, 0, "{}\n{}", run.stdout, run.stderr);
    assert_eq!(folder_snapshot(&cache), before);
}

#[test]
fn restoring_an_incomplete_backup_names_the_newest_complete_one() {
    let Some(s) = Set::new(None) else { return };
    let first = s.push();
    std::fs::remove_file(&s.cli.original_paths()[0]).unwrap();
    let second = s.cli.run(&["backup", "push", "--json"]);
    assert_eq!(second.code, 1, "{}", second.stdout);
    let target = s.cli.dir.path().join("copy");
    let repo = s.repo.to_str().unwrap();
    let run = s
        .cli
        .run(&["backup", "restore", "--from", repo, target.to_str().unwrap(), "--json"]);
    assert_eq!(run.code, 1, "the original is missing in the copy too: {}", run.stdout);
    let report = run.json();
    assert_eq!(report["complete"], false);
    assert_eq!(report["newest_complete"], first);
}

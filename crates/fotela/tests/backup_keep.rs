//! `fotela backup list|verify|prune --from <dir>` on the real binary, against
//! the real restic: what is in a folder, whether it is whole, and what may go.
//! The rules themselves are unit-tested in `fotela-core` (`backup/keep.rs`).
//! The tests that need restic say `NOT TESTED` without it (and fail when
//! `FOTELA_TEST_BACKUP=works`).
//!
//! Old backups are made honestly: they are real pushes by fotela, and
//! afterwards `restic rewrite --forget --new-time` gives their snapshots an
//! older time (tags and contents stay as fotela wrote them). Pushes are all
//! made first, because a push does not care about times (it goes by backup id).

use crate::common;
use common::*;
use serde_json::Value;
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

const PASSWORD: &str = "correct horse battery staple";
/// A valid ULID that is no instance of ours.
const OTHER_INSTANCE: &str = "01ARZ3NDEKTSV4RRFFQ69G5FAV";
const OTHER_BACKUP: &str = "01ARZ3NDEKTSV4RRFFQ69G5FAW";

/// The folder holding the real restic, or `None` after saying `NOT TESTED`.
fn restic() -> Option<PathBuf> {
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

fn restic_command(tool: &Path, repo: &Path, password: Option<&str>, args: &[&str]) -> Command {
    let mut command = Command::new(tool.join("restic"));
    command.env_clear().args(["--no-cache", "-r"]).arg(repo);
    match password {
        Some(p) => command.env("RESTIC_PASSWORD", p),
        None => command.arg("--insecure-no-password"),
    };
    command.args(args);
    command
}

/// What restic says, run on its own.
fn restic_run(tool: &Path, repo: &Path, password: Option<&str>, args: &[&str]) -> std::process::Output {
    let out = restic_command(tool, repo, password, args).output().unwrap();
    assert!(
        out.status.success(),
        "restic {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    out
}

/// `YYYY-MM-DD HH:MM:SS` (UTC) for a moment `days` ago, which restic reads as local time:
/// the margins in these tests are whole days, so the difference does not matter.
fn days_ago(days: u64) -> String {
    let seconds = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() - days * 86_400;
    let (z, rest) = ((seconds / 86_400) as i64 + 719_468, seconds % 86_400);
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02}:{:02}",
        rest / 3600,
        rest % 3600 / 60,
        rest % 60
    )
}

struct Snap {
    id: String,
    tags: Vec<String>,
}

impl Snap {
    fn has(&self, tag: &str) -> bool {
        self.tags.iter().any(|t| t == tag)
    }
    fn backup(&self) -> Option<String> {
        self.tags.iter().find_map(|t| t.strip_prefix("backup=")).map(str::to_owned)
    }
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

struct Set {
    cli: Cli,
    tool: PathBuf,
    repo: PathBuf,
}

impl Set {
    /// A library with its files imported, backing up into an empty folder.
    fn new() -> Option<Set> {
        let tool = restic()?;
        let cli = Cli::new();
        cli.import().ok();
        let repo = cli.dir.path().join("repo");
        fs::create_dir(&repo).unwrap();
        cli.run(&["backup", "set", repo.to_str().unwrap()]).ok();
        Some(Set { cli, tool, repo })
    }

    /// A push; its backup id, whether it was complete.
    fn push(&self) -> (String, bool) {
        let run = self.cli.run(&["backup", "push", "--json"]);
        assert!(run.code == 0 || run.code == 1, "{}\n{}", run.stdout, run.stderr);
        let report = run.json();
        (
            report["backup_id"].as_str().unwrap().to_owned(),
            report["complete"].as_bool().unwrap(),
        )
    }

    fn snaps(&self) -> Vec<Snap> {
        let out = restic_run(&self.tool, &self.repo, None, &["snapshots", "--json"]);
        let list: Value = serde_json::from_slice(&out.stdout).unwrap();
        list.as_array()
            .unwrap()
            .iter()
            .map(|s| Snap {
                id: s["id"].as_str().unwrap().to_owned(),
                tags: s["tags"]
                    .as_array()
                    .map(|t| t.iter().map(|t| t.as_str().unwrap().to_owned()).collect())
                    .unwrap_or_default(),
            })
            .collect()
    }

    fn snapshot_ids(&self) -> BTreeSet<String> {
        self.snaps().into_iter().map(|s| s.id).collect()
    }

    /// Give every snapshot of a backup the time of `days` ago.
    fn age(&self, backup: &str, days: u64) {
        let when = days_ago(days);
        for snap in self.snaps().into_iter().filter(|s| s.backup().as_deref() == Some(backup)) {
            restic_run(
                &self.tool,
                &self.repo,
                None,
                &["rewrite", "--forget", "--new-time", &when, &snap.id],
            );
        }
    }

    /// A snapshot that is not made by a push, with the given tags and `days` old.
    fn add_snapshot(&self, tags: &str, days: u64) {
        let folder = self.cli.dir.path().join("stranger");
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("note.txt"), tags).unwrap();
        let mut args = vec!["backup", "--time"];
        let when = days_ago(days);
        args.push(&when);
        args.extend(["--host", "fotela", "--tag", tags, folder.to_str().unwrap()]);
        restic_run(&self.tool, &self.repo, None, &args);
    }

    fn command(&self, args: &[&str]) -> Run {
        let mut full = vec!["backup", args[0], "--from", self.repo.to_str().unwrap()];
        full.extend_from_slice(&args[1..]);
        self.cli.run(&full)
    }

    fn prune(&self, apply: bool) -> Value {
        let mut args = vec!["prune", "--json"];
        if apply {
            args.push("--apply");
        }
        let run = self.command(&args);
        assert_eq!(run.code, 0, "{}\n{}", run.stdout, run.stderr);
        let answer = run.json();
        no_nulls(&answer);
        answer
    }

    /// The files below `originals/family` of the data directory, as bytes by name.
    fn originals(&self) -> Vec<PathBuf> {
        self.cli
            .files("originals/family")
            .into_iter()
            .filter(|f| !f.starts_with('.'))
            .map(|f| self.cli.data().join("originals/family").join(f))
            .collect()
    }

    /// The bytes of `original` (a path in the data directory) as the files snapshot of `backup` holds them.
    fn restored(&self, backup: &str, original: &Path) -> Vec<u8> {
        let files = self
            .snaps()
            .into_iter()
            .find(|s| s.backup().as_deref() == Some(backup) && s.has("part=files"))
            .unwrap_or_else(|| panic!("{backup} has no files snapshot"));
        let target = self.cli.dir.path().join(format!("restored-{backup}"));
        restic_run(
            &self.tool,
            &self.repo,
            None,
            &["restore", &files.id, "--target", target.to_str().unwrap()],
        );
        let relative = original.strip_prefix(self.cli.data()).unwrap();
        fs::read(target.join(relative)).unwrap_or_else(|e| panic!("{} is not restored: {e}", relative.display()))
    }
}

fn names(answer: &Value, key: &str) -> Vec<String> {
    answer[key]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| b["backup_id"].as_str().unwrap().to_owned())
        .collect()
}

#[test]
fn list_shows_each_backup_newest_first_with_its_time_completeness_and_parts() {
    let Some(s) = Set::new() else { return };
    let (first, _) = s.push();
    let (second, _) = s.push();
    s.add_snapshot("holiday", 1);
    let run = s.command(&["list", "--json"]);
    assert_eq!(run.code, 0, "{}\n{}", run.stdout, run.stderr);
    let listing = run.json();
    no_nulls(&listing);
    assert_eq!(names(&listing, "backups"), vec![second.clone(), first.clone()]);
    let newest = &listing["backups"][0];
    assert_eq!(newest["complete"], true);
    assert!(newest["time"].as_str().unwrap().contains('T'));
    assert_eq!(newest["instance"].as_str().unwrap().len(), 26);
    let parts: Vec<&str> = newest["parts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["part"].as_str().unwrap())
        .collect();
    assert_eq!(parts, vec!["files", "cut"]);
    assert_eq!(listing["foreign"], 1);
    assert_eq!(listing["without_cut"], 0);

    let human = s.command(&["list"]).ok();
    assert!(
        human.stdout.contains(&second) && human.stdout.contains("complete") && human.stdout.contains("files, cut"),
        "{}",
        human.stdout
    );
    assert!(human.stdout.find(&second) < human.stdout.find(&first));
}

#[test]
fn list_says_which_data_directory_each_backup_is_of_and_counts_unfinished_ones() {
    let Some(s) = Set::new() else { return };
    s.push();
    // A backup of another data directory, and a half of one that never got its cut.
    s.add_snapshot(
        &format!("fotela-1,instance={OTHER_INSTANCE},backup={OTHER_BACKUP},part=cut,complete"),
        1,
    );
    s.add_snapshot(
        &format!("fotela-1,instance={OTHER_INSTANCE},backup=01ARZ3NDEKTSV4RRFFQ69G5FAX,part=files"),
        1,
    );
    let listing = s.command(&["list", "--json"]).ok().json();
    let instances: BTreeSet<&str> = listing["backups"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| b["instance"].as_str().unwrap())
        .collect();
    assert!(instances.contains(OTHER_INSTANCE) && instances.len() == 2, "{instances:?}");
    assert_eq!(listing["without_cut"], 1);
}

#[test]
fn prune_without_apply_names_what_would_go_and_changes_nothing_then_apply_removes_exactly_that() {
    let Some(s) = Set::new() else { return };
    let (old, _) = s.push();
    let (middle, _) = s.push();
    let (recent, _) = s.push();
    let (newest, _) = s.push();
    s.age(&old, 40);
    s.age(&middle, 35);
    s.age(&recent, 29);
    let before = s.snapshot_ids();
    let folder_before = folder_files(&s.repo);

    let dry = s.prune(false);
    assert_eq!(dry["applied"], false);
    assert_eq!(names(&dry, "remove"), vec![middle.clone(), old.clone()]);
    let kept: Vec<(String, String)> = dry["keep"]
        .as_array()
        .unwrap()
        .iter()
        .map(|k| {
            (
                k["backup_id"].as_str().unwrap().to_owned(),
                k["reason"].as_str().unwrap().to_owned(),
            )
        })
        .collect();
    assert_eq!(
        kept,
        vec![(newest.clone(), "newest".to_owned()), (recent.clone(), "recent".to_owned())]
    );
    assert_eq!(dry["removed_snapshots"], 0);
    assert_eq!(s.snapshot_ids(), before, "a dry run removed something");
    assert_eq!(folder_files(&s.repo), folder_before, "a dry run changed the folder");
    let human = s.command(&["prune"]).ok();
    assert!(
        human.stdout.contains("would remove") && human.stdout.contains(&old) && human.stdout.contains("dry run"),
        "{}",
        human.stdout
    );
    assert!(human.stdout.contains("the newest backup"), "{}", human.stdout);

    let named: BTreeSet<String> = dry["remove"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|b| {
            b["snapshots"]
                .as_array()
                .unwrap()
                .iter()
                .map(|s| s.as_str().unwrap().to_owned())
        })
        .collect();
    assert_eq!(named.len(), 4, "two backups of two snapshots");
    let applied = s.prune(true);
    assert_eq!(applied["applied"], true);
    assert_eq!(names(&applied, "remove"), vec![middle, old]);
    assert_eq!(applied["removed_snapshots"], 4);
    let after = s.snapshot_ids();
    assert_eq!(after, before.difference(&named).cloned().collect::<BTreeSet<_>>());
    let listing = s.command(&["list", "--json"]).ok().json();
    assert_eq!(names(&listing, "backups"), vec![newest, recent]);
    s.command(&["verify", "--full"]).ok();
    // Nothing more to remove.
    let again = s.command(&["prune"]).ok();
    assert!(again.stdout.contains("no backup to remove"), "{}", again.stdout);
}

#[test]
fn a_vanished_original_is_still_restorable_after_40_days_of_backups_and_a_prune() {
    let Some(s) = Set::new() else { return };
    // Complete before the loss: the older one is what prune may remove.
    let (older, _) = s.push();
    let (last_complete, complete) = s.push();
    assert!(complete);
    let victim = s.originals()[0].clone();
    let bytes = fs::read(&victim).unwrap();
    fs::remove_file(&victim).unwrap();
    let (lost_a, complete_a) = s.push();
    let (lost_b, complete_b) = s.push();
    assert!(!complete_a && !complete_b);
    s.age(&older, 80);
    s.age(&last_complete, 45);
    s.age(&lost_a, 40);

    let dry = s.prune(false);
    assert_eq!(names(&dry, "remove"), vec![older.clone()], "{dry:#}");
    let applied = s.prune(true);
    assert_eq!(names(&applied, "remove"), vec![older]);
    let list = s.command(&["list", "--json"]).ok().json();
    assert_eq!(names(&list, "backups"), vec![lost_b, lost_a, last_complete.clone()]);
    assert_eq!(s.restored(&last_complete, &victim), bytes);
}

#[test]
fn a_photo_backed_up_during_an_earlier_loss_and_lost_itself_is_still_restorable_after_a_prune() {
    let Some(s) = Set::new() else { return };
    let (oldest, _) = s.push();
    let (last_complete, _) = s.push();
    // A photo is imported, one original is damaged (an import would bring a damaged one back
    // whole, so the damage comes last), and the photo is backed up; its original then vanishes.
    let known: BTreeSet<PathBuf> = s.originals().into_iter().collect();
    s.cli.write("later.jpg", &jpeg_with("the photo that is lost second"));
    s.cli.import().ok();
    let photo = s
        .originals()
        .into_iter()
        .find(|p| !known.contains(p))
        .expect("the new original");
    let damaged = known.iter().next().unwrap().clone();
    let good = fs::read(&damaged).unwrap();
    fs::write(&damaged, &good[..good.len() / 2]).unwrap();
    let photo_bytes = fs::read(&photo).unwrap();
    let (with_photo, complete) = s.push();
    assert!(!complete);
    fs::remove_file(&photo).unwrap();
    let (second_loss, complete) = s.push();
    assert!(!complete);
    let (newest, complete) = s.push();
    assert!(!complete);
    s.age(&oldest, 100);
    s.age(&last_complete, 80);
    s.age(&with_photo, 50);
    s.age(&second_loss, 45);

    let applied = s.prune(true);
    // Only what is older than the newest complete backup goes; the backup that holds the photo is
    // more than 30 days older than the newest, and stays.
    assert_eq!(names(&applied, "remove"), vec![oldest]);
    let reasons: Vec<(String, String)> = applied["keep"]
        .as_array()
        .unwrap()
        .iter()
        .map(|k| {
            (
                k["backup_id"].as_str().unwrap().to_owned(),
                k["reason"].as_str().unwrap().to_owned(),
            )
        })
        .collect();
    assert!(
        reasons.contains(&(with_photo.clone(), "after_newest_complete".to_owned())),
        "{reasons:?}"
    );
    assert!(reasons.contains(&(newest, "newest".to_owned())));
    assert_eq!(s.restored(&with_photo, &photo), photo_bytes);
}

#[test]
fn prune_leaves_foreign_snapshots_alone_and_counts_them() {
    let Some(s) = Set::new() else { return };
    let (old, _) = s.push();
    let (newest, _) = s.push();
    s.age(&old, 40);
    s.add_snapshot("holiday", 200);
    // Marked as ours but with tags that cannot be read.
    s.add_snapshot("fotela-1,backup=nonsense", 200);
    let applied = s.prune(true);
    assert_eq!(applied["foreign"], 2);
    assert_eq!(names(&applied, "remove"), vec![old]);
    let tags: Vec<Vec<String>> = s.snaps().into_iter().map(|s| s.tags).collect();
    assert!(tags.iter().any(|t| t == &["holiday"]));
    assert!(tags.iter().any(|t| t.contains(&"backup=nonsense".to_owned())));
    assert!(s.snaps().iter().any(|n| n.backup().as_deref() == Some(newest.as_str())));
    let human = s.command(&["prune"]).ok();
    assert!(
        human.stdout.contains("2 snapshot(s) that are not fotela's"),
        "{}",
        human.stdout
    );
}

#[test]
fn prune_refuses_a_folder_with_backups_of_two_data_directories_and_removes_nothing() {
    let Some(s) = Set::new() else { return };
    let (old, _) = s.push();
    s.push();
    s.age(&old, 40);
    s.add_snapshot(
        &format!("fotela-1,instance={OTHER_INSTANCE},backup={OTHER_BACKUP},part=cut,complete"),
        1,
    );
    let before = s.snapshot_ids();
    for args in [vec!["prune"], vec!["prune", "--apply"]] {
        let run = s.command(&args);
        assert_eq!(run.code, 2, "{}\n{}", run.stdout, run.stderr);
        assert!(run.stderr.contains("more than one data directory"), "{}", run.stderr);
        assert!(run.stderr.contains(s.repo.to_str().unwrap()), "{}", run.stderr);
    }
    assert_eq!(s.snapshot_ids(), before);
    // `list` still shows both.
    s.command(&["list"]).ok();
}

#[test]
fn prune_while_a_backup_holds_the_folder_is_exit_2_naming_it_and_removes_nothing() {
    use std::io::Write;
    let Some(s) = Set::new() else { return };
    let (old, _) = s.push();
    s.push();
    s.age(&old, 40);
    let before = s.snapshot_ids();
    // A backup of standard input is running for as long as the pipe stays open.
    let mut running = restic_command(&s.tool, &s.repo, None, &["backup", "--stdin", "--tag", "running"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    running.stdin.as_mut().unwrap().write_all(b"x").unwrap();
    let locks = s.repo.join("locks");
    let started = std::time::Instant::now();
    while fs::read_dir(&locks).map(|d| d.count()).unwrap_or(0) == 0 {
        assert!(started.elapsed().as_secs() < 20, "restic took no lock");
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let run = s.command(&["prune", "--apply"]);
    drop(running.stdin.take());
    let _ = running.wait();
    assert_eq!(run.code, 2, "{}\n{}", run.stdout, run.stderr);
    assert!(run.stderr.contains(s.repo.to_str().unwrap()), "{}", run.stderr);
    let after: BTreeSet<String> = s.snaps().into_iter().filter(|n| !n.has("running")).map(|n| n.id).collect();
    assert_eq!(after, before);
}

#[test]
fn verify_is_clean_exit_0_and_with_full_finds_one_flipped_byte_exit_1() {
    let Some(s) = Set::new() else { return };
    s.push();
    s.command(&["verify"]).ok();
    let clean = s.command(&["verify", "--full", "--json"]).ok().json();
    assert_eq!(clean, serde_json::json!({"full": true, "ok": true, "problems": []}));

    // The biggest stored file holds photo data; one byte of it is changed.
    let mut packs: Vec<PathBuf> = Vec::new();
    for sub in fs::read_dir(s.repo.join("data")).unwrap() {
        for file in fs::read_dir(sub.unwrap().path()).unwrap() {
            packs.push(file.unwrap().path());
        }
    }
    packs.sort_by_key(|p| fs::metadata(p).unwrap().len());
    let pack = packs.pop().unwrap();
    let mut bytes = fs::read(&pack).unwrap();
    let middle = bytes.len() / 2;
    bytes[middle] ^= 0x01;
    // restic keeps its files read-only: put the changed copy in the same place.
    fs::remove_file(&pack).unwrap();
    fs::write(&pack, bytes).unwrap();

    let run = s.command(&["verify", "--full", "--json"]);
    assert_eq!(run.code, 1, "{}\n{}", run.stdout, run.stderr);
    let answer = run.json();
    no_nulls(&answer);
    assert_eq!(answer["ok"], false);
    assert!(!answer["problems"].as_array().unwrap().is_empty());
    let human = s.command(&["verify", "--full"]);
    assert_eq!(human.code, 1);
    assert!(human.stdout.contains("PROBLEM"), "{}", human.stdout);
}

#[test]
fn a_folder_without_a_repository_a_wrong_password_and_a_build_without_restic_are_exit_2() {
    let Some(tool) = restic() else { return };
    let cli = Cli::new();
    let empty = cli.dir.path().join("empty");
    fs::create_dir(&empty).unwrap();
    let locked = cli.dir.path().join("locked");
    fs::create_dir(&locked).unwrap();
    restic_run(&tool, &locked, Some(PASSWORD), &["init"]);
    let nothing = cli.dir.path().join("no-tool");
    fs::create_dir_all(&nothing).unwrap();
    let go = |dir: &Path, what: &str, input: Option<&str>, env: &[(&str, &std::ffi::OsStr)]| {
        let mut args = vec!["backup", what, "--from", dir.to_str().unwrap()];
        if what == "prune" {
            args.push("--apply");
        }
        match input {
            Some(input) => {
                args.push("--password-stdin");
                assert!(env.is_empty());
                cli.run_with_input(&args, input)
            }
            None => cli.run_with(&args, env),
        }
    };
    for what in ["list", "verify", "prune"] {
        let run = go(&empty, what, None, &[]);
        assert_eq!(run.code, 2, "{what}: {}\n{}", run.stdout, run.stderr);
        assert!(run.stderr.contains("no backup repository"), "{what}: {}", run.stderr);
        assert!(run.stderr.contains(empty.to_str().unwrap()), "{what}: {}", run.stderr);

        let run = go(&locked, what, Some("not the password at all\n"), &[]);
        assert_eq!(run.code, 2, "{what}: {}\n{}", run.stdout, run.stderr);
        assert!(
            !run.stdout.contains("not the password at all") && !run.stderr.contains("not the password at all"),
            "{what}"
        );
        // No password given to a folder that has one.
        assert_eq!(go(&locked, what, None, &[]).code, 2, "{what}");

        let run = go(&empty, what, None, &[("FOTELA_BACKUP_TOOL_DIR", nothing.as_os_str())]);
        assert_eq!(run.code, 2, "{what}");
        assert!(run.stderr.contains("without restic"), "{what}: {}", run.stderr);
    }
}

#[test]
fn any_existing_password_works_with_password_stdin_however_short() {
    let Some(tool) = restic() else { return };
    let cli = Cli::new();
    let repo = cli.dir.path().join("repo");
    fs::create_dir(&repo).unwrap();
    restic_run(&tool, &repo, Some("abc"), &["init"]);
    for what in ["list", "verify", "prune"] {
        let run = cli.run_with_input(
            &["backup", what, "--from", repo.to_str().unwrap(), "--password-stdin"],
            "abc\n",
        );
        assert_eq!(run.code, 0, "{what}: {}\n{}", run.stdout, run.stderr);
        assert!(!run.stdout.contains("abc\n") && !run.stderr.contains("abc"));
    }
    // An empty line is still no password.
    let run = cli.run_with_input(
        &["backup", "list", "--from", repo.to_str().unwrap(), "--password-stdin"],
        "\n",
    );
    assert_eq!(run.code, 2, "{}", run.stderr);
}

#[test]
fn the_three_commands_need_no_data_directory_and_take_a_folder_given_relative_to_where_they_run() {
    let Some(s) = Set::new() else { return };
    s.push();
    let tool = std::env::var_os("FOTELA_BACKUP_TOOL_DIR").unwrap();
    for args in [
        vec!["backup", "list", "--from", "repo", "--json"],
        vec!["backup", "verify", "--from", "repo", "--json"],
        vec!["backup", "prune", "--from", "repo", "--json"],
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_fotela"))
            .args(&args)
            .current_dir(s.cli.dir.path())
            .env_remove("FOTELA_DATA")
            .env("FOTELA_BACKUP_TOOL_DIR", &tool)
            .output()
            .unwrap();
        assert_eq!(
            out.status.code(),
            Some(0),
            "{args:?}: {}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        no_nulls(&serde_json::from_slice(&out.stdout).unwrap());
    }
    // Where the data directory is needed, the lack of one is still said.
    let out = Command::new(env!("CARGO_BIN_EXE_fotela"))
        .args(["backup", "status"])
        .env_remove("FOTELA_DATA")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("no data directory"));
}

#[test]
fn the_three_commands_run_while_a_server_holds_the_data_directory() {
    let Some(s) = Set::new() else { return };
    let (old, _) = s.push();
    s.push();
    s.age(&old, 40);
    let server = Server::start(&s.cli);
    // `status` and `push` need the data directory, so they are refused; these do not open it.
    let busy = s.cli.run(&["backup", "status"]);
    assert_eq!(busy.code, 2, "{}", busy.stderr);
    s.command(&["list"]).ok();
    s.command(&["verify", "--full"]).ok();
    let dry = s.prune(false);
    assert_eq!(dry["remove"].as_array().unwrap().len(), 1);
    let applied = s.prune(true);
    assert_eq!(applied["removed_snapshots"], 2);
    drop(server);
}

#[test]
fn prune_with_apply_removes_the_data_an_interrupted_backup_left_and_without_it_nothing() {
    let Some(s) = Set::new() else { return };
    s.push();
    let size = |s: &Set| folder_files(&s.repo).iter().map(|(_, b)| b.len()).sum::<usize>();
    let whole = size(&s);
    // A pack no index names, as a killed restic leaves them: a copy of one under the name of other bytes.
    let pack = folder_files(&s.repo)
        .into_iter()
        .find(|(name, _)| name.starts_with("data"))
        .unwrap();
    let mut bytes = pack.1;
    bytes.reverse();
    let name = "ab".repeat(32);
    let folder = s.repo.join("data/ab");
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join(&name), &bytes).unwrap();
    let left = size(&s);
    assert!(left > whole);
    s.command(&["prune"]).ok();
    assert_eq!(size(&s), left);
    let run = s.command(&["prune", "--apply"]).ok();
    assert!(run.stdout.contains("data that no backup uses"), "{}", run.stdout);
    assert!(!folder.join(&name).exists());
    assert_eq!(s.command(&["verify", "--full"]).code, 0);
}

//! The real program killed at each step of a backup and of a restore, and two programs at one
//! backup folder. What a killed program held of the folder lapses after ten minutes, which is not
//! waited for here: its file is set back. Every test needs restic; without it they say
//! `NOT TESTED` (and fail when `FOTELA_TEST_BACKUP=works`).
#![cfg(not(windows))]

use crate::backup_restore::{Set, on, restic};
use crate::common::*;
use crate::storage_behind::{TUNED, UPLOADS, start};
use fotela_media::testkit::{JpegSpec, jpeg};
use fotela_store::s3::pretend::Pretend;
use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read};
use std::path::Path;
use std::time::{Duration, SystemTime};

const EXIT_FAILPOINT: i32 = 86;
/// A restore does not wait two minutes here for the server that had the folder.
const RESTORING: &str = "durable=0,password_memory_kib=64,password_passes=1,restore_wait_ms=1000";
const ON: (&str, &str) = ("FOTELA_DEBUG_ORIGINALS", "on");
const REFUSED_TAIL: &str = "if it was killed, try again ten minutes after that";

/// `cli`'s photos imported, and a backup folder set for them.
fn set_up(cli: Cli) -> Option<Set> {
    let tool = restic()?;
    cli.import().ok();
    let repo = cli.dir.path().join("repo");
    fs::create_dir(&repo).unwrap();
    cli.run(&["backup", "set", repo.to_str().unwrap()]).ok();
    Some(Set { cli, tool, repo })
}

fn storage(s: &Set) -> &Pretend {
    s.cli.storage.as_ref().unwrap()
}

/// Makes what a killed program held of the folder one minute older than what lapses.
fn lapse(repo: &Path) {
    let then = SystemTime::now() - Duration::from_secs(11 * 60);
    for entry in fs::read_dir(repo.join("originals/.busy")).unwrap() {
        let path = entry.unwrap().path();
        if path.file_name().unwrap().to_str().unwrap().parse::<u64>().is_ok() {
            let file = File::options().write(true).open(path).unwrap();
            file.set_modified(then).unwrap();
        }
    }
}

fn name_of(path: &str) -> &str {
    path.rsplit('/').next().unwrap()
}

/// The originals in a storage, without what is there beside them.
fn originals(storage: &Pretend) -> Vec<String> {
    let mut names = storage.originals();
    names.retain(|name| !name.ends_with("/greeting"));
    names
}

/// The names of the whole copies in the backup folder.
fn copies(repo: &Path) -> BTreeSet<String> {
    let files = list(&repo.join("originals")).into_iter();
    let whole = files.filter(|f| !f.starts_with(".busy") && !f.ends_with(".part") && !f.ends_with(".damaged"));
    whole.map(|f| name_of(&f).to_owned()).collect()
}

/// The backups that there are, newest first.
fn backups(s: &Set) -> Vec<String> {
    let from = s.repo.to_str().unwrap();
    let listed = s.cli.run(&["backup", "list", "--from", from, "--json"]).ok().json();
    let all = listed["backups"].as_array().unwrap().iter();
    all.map(|b| b["backup_id"].as_str().unwrap().to_owned()).collect()
}

fn prune(s: &Set) -> Run {
    s.cli.run(&["backup", "prune", "--from", s.repo.to_str().unwrap(), "--apply"])
}

/// The command of a restore into `target`, with `extra` after it.
fn restoring<'a>(s: &'a Set, target: &'a Path, extra: &[&'a str]) -> Vec<&'a str> {
    let from = [
        "backup",
        "restore",
        "--from",
        s.repo.to_str().unwrap(),
        target.to_str().unwrap(),
    ];
    [&from[..], extra].concat()
}

fn restore_tuned(s: &Set, args: &[&str], failpoint: Option<&str>) -> Run {
    let mut env = vec![("FOTELA_DEBUG_TUNING", OsStr::new(RESTORING))];
    env.extend(failpoint.map(|point| ("FOTELA_FAILPOINT", OsStr::new(point))));
    s.cli.run_with(args, &env)
}

/// Starts a command that pauses at `point`, and comes back when it is there. What it returns waits
/// for the command to end, and gives its exit code and all that it said.
fn paused(s: &Set, args: &[&str], point: &str, ms: u32) -> impl FnOnce() -> (i32, String) + use<> {
    let armed = format!("{point}:pause={ms}");
    let env = [
        ("FOTELA_DEBUG_TUNING", OsStr::new(RESTORING)),
        ("FOTELA_FAILPOINT", OsStr::new(&armed)),
    ];
    let mut child = s.cli.spawn_with(args, &env);
    let mut err = BufReader::new(child.stderr.take().unwrap());
    let mut said = String::new();
    while !said.contains(&format!("failpoint {point} reached")) {
        assert!(err.read_line(&mut said).unwrap() > 0, "{point} was not reached: {said}");
    }
    move || {
        err.read_to_string(&mut said).unwrap();
        let out = child.wait_with_output().unwrap();
        (out.status.code().unwrap(), said)
    }
}

/// Every photo of the data directory at `data` is served with the bytes that were imported.
fn every_photo_opens(cli: &Cli, data: &Path) {
    let env = [
        ("FOTELA_DATA", data.as_os_str()),
        ("FOTELA_DEBUG_TUNING", OsStr::new(TUNED)),
        (ON.0, OsStr::new(ON.1)),
    ];
    let (server, _log) = Server::start_captured(cli, &[], &env);
    // The screenshot has no date, and is in the list beside.
    let mut items = Vec::new();
    for undated in [0, 1] {
        let path = format!("/api/v1/libraries/family/timeline?limit=100&undated={undated}");
        items.extend(server.get(&path).json()["items"].as_array().unwrap().clone());
    }
    assert_eq!(items.len(), 12, "{items:?}");
    let imported = list(&cli.src());
    for item in items {
        let name = item["name"].as_str().unwrap();
        let source = imported.iter().find(|path| name_of(path) == name).unwrap();
        let served = server.get(&format!("/o/{}", item["id"].as_str().unwrap()));
        assert_eq!(served.status, 200, "{name}");
        assert!(served.body == fs::read(cli.src().join(source)).unwrap(), "{name}");
    }
}

fn verified(cli: &Cli, data: &Path) {
    let report = cli.run_with(
        &["verify", "--full"],
        &[("FOTELA_DATA", data.as_os_str()), (ON.0, OsStr::new(ON.1))],
    );
    let said = format!("{}{}", report.stdout, report.stderr);
    assert_eq!(report.code, 0, "{}: {said}", data.display());
    assert!(report.stdout.contains(" 0 warnings"), "{}: {said}", data.display());
}

fn whole(cli: &Cli, data: &Path) {
    verified(cli, data);
    every_photo_opens(cli, data);
}

#[test]
fn a_backup_killed_while_it_copies_is_refused_for_ten_minutes_and_then_fetches_only_the_rest() {
    let Some(s) = set_up(Cli::with_storage()) else { return };
    let there = originals(storage(&s));
    let killed = s.cli.crash("backup.copied_one@2", &["backup", "push"]);
    assert_eq!(killed.code, EXIT_FAILPOINT, "{}", killed.stderr);
    let kept = copies(&s.repo);
    assert!(kept.len() >= 2 && kept.len() < there.len(), "{kept:?}");

    let refused = s.cli.run(&["backup", "push"]);
    assert_eq!(refused.code, 2, "{}{}", refused.stdout, refused.stderr);
    let works = "another program (backup) has been working on the originals there since ";
    assert!(refused.stderr.contains(works), "{}", refused.stderr);
    assert!(refused.stderr.contains(REFUSED_TAIL), "{}", refused.stderr);
    assert_eq!(backups(&s), Vec::<String>::new());

    lapse(&s.repo);
    storage(&s).asked();
    s.push();
    let asked = storage(&s).asked();
    for name in &there {
        let times = asked.iter().filter(|line| **line == format!("GET {name}")).count();
        let lacked = !kept.contains(name_of(name));
        assert_eq!(times, usize::from(lacked), "{name}: {asked:#?}");
    }
    assert_eq!(copies(&s.repo).len(), there.len());
    let from = s.repo.to_str().unwrap();
    s.cli.run(&["backup", "verify", "--from", from, "--full"]).ok();
}

#[test]
fn a_backup_killed_after_it_copied_or_after_restic_or_after_the_cut_is_followed_by_a_complete_one() {
    for (point, made) in [("backup.copied", 0), ("backup.files_pushed", 0), ("backup.cut_pushed", 1)] {
        let Some(s) = set_up(Cli::with_storage()) else { return };
        let there = originals(storage(&s));
        let killed = s.cli.crash(point, &["backup", "push"]);
        assert_eq!(killed.code, EXIT_FAILPOINT, "{point}: {}", killed.stderr);
        let before = backups(&s);
        assert_eq!(before.len(), made, "{point}");

        lapse(&s.repo);
        storage(&s).asked();
        let next = s.push();
        let after = backups(&s);
        assert_eq!(after, [&[next][..], &before].concat(), "{point}");
        let asked = storage(&s).asked();
        let again = there.iter().filter(|name| asked.contains(&format!("GET {name}")));
        assert_eq!(again.count(), 0, "{point}: {asked:#?}");
        let from = s.repo.to_str().unwrap();
        s.cli.run(&["backup", "verify", "--from", from, "--full"]).ok();
    }
}

#[test]
fn a_backup_that_slept_makes_no_cut_when_another_computer_pruned_meanwhile() {
    let Some(s) = set_up(Cli::with_storage()) else { return };
    s.push();
    let later = JpegSpec {
        date_time_original: Some("2022:03:04 05:06:07"),
        payload: b"later",
        ..Default::default()
    };
    s.cli.write("later.jpg", &jpeg(&later));
    s.cli.import().ok();
    let before = backups(&s);

    // Longer than the prune takes, which is several runs of restic: it is done when this one wakes.
    let slept = paused(&s, &["backup", "push"], "backup.files_pushed", 15_000);
    lapse(&s.repo);
    prune(&s).ok();
    let (code, said) = slept();
    assert_eq!(code, 2, "{said}");
    assert!(said.contains("another program took the folder over"), "{said}");
    assert_eq!(backups(&s), before);
}

#[test]
fn a_pruning_is_refused_while_another_computer_restores() {
    let Some(s) = set_up(Cli::with_storage()) else { return };
    s.push();
    let target = s.copy("copy");
    let args = restoring(&s, &target, &["--originals", "disk"]);
    let restored = paused(&s, &args, "backup.restored_files", 10_000);
    let refused = prune(&s);
    assert_eq!(refused.code, 2, "{}{}", refused.stdout, refused.stderr);
    let works = "another program (restore) has been working on the originals there since ";
    assert!(refused.stderr.contains(works), "{}", refused.stderr);
    let (code, said) = restored();
    assert_eq!(code, 0, "{said}");
    // Given back, so nothing keeps the next one waiting.
    prune(&s).ok();
}

#[test]
fn a_restore_to_a_disk_that_was_killed_is_no_data_directory_and_works_in_an_empty_folder() {
    for point in ["backup.originals_restored", "backup.restored_files", "backup.restored_cut"] {
        let Some(s) = set_up(Cli::with_storage()) else { return };
        s.push();
        let (target, other) = (s.copy("copy"), s.copy("other"));
        let killed = s.cli.crash(point, &restoring(&s, &target, &["--originals", "disk"]));
        assert_eq!(killed.code, EXIT_FAILPOINT, "{point}: {}", killed.stderr);
        assert!(!target.join("instance.json").exists(), "{point}");
        for args in [
            &["verify"][..],
            &["status"],
            &["library", "list"],
            &["rebuild"],
            &["debug", "dump"],
            &["serve", "--port", "0"],
        ] {
            let run = on(&s.cli, &target, args);
            assert_eq!(run.code, 2, "{point} {args:?}: {}\n{}", run.stdout, run.stderr);
        }
        // Only this one is killed while it holds the copies.
        if point == "backup.restored_files" {
            let refused = s.restore(&other, &["--originals", "disk"]);
            assert_eq!(refused.code, 2, "{point}: {}{}", refused.stdout, refused.stderr);
            assert!(refused.stderr.contains(REFUSED_TAIL), "{}", refused.stderr);
            assert!(!other.exists());
            lapse(&s.repo);
        }
        s.restore(&other, &["--originals", "disk", "--full"]).ok();
        whole(&s.cli, &other);
    }
}

#[test]
fn a_restore_into_a_storage_killed_at_each_step_works_again_with_take_over() {
    // The point, and whether the restore holds the copies when it is killed there.
    for (point, holds) in [
        ("restore.storage_tried", false),
        ("restore.taken_over", true),
        ("restore.original_sent@2", true),
        ("restore.originals_sent", true),
        ("restore.instance_written", false),
    ] {
        let Some(s) = set_up(Cli::with_storage()) else { return };
        s.push();
        // Into the storage it was in, which is the old server's, and has lost all but three.
        let storage = storage(&s);
        let all = originals(storage);
        for name in &all[3..] {
            storage.set_file(name, None);
        }
        let (target, other) = (s.copy("copy"), s.copy("other"));
        let extra = ["--originals", "storage", "--take-over"];
        let killed = restore_tuned(&s, &restoring(&s, &target, &extra), Some(point));
        assert_eq!(killed.code, EXIT_FAILPOINT, "{point}: {}", killed.stderr);
        assert_eq!(
            target.join("instance.json").exists(),
            point == "restore.instance_written",
            "{point}"
        );
        // With its `instance.json` it is a data directory already. Serving it builds the index,
        // which the restore had not got to, so it is checked after.
        if point == "restore.instance_written" {
            every_photo_opens(&s.cli, &target);
            verified(&s.cli, &target);
        }
        if holds {
            let refused = restore_tuned(&s, &restoring(&s, &other, &extra), None);
            assert_eq!(refused.code, 2, "{point}: {}{}", refused.stdout, refused.stderr);
            assert!(refused.stderr.contains(REFUSED_TAIL), "{}", refused.stderr);
            assert!(!other.exists());
            lapse(&s.repo);
        }
        restore_tuned(&s, &restoring(&s, &other, &extra), None).ok();
        assert_eq!(originals(storage), all, "{point}");
        whole(&s.cli, &other);
    }
}

#[test]
fn a_restore_of_a_disk_library_into_a_storage_killed_between_two_originals_works_again_with_take_over() {
    let Some(s) = set_up(Cli::on_the_disk()) else { return };
    s.push();
    let count = s.cli.originals().len();
    let storage = Pretend::start();
    let (access, key) = (storage.access("moved"), s.cli.dir.path().join("storage-key"));
    fs::write(&key, format!("{}\n{}\n", access.key_id, *access.secret)).unwrap();
    let extra = [
        "--originals",
        "storage",
        "--endpoint",
        &access.endpoint,
        "--bucket",
        &access.bucket,
        "--folder",
        "moved",
        "--key-file",
        key.to_str().unwrap(),
    ];

    let (target, other) = (s.copy("copy"), s.copy("other"));
    let killed = restore_tuned(&s, &restoring(&s, &target, &extra), Some("restore.original_sent@2"));
    assert_eq!(killed.code, EXIT_FAILPOINT, "{}", killed.stderr);
    assert!(!target.join("instance.json").exists());
    // What was on its way when it was killed has arrived by then.
    std::thread::sleep(Duration::from_secs(1));
    let there = originals(&storage);
    assert!(there.len() >= 2 && there.len() < count, "{there:?}");

    storage.asked();
    let again = [&extra[..], &["--take-over"]].concat();
    let restored = restore_tuned(&s, &restoring(&s, &other, &again), None).ok();
    let asked = storage.asked();
    let all = originals(&storage);
    assert_eq!(all.len(), count);
    for name in &all {
        let times = asked.iter().filter(|line| **line == format!("PUT {name}")).count();
        assert_eq!(times, usize::from(!there.contains(name)), "{name}: {asked:#?}");
    }
    let told = format!("{} were there, {} were sent", there.len(), count - there.len());
    assert!(restored.stdout.contains(&told), "{}", restored.stdout);
    whole(&s.cli, &other);
}

#[test]
fn after_a_restore_that_failed_the_old_server_takes_its_folder_back() {
    let Some(s) = set_up(Cli::with_storage()) else { return };
    s.push();
    let target = s.copy("copy");
    let extra = ["--originals", "storage", "--take-over"];
    let killed = restore_tuned(&s, &restoring(&s, &target, &extra), Some("restore.taken_over"));
    assert_eq!(killed.code, EXIT_FAILPOINT, "{}", killed.stderr);
    let env = [(ON.0, OsStr::new(ON.1))];
    let refused = s.cli.run_with(&["serve", "--port", "0"], &env);
    assert_eq!(refused.code, 2, "{}", refused.stderr);
    assert!(refused.stderr.contains("fotela originals take-over"), "{}", refused.stderr);

    s.cli.run_with(&["originals", "take-over"], &env).ok();
    let server = start(&s.cli);
    assert_eq!(server.get("/api/v1/libraries/family/timeline").status, 200);
    drop(server);
    whole(&s.cli, &s.cli.data());
}

#[test]
fn a_restore_killed_once_there_is_a_data_directory_left_one_that_takes_new_photos() {
    for extra in [&["--originals", "disk"][..], &["--originals", "storage", "--take-over"]] {
        let Some(s) = set_up(Cli::with_storage()) else { return };
        s.push();
        let target = s.copy("copy");
        let killed = restore_tuned(&s, &restoring(&s, &target, extra), Some("restore.instance_written"));
        assert_eq!(killed.code, EXIT_FAILPOINT, "{extra:?}: {}", killed.stderr);
        assert!(target.join("instance.json").exists(), "{extra:?}");
        assert!(!target.join(".restoring/originals.txt").exists(), "{extra:?}");
        let env = [
            ("FOTELA_DATA", target.as_os_str()),
            ("FOTELA_DEBUG_TUNING", OsStr::new(TUNED)),
            (ON.0, OsStr::new(ON.1)),
        ];
        let (server, _log) = Server::start_captured(&s.cli, &[], &env);
        let headers = [("fotela-name", "new.jpg"), ("content-type", "application/octet-stream")];
        let sent = server.post_bytes(UPLOADS, &crate::collect::photo("new"), &headers);
        assert_eq!(sent.status, 201, "{extra:?}: {}", String::from_utf8_lossy(&sent.body));
    }
}

#[test]
fn a_restore_into_an_empty_folder_killed_before_its_first_file_goes_on_there_with_take_over() {
    let Some(s) = set_up(Cli::on_the_disk()) else { return };
    s.push();
    let storage = Pretend::start();
    let (access, key) = (storage.access("moved"), s.cli.dir.path().join("storage-key"));
    fs::write(&key, format!("{}\n{}\n", access.key_id, *access.secret)).unwrap();
    let place = ["--originals", "storage", "--endpoint", &access.endpoint];
    let more = ["--bucket", &access.bucket, "--folder", "moved"];
    let extra = [&place[..], &more, &["--key-file", key.to_str().unwrap()]].concat();

    let (target, other) = (s.copy("copy"), s.copy("other"));
    let killed = restore_tuned(&s, &restoring(&s, &target, &extra), Some("restore.taken_over"));
    assert_eq!(killed.code, EXIT_FAILPOINT, "{}", killed.stderr);
    assert!(!target.join("instance.json").exists());
    assert_eq!(storage.names(), ["moved/owner/1"]);

    let refused = restore_tuned(&s, &restoring(&s, &other, &extra), None);
    assert_eq!(refused.code, 2, "{}", refused.stderr);
    assert!(
        refused.stderr.contains("a restore that stopped early has it"),
        "{}",
        refused.stderr
    );
    assert!(!other.exists());
    let again = [&extra[..], &["--take-over"]].concat();
    restore_tuned(&s, &restoring(&s, &other, &again), None).ok();
    assert_eq!(originals(&storage).len(), s.cli.originals().len());
    whole(&s.cli, &other);
}

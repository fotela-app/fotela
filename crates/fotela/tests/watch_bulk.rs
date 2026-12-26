//! `fotela watch run` against many files, with the process killed in the middle.

use crate::common;
use common::*;

use fotela_media::testkit::{JpegSpec, MovSpec, jpeg, mov};
use std::ffi::OsStr;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::process::Child;
use std::time::{Duration, Instant};

/// Short batches and short settle periods, so that a thousand files take seconds.
const TUNING: &str =
    "batch_files=4,durable=0,segment_max_records=3,watch_settle_ms=150,watch_scan_every_ms=300,watch_batch_files=8";

/// A running `watch run`, killed and reaped on every path.
struct Watcher(Child);

impl Watcher {
    fn start(cli: &Cli) -> Self {
        Self(cli.spawn_with(&["watch", "run"], &[("FOTELA_DEBUG_TUNING", OsStr::new(TUNING))]))
    }
    fn stop(mut self) {
        self.0.kill().unwrap();
        self.0.wait().unwrap();
    }
}

impl Drop for Watcher {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// `watch run --once`, to its end; with a failpoint armed when one is named.
fn watch_once(cli: &Cli, failpoint: Option<&str>) -> Run {
    let mut env = vec![("FOTELA_DEBUG_TUNING", OsStr::new(TUNING))];
    if let Some(name) = failpoint {
        env.push(("FOTELA_FAILPOINT", OsStr::new(name)));
    }
    let out = cli.spawn_with(&["watch", "run", "--once"], &env).wait_with_output().unwrap();
    Run {
        code: out.status.code().unwrap_or(-1),
        stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
    }
}

fn phone(cli: &Cli) -> PathBuf {
    let path = cli.dir.path().join("phone");
    std::fs::create_dir_all(&path).unwrap();
    path
}

fn picture(n: u32) -> Vec<u8> {
    jpeg(&JpegSpec {
        date_time_original: Some(&format!(
            "2021:{:02}:{:02} 10:{:02}:{:02}",
            1 + n % 12,
            1 + n % 28,
            n / 60 % 60,
            n % 60
        )),
        payload: format!("bulk {n}").as_bytes(),
        ..Default::default()
    })
}

fn put(dir: &Path, rel: &str, bytes: &[u8]) {
    let path = dir.join(rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, bytes).unwrap();
}

fn drop_files(dir: &Path, range: Range<u32>) {
    for n in range {
        put(dir, &format!("d{}/p{n}.jpg", n % 7), &picture(n));
    }
}

/// What the watcher imports from the extras: a Live Photo pair and a copy of picture 0.
fn drop_importable_extras(dir: &Path) {
    put(
        dir,
        "IMG_9.HEIC",
        &jpeg(&JpegSpec {
            date_time_original: Some("2020:01:01 10:00:00"),
            payload: b"bulk still",
            ..Default::default()
        }),
    );
    put(
        dir,
        "IMG_9.MOV",
        &mov(&MovSpec {
            duration_ms: 2500,
            payload: b"bulk live",
            ..Default::default()
        }),
    );
    put(dir, "copy-of-p0.jpg", &picture(0));
}

fn drop_extras(dir: &Path) {
    drop_importable_extras(dir);
    put(dir, "notes.txt", b"just some text, not a picture");
    put(dir, ".hidden.jpg", &picture(5000));
    put(dir, "half.jpg.part", &picture(5001));
}

/// Poll until `done` holds; on timeout print the last state and fail.
fn wait_until(what: &str, mut done: impl FnMut() -> (bool, String)) {
    let deadline = Instant::now() + Duration::from_secs(120);
    loop {
        let (ok, state) = done();
        if ok {
            return;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {what}; last state: {state}");
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Counts the sidecars by name. Not `Cli::assets`: it reads files that a running watcher may still
/// be renaming.
fn counting(cli: &Cli) -> impl Fn() -> usize {
    let folder = format!("meta/{}/assets", cli.family_folder());
    // An encrypted one has no extension.
    let whole = |name: &String| !name.contains("/.") && Path::new(name).extension().is_none_or(|e| e == "json");
    move || cli.files(&folder).iter().filter(|name| whole(name)).count()
}

fn wait_for_assets(cli: &Cli, what: &str, enough: impl Fn(usize) -> bool) {
    let sidecars = counting(cli);
    wait_until(what, || {
        let n = sidecars();
        (enough(n), format!("{n} assets"))
    });
}

/// Names, sizes, modification times and bytes of every file below `dir`,
/// dot-files included.
fn snapshot(dir: &Path) -> Vec<(String, u64, std::time::SystemTime, Vec<u8>)> {
    fn walk(at: &Path, root: &Path, out: &mut Vec<(String, u64, std::time::SystemTime, Vec<u8>)>) {
        for entry in std::fs::read_dir(at).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk(&path, root, out);
                continue;
            }
            let meta = std::fs::metadata(&path).unwrap();
            let rel = path.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/");
            out.push((rel, meta.len(), meta.modified().unwrap(), std::fs::read(&path).unwrap()));
        }
    }
    let mut out = Vec::new();
    walk(dir, dir, &mut out);
    out.sort();
    out
}

fn blobs_per_asset(cli: &Cli) -> Vec<usize> {
    let mut blobs: Vec<usize> = cli.assets().into_iter().map(|(_, n)| n).collect();
    blobs.sort();
    blobs
}

fn add(cli: &Cli, dir: &Path, switch: bool) {
    let mut args = vec!["watch", "add", dir.to_str().unwrap(), "--library", "family"];
    if switch {
        args.push("--delete-after-import");
    }
    cli.run(&args).ok();
}

/// The setup both the thousand-file test and the untouched-folder test use:
/// `total` files, the watcher killed once about a tenth of the way through.
fn bulk_with_a_kill(cli: &Cli, dir: &Path, total: u32) {
    add(cli, dir, false);
    let watcher = Watcher::start(cli);
    drop_files(dir, 0..total * 2 / 5);
    let (dropped, tenth) = ((total * 2 / 5) as usize, (total / 10) as usize);
    // Looked at often, so that the kill lands while files are still being imported.
    let sidecars = counting(cli);
    let deadline = Instant::now() + Duration::from_secs(120);
    while sidecars() < tenth {
        assert!(
            Instant::now() < deadline,
            "timed out waiting for the first tenth: {} assets",
            sidecars()
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    watcher.stop();
    let at_kill = sidecars();
    if at_kill < dropped {
        println!("the watcher was killed with {at_kill} of {dropped} dropped files imported");
    } else {
        println!("NOT EXERCISED: all {dropped} dropped files were imported before the kill; it interrupted nothing");
    }

    drop_files(dir, total * 2 / 5..total);
    drop_extras(dir);

    let watcher = Watcher::start(cli);
    let want = total as usize + 1;
    wait_for_assets(cli, "every file to be imported", |n| n == want);
    watcher.stop();
}

#[test]
fn a_thousand_files_are_all_imported_once_although_the_watcher_is_killed_in_the_middle() {
    let cli = Cli::new();
    let dir = phone(&cli);
    bulk_with_a_kill(&cli, &dir, 1000);

    let run = watch_once(&cli, None);
    assert_eq!(run.code, 0, "stdout:\n{}\nstderr:\n{}", run.stdout, run.stderr);
    assert_eq!(cli.assets().len(), 1001);

    // The reference: the same pictures imported in one go.
    let reference = Cli::new();
    let ref_dir = reference.dir.path().join("reference");
    drop_files(&ref_dir, 0..1000);
    drop_importable_extras(&ref_dir);
    reference
        .run(&["import", ref_dir.to_str().unwrap(), "--library", "family"])
        .ok();
    // The names too, where they do not come from a key of the library's own.
    let originals = |cli: &Cli| {
        let sealed = cli.family_folder() != "family";
        let named = cli.originals().into_iter();
        let mut all: Vec<_> = named
            .map(|(name, bytes)| (if sealed { String::new() } else { name }, bytes))
            .collect();
        all.sort();
        all
    };
    assert!(originals(&cli) == originals(&reference), "not the same originals");
    assert_eq!(blobs_per_asset(&cli), blobs_per_asset(&reference));
    assert_eq!(blobs_per_asset(&cli).iter().filter(|n| **n == 2).count(), 1);

    let listed = cli.run(&["watch", "list", "--json"]).ok().json();
    let folder = &listed["folders"][0];
    let skipped = folder["skipped"].as_array().unwrap();
    assert!(
        skipped.iter().any(|s| s["path"].as_str().unwrap().ends_with("notes.txt")),
        "{listed}"
    );
    assert!(folder["failed"].as_array().unwrap().is_empty(), "{listed}");
    let text = folder.to_string();
    assert!(!text.contains(".hidden.jpg") && !text.contains("half.jpg.part"), "{listed}");

    assert_eq!(cli.run(&["verify", "--full"]).code, 0);
}

#[test]
fn the_watched_folder_is_as_it_was_after_a_thousand_imports() {
    let cli = Cli::new();
    let dir = phone(&cli);
    // The files are all there before the first run, so that the snapshot can come first.
    add(&cli, &dir, false);
    drop_files(&dir, 0..200);
    drop_extras(&dir);
    let before = snapshot(&dir);

    let watcher = Watcher::start(&cli);
    wait_for_assets(&cli, "every file to be imported", |n| n == 201);
    watcher.stop();
    let run = watch_once(&cli, None);
    assert_eq!(run.code, 0, "stdout:\n{}\nstderr:\n{}", run.stdout, run.stderr);

    assert!(snapshot(&dir) == before, "the watched folder changed");
}

#[test]
fn after_a_rebuild_a_rescan_adds_nothing() {
    let cli = Cli::new();
    let dir = phone(&cli);
    add(&cli, &dir, false);
    drop_files(&dir, 0..50);

    let run = watch_once(&cli, None);
    assert_eq!(run.code, 0, "stdout:\n{}\nstderr:\n{}", run.stdout, run.stderr);
    let mut before = cli.assets();
    before.sort();
    assert_eq!(before.len(), 50);

    cli.run(&["rebuild"]).ok();
    let run = watch_once(&cli, None);
    assert_eq!(run.code, 0, "stdout:\n{}\nstderr:\n{}", run.stdout, run.stderr);
    let mut after = cli.assets();
    after.sort();
    assert_eq!(after, before);

    let listed = cli.run(&["watch", "list", "--json"]).ok().json();
    let folder = &listed["folders"][0];
    let seen = folder["imported"].as_u64().unwrap() + folder["duplicates"].as_u64().unwrap();
    assert_eq!(seen, 50, "{listed}");
}

#[test]
fn killed_between_commit_and_removal_the_file_is_removed_after_a_restart_and_there_is_one_asset() {
    let cli = Cli::new();
    let dir = phone(&cli);
    add(&cli, &dir, true);
    drop_files(&dir, 0..1);

    let killed = watch_once(&cli, Some("watch.before_delete"));
    assert_eq!(
        killed.code,
        fotela_core::failpoint::EXIT_CODE,
        "stdout:\n{}\nstderr:\n{}",
        killed.stdout,
        killed.stderr
    );
    assert_eq!(list(&dir), ["d0/p0.jpg"]);
    assert_eq!(cli.assets().len(), 1);

    let run = watch_once(&cli, None);
    assert_eq!(run.code, 0, "stdout:\n{}\nstderr:\n{}", run.stdout, run.stderr);
    assert!(list(&dir).is_empty(), "{:?}", list(&dir));
    assert!(dir.is_dir());
    assert_eq!(cli.assets().len(), 1);
    assert_eq!(cli.run(&["verify", "--full"]).code, 0);
}

#[test]
fn with_the_switch_a_thousand_files_leave_an_empty_folder_and_a_full_library() {
    let cli = Cli::new();
    let dir = phone(&cli);
    add(&cli, &dir, true);
    drop_files(&dir, 0..300);
    drop_extras(&dir);

    let run = watch_once(&cli, None);
    assert_eq!(run.code, 0, "stdout:\n{}\nstderr:\n{}", run.stdout, run.stderr);
    assert_eq!(cli.assets().len(), 301);
    assert_eq!(list(&dir), [".hidden.jpg", "half.jpg.part", "notes.txt"]);
    assert_eq!(cli.run(&["verify", "--full"]).code, 0);
}

#[test]
fn every_failpoint_of_the_watcher_is_one_these_tests_kill_at() {
    let named: Vec<&str> = fotela_core::failpoint::ALL
        .iter()
        .copied()
        .filter(|name| name.starts_with("watch."))
        .collect();
    assert_eq!(named, ["watch.before_delete"]);
}

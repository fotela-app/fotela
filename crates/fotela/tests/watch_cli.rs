//! `fotela watch` as a user meets it.

use crate::common;
use common::*;

use std::ffi::OsStr;
use std::path::PathBuf;

/// Short batches and short settle periods, so that `watch run` finishes in a moment.
const TUNING: &str = "batch_files=4,durable=0,segment_max_records=3,watch_settle_ms=100,watch_scan_every_ms=200";

/// Run `watch run ...` with the quick tuning; the tests here never wait for the default settle period.
fn watch_run(cli: &Cli, args: &[&str]) -> Run {
    let out = cli
        .spawn_with(args, &[("FOTELA_DEBUG_TUNING", OsStr::new(TUNING))])
        .wait_with_output()
        .unwrap();
    Run {
        code: out.status.code().unwrap_or(-1),
        stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
    }
}

/// A folder beside the data directory that no test imports from by accident.
fn phone(cli: &Cli) -> PathBuf {
    let path = cli.dir.path().join("phone");
    std::fs::create_dir_all(&path).unwrap();
    path
}

#[test]
fn a_folder_can_be_added_listed_and_removed() {
    let cli = Cli::new();
    let dir = phone(&cli);
    let dir = dir.to_str().unwrap();

    let added = cli.run(&["watch", "add", dir, "--library", "family", "--json"]).ok().json();
    assert!(added["dir"].as_str().unwrap().ends_with("phone"), "{added}");

    let listed = cli.run(&["watch", "list", "--json"]).ok().json();
    let folders = listed["folders"].as_array().unwrap();
    assert_eq!(folders.len(), 1, "{listed}");
    assert_eq!(folders[0]["library"], "family");

    cli.run(&["watch", "remove", dir, "--json"]).ok();

    let listed = cli.run(&["watch", "list", "--json"]).ok().json();
    assert!(listed["folders"].as_array().unwrap().is_empty(), "{listed}");
}

#[test]
fn adding_the_data_directory_is_refused_with_exit_code_2() {
    let cli = Cli::new();
    let data = cli.data();
    let refused = cli.run(&["watch", "add", data.to_str().unwrap(), "--library", "family"]);
    assert_eq!(refused.code, 2, "stdout:\n{}\nstderr:\n{}", refused.stdout, refused.stderr);

    let listed = cli.run(&["watch", "list", "--json"]).ok().json();
    assert!(listed["folders"].as_array().unwrap().is_empty(), "{listed}");
}

#[test]
fn adding_for_a_library_that_does_not_exist_is_refused_with_exit_code_2() {
    let cli = Cli::new();
    let dir = phone(&cli);
    let refused = cli.run(&["watch", "add", dir.to_str().unwrap(), "--library", "nowhere"]);
    assert_eq!(refused.code, 2, "stdout:\n{}\nstderr:\n{}", refused.stdout, refused.stderr);
}

#[test]
fn removing_a_folder_that_is_not_watched_is_refused_with_exit_code_2() {
    let cli = Cli::new();
    let dir = phone(&cli);
    let refused = cli.run(&["watch", "remove", dir.to_str().unwrap()]);
    assert_eq!(refused.code, 2, "stdout:\n{}\nstderr:\n{}", refused.stdout, refused.stderr);
}

#[test]
fn watch_run_once_imports_what_is_in_the_folder_and_exits_0() {
    let cli = Cli::new();
    cli.run(&["watch", "add", cli.src().to_str().unwrap(), "--library", "family"])
        .ok();

    let run = watch_run(&cli, &["watch", "run", "--once"]);
    assert_eq!(run.code, 0, "stdout:\n{}\nstderr:\n{}", run.stdout, run.stderr);
    assert_eq!(cli.assets().len(), 12);
}

#[test]
fn watch_run_once_twice_adds_nothing() {
    let cli = Cli::new();
    cli.run(&["watch", "add", cli.src().to_str().unwrap(), "--library", "family"])
        .ok();

    let first = watch_run(&cli, &["watch", "run", "--once"]);
    assert_eq!(first.code, 0, "stdout:\n{}\nstderr:\n{}", first.stdout, first.stderr);
    let second = watch_run(&cli, &["watch", "run", "--once"]);
    assert_eq!(second.code, 0, "stdout:\n{}\nstderr:\n{}", second.stdout, second.stderr);
    assert_eq!(cli.assets().len(), 12);
}

#[test]
fn watch_run_once_with_no_folder_exits_2() {
    let cli = Cli::new();
    let run = watch_run(&cli, &["watch", "run", "--once"]);
    assert_eq!(run.code, 2, "stdout:\n{}\nstderr:\n{}", run.stdout, run.stderr);
    assert!(run.stderr.contains("no watched folders"), "{}", run.stderr);
}

#[test]
fn watch_run_with_no_folder_exits_2_rather_than_waiting() {
    let cli = Cli::new();
    let run = watch_run(&cli, &["watch", "run"]);
    assert_eq!(run.code, 2, "stdout:\n{}\nstderr:\n{}", run.stdout, run.stderr);
    assert!(run.stderr.contains("no watched folders"), "{}", run.stderr);
}

#[test]
fn watch_list_shows_a_skipped_file_with_its_reason() {
    let cli = Cli::new();
    cli.write("notes.txt", b"just some text, not a picture");
    cli.run(&["watch", "add", cli.src().to_str().unwrap(), "--library", "family"])
        .ok();

    let run = watch_run(&cli, &["watch", "run", "--once"]);
    assert_eq!(run.code, 0, "stdout:\n{}\nstderr:\n{}", run.stdout, run.stderr);

    let listed = cli.run(&["watch", "list", "--json"]).ok().json();
    let skipped = listed["folders"][0]["skipped"].as_array().unwrap();
    let note = skipped
        .iter()
        .find(|s| s["path"].as_str().unwrap().ends_with("notes.txt"))
        .unwrap_or_else(|| panic!("no skipped notes.txt in {listed}"));
    assert!(!note["reason"].as_str().unwrap().is_empty(), "{listed}");
    assert!(cli.src().join("notes.txt").exists());
}

#[test]
fn watch_run_once_exits_1_when_a_folder_is_offline() {
    let cli = Cli::new();
    let dir = phone(&cli);
    cli.run(&["watch", "add", dir.to_str().unwrap(), "--library", "family"]).ok();
    std::fs::remove_dir_all(&dir).unwrap();

    let run = watch_run(&cli, &["watch", "run", "--once"]);
    assert_eq!(run.code, 1, "stdout:\n{}\nstderr:\n{}", run.stdout, run.stderr);
    assert!(run.stdout.contains("OFFLINE"), "{}", run.stdout);
}

#[test]
fn the_delete_switch_is_recorded_and_shown() {
    let cli = Cli::new();
    let dir = phone(&cli);
    cli.run(&[
        "watch",
        "add",
        dir.to_str().unwrap(),
        "--library",
        "family",
        "--delete-after-import",
    ])
    .ok();

    let listed = cli.run(&["watch", "list", "--json"]).ok().json();
    assert_eq!(listed["folders"][0]["delete_after_import"], true, "{listed}");
}

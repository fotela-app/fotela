//! `fotela backup set --external` and what a push does with external
//! libraries, on the real binary. The tests need restic: without it they say
//! `NOT TESTED` (and fail when `FOTELA_TEST_BACKUP=works`).

use crate::common;
use common::*;
use std::fs;
use std::path::PathBuf;
use std::process::Command;

const EXIT_FAILPOINT: i32 = 86;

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

fn snapshots(cli: &Cli, tool: &std::path::Path, repo: &std::path::Path) -> Vec<Vec<String>> {
    let mut restic = Command::new(tool.join("restic"));
    restic.env_clear();
    match cli.backup_password() {
        Some(password) => restic.env("RESTIC_PASSWORD", password),
        None => restic.arg("--insecure-no-password"),
    };
    let out = restic
        .args(["--no-cache", "-r"])
        .arg(repo)
        .args(["snapshots", "--json"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let list: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    list.as_array()
        .unwrap()
        .iter()
        .map(|s| {
            s["tags"]
                .as_array()
                .map(|t| t.iter().map(|t| t.as_str().unwrap().to_owned()).collect())
                .unwrap_or_default()
        })
        .collect()
}

/// Photos in a library of their own, scanned, with a folder to back up into.
fn world() -> Option<(Cli, PathBuf, PathBuf, PathBuf)> {
    let tool = restic()?;
    let cli = Cli::new();
    cli.import().ok();
    let photos = cli.dir.path().join("photos");
    fs::create_dir(&photos).unwrap();
    fs::write(photos.join("theirs.jpg"), jpeg_bytes()).unwrap();
    cli.run(&["library", "create", "trips", "--external", photos.to_str().unwrap()])
        .ok();
    cli.run(&["scan", "--library", "trips"]).ok();
    let repo = cli.dir.path().join("repo");
    fs::create_dir(&repo).unwrap();
    Some((cli, tool, repo, photos))
}

fn jpeg_bytes() -> Vec<u8> {
    use fotela_media::testkit::{JpegSpec, jpeg};
    jpeg(&JpegSpec {
        date_time_original: Some("2021:03:04 05:06:07"),
        payload: b"theirs",
        ..Default::default()
    })
}

#[test]
fn set_with_and_without_the_option_turns_it_on_and_off_and_the_push_says_what_is_not_in_it() {
    let Some((cli, _tool, repo, photos)) = world() else { return };
    let before = folder_snapshot(&photos);

    cli.set_backup(&repo, false).ok();
    assert_eq!(cli.run(&["backup", "status", "--json"]).ok().json()["external"], false);
    let push = cli.run(&["backup", "push"]).ok();
    assert!(
        push.stdout.contains("the originals of trips are not in this backup"),
        "{}",
        push.stdout
    );

    let set = cli.set_backup(&repo, true).ok();
    assert!(set.stdout.contains("external libraries are in the backup"), "{}", set.stdout);
    assert_eq!(cli.run(&["backup", "status", "--json"]).ok().json()["external"], true);
    let push = cli.run(&["backup", "push", "--json"]).ok().json();
    assert_eq!(push["not_covered"], serde_json::json!([]));
    assert_eq!(push["external"], serde_json::json!([]));

    let set = cli.set_backup(&repo, false).ok();
    assert!(set.stdout.contains("not in the backup"), "{}", set.stdout);
    assert_eq!(cli.run(&["backup", "status", "--json"]).ok().json()["external"], false);
    let push = cli.run(&["backup", "push", "--json"]).ok().json();
    assert_eq!(push["not_covered"], serde_json::json!(["trips"]));
    assert_eq!(folder_snapshot(&photos), before);
}

#[test]
fn a_push_killed_after_an_external_part_leaves_earlier_backups_whole_and_the_next_push_succeeds() {
    let Some((cli, tool, repo, photos)) = world() else { return };
    let before = folder_snapshot(&photos);
    cli.set_backup(&repo, true).ok();
    cli.run(&["backup", "push"]).ok();
    let complete = |snaps: &[Vec<String>]| {
        snaps
            .iter()
            .filter(|t| t.iter().any(|t| t == "part=cut") && t.iter().any(|t| t == "complete"))
            .count()
    };
    assert_eq!(complete(&snapshots(&cli, &tool, &repo)), 1);

    let crashed = cli.crash("backup.external_pushed", &["backup", "push"]);
    assert_eq!(crashed.code, EXIT_FAILPOINT, "{}", crashed.stderr);
    let snaps = snapshots(&cli, &tool, &repo);
    assert_eq!(complete(&snaps), 1);
    let cuts = snaps.iter().filter(|t| t.iter().any(|t| t == "part=cut")).count();
    assert_eq!(cuts, 1, "the killed backup has no cut");

    let next = cli.run(&["backup", "push", "--json"]).ok().json();
    assert_eq!(next["complete"], true);
    assert_eq!(complete(&snapshots(&cli, &tool, &repo)), 2);
    assert_eq!(folder_snapshot(&photos), before);
}

/// Everything below `root`: name, size, modification time and content.
fn folder_snapshot(root: &std::path::Path) -> Vec<(String, u64, std::time::SystemTime, Vec<u8>)> {
    fn walk(dir: &std::path::Path, root: &std::path::Path, out: &mut Vec<(String, u64, std::time::SystemTime, Vec<u8>)>) {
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

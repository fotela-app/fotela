//! A backup made by the real server: requests and writes go on, emptying the
//! trash waits, a failure stops nothing, and restic does not outlive it. The
//! tests that make a backup need restic; without it they say `NOT TESTED` (and
//! fail when `FOTELA_TEST_BACKUP=works`).

use crate::common;

use common::*;
use fotela_media::testkit::{JpegSpec, jpeg};
use serde_json::Value;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const OPS: &str = "/api/v1/libraries/family/ops";

fn restic() -> Option<PathBuf> {
    let dir = std::env::var_os("FOTELA_BACKUP_TOOL_DIR").map(PathBuf::from);
    let found = dir
        .map(|d| d.join(format!("restic{}", std::env::consts::EXE_SUFFIX)))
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

/// A data directory with photos that has a backup folder set.
fn world() -> Option<Cli> {
    restic()?;
    let cli = Cli::new();
    cli.import().ok();
    let repo = cli.dir.path().join("backup");
    std::fs::create_dir(&repo).unwrap();
    cli.run(&["backup", "set", repo.to_str().unwrap()]).ok();
    Some(cli)
}

/// `n` more assets of about a megabyte that does not compress.
fn add_big(cli: &Cli, n: u32) {
    let mut x = 88172645463325252u64;
    for i in 0..n {
        let noise: Vec<u8> = (0..1_000_000)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                (x >> 32) as u8
            })
            .collect();
        let mut bytes = jpeg(&JpegSpec {
            date_time_original: Some("2021:01:02 03:04:05"),
            payload: format!("big {i}").as_bytes(),
            ..Default::default()
        });
        bytes.extend_from_slice(&noise);
        cli.write(&format!("big/{i}.jpg"), &bytes);
    }
    cli.import().ok();
}

/// How many sidecars there are, by name. Not `Cli::assets`, which reads each
/// one it listed: the server may purge or rename one in between.
fn sidecars(cli: &Cli) -> usize {
    cli.files("meta/family/assets")
        .iter()
        .filter(|name| name.ends_with(".json"))
        .count()
}

fn status(server: &Server) -> Value {
    let reply = server.request("/api/backup", &[]);
    assert_eq!(reply.status, 200, "{}", String::from_utf8_lossy(&reply.body));
    no_nulls(&reply.json());
    reply.json()
}

fn no_nulls(value: &Value) {
    match value {
        Value::Null => panic!("a null in the answer"),
        Value::Array(items) => items.iter().for_each(no_nulls),
        Value::Object(map) => map.values().for_each(no_nulls),
        _ => {}
    }
}

fn start(server: &Server) {
    let reply = server.post("/api/backup/start", "{}", &[]);
    assert_eq!(reply.status, 202, "{}", String::from_utf8_lossy(&reply.body));
}

#[track_caller]
fn until(what: &str, mut done: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(120);
    while !done() {
        assert!(Instant::now() < end, "{what}");
        std::thread::sleep(Duration::from_millis(25));
    }
}

fn finished(server: &Server) -> Value {
    until("the backup did not end", || status(server).get("running").is_none());
    status(server)
}

fn verify_restored(cli: &Cli) {
    let repo = cli.dir.path().join("backup");
    let copy = cli.dir.path().join("copy");
    let run = cli.run(&[
        "backup",
        "restore",
        "--from",
        repo.to_str().unwrap(),
        copy.to_str().unwrap(),
        "--full",
        "--json",
    ]);
    assert_eq!(run.code, 0, "{}\n{}", run.stdout, run.stderr);
}

fn favourite(server: &Server, asset: &str, n: u32) -> Reply {
    let body = format!(
        "{{\"op_id\":\"01JDXM00000000000000{n:06}\",\"op\":\"favorite.set\",\"args\":{{\"assets\":[\"{asset}\"],\"value\":true}}}}"
    );
    server.post(OPS, &body, &[])
}

#[test]
fn while_a_backup_runs_writes_and_reads_are_answered_and_imports_go_on_and_the_copy_is_whole() {
    let Some(cli) = world() else { return };
    add_big(&cli, 150);
    // What is watched is imported while the backup runs.
    let watched = cli.dir.path().join("watched");
    std::fs::create_dir(&watched).unwrap();
    cli.run(&["watch", "add", watched.to_str().unwrap(), "--library", "family"])
        .ok();
    let tuning = OsStr::new("batch_files=4,durable=0,watch_settle_ms=100,watch_scan_every_ms=200,segment_max_records=3");
    let (server, _) = Server::start_plain(&cli, &[("FOTELA_DEBUG_TUNING", tuning)]);
    let asset = cli.assets()[0].0.clone();
    let before = sidecars(&cli);
    start(&server);
    let (mut seen, mut slowest) = (0, Duration::ZERO);
    for n in 0.. {
        let late = jpeg(&JpegSpec {
            date_time_original: Some("2022:01:02 03:04:05"),
            payload: format!("late {n}").as_bytes(),
            ..Default::default()
        });
        std::fs::write(watched.join(format!("late{n}.jpg")), late).unwrap();
        let begun = Instant::now();
        let reply = favourite(&server, &asset, n);
        slowest = slowest.max(begun.elapsed());
        assert_eq!(reply.status, 200, "{}", String::from_utf8_lossy(&reply.body));
        assert_eq!(server.request("/api/v1/libraries/family/timeline?limit=5", &[]).status, 200);
        if status(&server).get("running").is_none() {
            break;
        }
        seen += 1;
    }
    assert!(seen > 0, "the backup was over before anything could happen during it");
    eprintln!("{seen} rounds during the backup; the slowest write took {slowest:?}");
    assert!(slowest < Duration::from_secs(5), "{slowest:?}");
    let last = finished(&server);
    assert_eq!(last["last"]["complete"], true, "{last:#}");
    assert_eq!(last["last"]["problem_count"], 0);
    assert!(last.get("failed").is_none());
    until("nothing was imported", || sidecars(&cli) > before);
    drop(server);
    verify_restored(&cli);
}

#[test]
fn the_trash_is_not_emptied_before_a_running_backup_has_ended_and_is_afterwards() {
    let Some(cli) = world() else { return };
    add_big(&cli, 150);
    let ids: Vec<String> = cli.assets().into_iter().map(|(id, _)| id).collect();
    let tuning = "durable=0,trash_empty_first_ms=1500,trash_empty_every_ms=200,trash_retention_s=0";
    let (server, captured) = Server::start_captured(&cli, &["--empty-trash"], &[("FOTELA_DEBUG_TUNING", OsStr::new(tuning))]);
    start(&server);
    let body = format!(
        "{{\"op_id\":\"01JDXM00000000000000000001\",\"op\":\"asset.trash\",\"args\":{{\"assets\":[\"{}\"]}}}}",
        ids[0]
    );
    assert_eq!(server.post(OPS, &body, &[]).status, 200);
    until("the backup did not end", || {
        let running = status(&server).get("running").is_some();
        // Asked after: while it was running just before, nothing can have been purged.
        let left = sidecars(&cli);
        let still = status(&server).get("running").is_some();
        assert!(!(running && still) || left == ids.len(), "purged during the backup");
        !running
    });
    until("the trash was not emptied afterwards", || sidecars(&cli) == ids.len() - 1);
    until("the emptying was not reported", || {
        captured.has_said("files could not be removed")
    });
    assert_eq!(status(&server)["last"]["complete"], true);
    drop(server);
    verify_restored(&cli);
}

#[test]
fn a_second_start_is_refused_while_one_runs_and_so_is_one_with_no_folder_set() {
    let Some(cli) = world() else { return };
    add_big(&cli, 60);
    let server = Server::start(&cli);
    start(&server);
    assert_eq!(server.post("/api/backup/start", "{}", &[]).status, 409);
    finished(&server);
    drop(server);
    cli.run(&["backup", "unset"]).ok();
    let server = Server::start(&cli);
    let now = status(&server);
    assert!(now.get("dir").is_none() && now.get("last").is_none(), "{now:#}");
    assert_eq!(server.post("/api/backup/start", "{}", &[]).status, 409);
}

#[test]
fn a_backup_that_fails_is_shown_until_one_is_made_and_the_server_goes_on_writing() {
    let Some(cli) = world() else { return };
    let repo = cli.dir.path().join("backup");
    let away = cli.dir.path().join("away");
    let server = Server::start(&cli);
    // The server looks into the folder as it starts, and Windows moves no folder with a file open in it.
    let moved = |from: &Path, to: &Path| {
        until("the folder could not be moved", || std::fs::rename(from, to).is_ok());
    };
    moved(&repo, &away);
    std::fs::create_dir(&repo).unwrap();
    start(&server);
    let now = finished(&server);
    let said = now["failed"]["message"].as_str().unwrap();
    assert!(said.contains("backup"), "{said}");
    assert_eq!(std::fs::read_dir(&repo).unwrap().count(), 0);
    let asset = cli.assets()[0].0.clone();
    assert_eq!(favourite(&server, &asset, 1).status, 200);
    std::fs::remove_dir(&repo).unwrap();
    moved(&away, &repo);
    start(&server);
    let now = finished(&server);
    assert!(now.get("failed").is_none(), "{now:#}");
    assert_eq!(now["last"]["complete"], true);
}

#[test]
fn an_incomplete_backup_names_its_problems_and_after_a_restart_only_that_it_was_incomplete() {
    let Some(cli) = world() else { return };
    let original = cli
        .files("originals/family")
        .into_iter()
        .find(|f| !f.starts_with('.'))
        .unwrap();
    std::fs::remove_file(cli.data().join("originals/family").join(original)).unwrap();
    let server = Server::start(&cli);
    start(&server);
    let now = finished(&server);
    assert_eq!(now["last"]["complete"], false);
    assert_eq!(now["last"]["problem_count"], 1);
    assert_eq!(now["last"]["problems"][0]["wrong"], "missing");
    assert_eq!(now["last"]["problems"][0]["library"], "family");
    let id = now["last"]["backup_id"].clone();
    drop(server);
    let server = Server::start(&cli);
    until("the last backup was not found", || status(&server).get("last").is_some());
    let now = status(&server);
    assert_eq!(now["last"]["backup_id"], id);
    assert_eq!(now["last"]["complete"], false);
    assert!(now["last"].get("problems").is_none());
    assert!(now["last"]["time"].as_str().unwrap().ends_with('Z'), "{now:#}");
}

#[test]
fn a_build_without_restic_says_so_and_starts_nothing() {
    let cli = Cli::new();
    let empty = cli.dir.path().join("no-tool");
    std::fs::create_dir(&empty).unwrap();
    let (server, lines) = Server::start_plain(&cli, &[("FOTELA_BACKUP_TOOL_DIR", empty.as_os_str())]);
    assert!(
        lines.contains(&"Backups cannot be made: this build came without restic".to_owned()),
        "{lines:?}"
    );
    let now = status(&server);
    assert_eq!(
        (&now["supported"], &now["settable"]),
        (&Value::from(false), &Value::from(false))
    );
    assert_eq!(server.post("/api/backup/start", "{}", &[]).status, 503);
}

#[test]
fn a_backup_document_that_cannot_be_read_does_not_stop_the_server_and_is_said() {
    let cli = Cli::new();
    std::fs::write(cli.data().join("backup.json"), b"{ not json").unwrap();
    let server = Server::start(&cli);
    let now = status(&server);
    assert!(now["failed"]["message"].as_str().unwrap().contains("backup.json"), "{now:#}");
    assert_eq!(server.request("/api/v1/libraries", &[]).status, 200);
}

/// The processes that run this restic, by `ps`.
#[cfg(unix)]
fn resticers(marker: &str) -> Vec<u32> {
    let out = std::process::Command::new("ps")
        .args(["-axo", "pid=,command="])
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter(|l| l.contains("restic") && l.contains(marker))
        .filter_map(|l| l.trim().split(' ').next()?.parse().ok())
        .collect()
}

#[cfg(unix)]
#[test]
fn restic_does_not_outlive_a_server_that_is_killed_and_the_next_backup_works() {
    let Some(cli) = world() else { return };
    add_big(&cli, 250);
    let marker = cli.dir.path().join("backup").to_str().unwrap().to_owned();
    let server = Server::start(&cli);
    start(&server);
    until("restic was not seen", || {
        resticers(&marker).len() == 1 && status(&server)["running"]["bytes_done"].as_u64().unwrap_or(0) > 0
            || status(&server).get("running").is_none()
    });
    assert!(
        status(&server).get("running").is_some(),
        "the backup was over too soon to test this"
    );
    drop(server); // SIGKILL
    until("restic outlived the server", || resticers(&marker).is_empty());
    let server = Server::start(&cli);
    start(&server);
    assert_eq!(finished(&server)["last"]["complete"], true);
}

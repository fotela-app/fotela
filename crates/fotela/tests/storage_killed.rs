//! A server killed at each moment an original can be at on its way to the storage and out of it.
//! While it is received nothing of it has to do with the storage: `crash.rs`.
#![cfg(not(windows))]

use crate::collect::photo;
use crate::common::*;
use crate::storage_behind::{TUNED, UPLOADS, moved, start, wait_for};
use fotela_store::s3::pretend::{Pretend, Trouble};
use std::ffi::OsStr;
use std::time::Duration;

const EXIT_FAILPOINT: i32 = 86;

/// A server that is killed at `point`, and a photo sent to it. Its answer may be lost.
fn killed_at(cli: &Cli, point: &str) {
    let env = [
        ("FOTELA_DEBUG_TUNING", OsStr::new(TUNED)),
        ("FOTELA_DEBUG_ORIGINALS", OsStr::new("on")),
        ("FOTELA_FAILPOINT", OsStr::new(point)),
    ];
    let (mut server, _) = Server::start_plain(cli, &env);
    let sent = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| send(&server)));
    drop(sent);
    assert_eq!(server.child.wait().unwrap().code(), Some(EXIT_FAILPOINT), "{point}");
}

fn send(server: &Server) -> u16 {
    let headers = [("fotela-name", "one.jpg"), ("content-type", "application/octet-stream")];
    server.post_bytes(UPLOADS, &photo("one"), &headers).status
}

fn here(cli: &Cli) -> usize {
    cli.original_paths().iter().filter(|path| path.exists()).count()
}

fn storage(cli: &Cli) -> &Pretend {
    cli.storage.as_ref().unwrap()
}

/// The next start finishes it: one photo, which opens, in the storage alone.
fn heals(cli: &Cli, point: &str) {
    let server = start(cli);
    let id = item_named(&server, "one.jpg")["id"].as_str().unwrap().to_owned();
    assert!(
        server.get(&format!("/o/{id}")).body == photo("one"),
        "{point}: before it moved"
    );
    moved(cli, 1);
    assert!(
        server.get(&format!("/o/{id}")).body == photo("one"),
        "{point}: from the storage"
    );
    drop(server);
    verified(cli, point);
}

fn verified(cli: &Cli, point: &str) {
    let on = [("FOTELA_DEBUG_ORIGINALS", OsStr::new("on"))];
    let report = cli.run_with(&["verify", "--full"], &on);
    assert_eq!(report.code, 0, "{point}: {}{}", report.stdout, report.stderr);
    assert!(report.stdout.contains(" 0 warnings"), "{point}: {}", report.stdout);
}

#[test]
fn a_photo_whose_server_was_killed_on_its_way_to_the_storage_is_there_after_the_next_start() {
    for (point, is_there) in [("import.committed_one", 0), ("import.sidecar_one", 0), ("mover.sent", 1)] {
        let cli = Cli::with_storage();
        killed_at(&cli, point);
        assert_eq!((here(&cli), storage(&cli).originals().len()), (1, is_there), "{point}");
        storage(&cli).asked();
        heals(&cli, point);
        let puts = storage(&cli)
            .asked()
            .iter()
            .filter(|request| request.starts_with("PUT"))
            .count();
        assert_eq!(puts, 1 - is_there, "{point}: sent once in all");
    }
}

#[test]
fn a_photo_whose_server_was_killed_while_it_was_sent_moves_whether_it_arrived_or_not() {
    let half = Trouble {
        stalled_writes: true,
        ..Default::default()
    };
    let unanswered = Trouble {
        slow_answers: Some(Duration::from_secs(60)),
        ..Default::default()
    };
    for (trouble, arrives) in [(half, 0), (unanswered, 1)] {
        let cli = Cli::with_storage();
        let server = start(&cli);
        storage(&cli).trouble(trouble);
        storage(&cli).asked();
        assert_eq!(send(&server), 201);
        wait_for("the photo to be on its way", || {
            let is_sent = storage(&cli).asked().iter().any(|request| request.starts_with("PUT"));
            is_sent || storage(&cli).originals().len() == 1
        });
        wait_for("it to arrive or not", || storage(&cli).originals().len() == arrives);
        drop(server);
        assert_eq!(here(&cli), 1);
        storage(&cli).trouble(Trouble::default());
        heals(&cli, "while it was sent");
    }
}

#[test]
fn a_photo_whose_server_was_killed_while_the_trash_was_emptied_leaves_both_places() {
    let empty = ["trash", "empty", "--library", "family", "--older-than", "0d", "--apply"];
    for point in [
        "op.appended",
        "purge.blob_deleted",
        "purge.sidecar_deleted",
        "trash.batch_done",
    ] {
        let cli = Cli::with_storage();
        let server = start(&cli);
        assert_eq!(send(&server), 201);
        moved(&cli, 1);
        let id = item_named(&server, "one.jpg")["id"].as_str().unwrap().to_owned();
        drop(server);
        let on = ("FOTELA_DEBUG_ORIGINALS", OsStr::new("on"));
        cli.run_with(&["trash", "add", &id, "--library", "family"], &[on]).ok();
        let killed = cli.run_with(&empty, &[on, ("FOTELA_FAILPOINT", OsStr::new(point))]);
        assert_eq!(killed.code, EXIT_FAILPOINT, "{point}: {}", killed.stderr);
        assert_eq!(storage(&cli).originals().len(), 1, "{point}: a command deletes nothing there");

        let server = start(&cli);
        wait_for("the storage to be empty", || storage(&cli).originals().is_empty());
        drop(server);
        assert_eq!(here(&cli), 0, "{point}");
        verified(&cli, point);
    }
}

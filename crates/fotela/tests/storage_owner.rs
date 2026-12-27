//! Two data directories that know the same storage: only one of them deletes there.
#![cfg(not(windows))]

use crate::common::*;
use crate::storage_behind::{UPLOADS, moved, start, wait_for};
use fotela_store::s3::pretend::Trouble;
use std::ffi::OsStr;
use std::path::Path;

const ON: (&str, &str) = ("FOTELA_DEBUG_ORIGINALS", "on");

fn copy_folder(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let there = to.join(entry.file_name());
        match entry.file_type().unwrap().is_dir() {
            true => copy_folder(&entry.path(), &there),
            false => drop(std::fs::copy(entry.path(), there).unwrap()),
        }
    }
}

/// Another data directory with all of `cli`'s but `.fotela-lock/`.
fn copied(cli: &Cli) -> Cli {
    let copy = Cli::with(true);
    std::fs::remove_dir_all(copy.data()).unwrap();
    copy_folder(&cli.data(), &copy.data());
    std::fs::remove_dir_all(copy.data().join(".fotela-lock")).unwrap();
    copy
}

fn on(cli: &Cli, args: &[&str]) -> Run {
    cli.run_with(args, &[(ON.0, OsStr::new(ON.1))])
}

fn send(server: &Server, name: &str) {
    let headers = [("fotela-name", name), ("content-type", "application/octet-stream")];
    let sent = server.post_bytes(UPLOADS, &crate::collect::photo(name), &headers);
    assert_eq!(sent.status, 201);
}

#[test]
fn a_copy_deletes_nothing_in_the_storage_until_it_took_the_folder_over_and_then_the_first_stops() {
    let cli = Cli::with_storage();
    let storage = cli.storage.as_ref().unwrap();
    let mut first = start(&cli);
    send(&first, "one.jpg");
    send(&first, "two.jpg");
    moved(&cli, 2);
    let id = item_named(&first, "one.jpg")["id"].as_str().unwrap().to_owned();

    let copy = copied(&cli);
    on(&copy, &["trash", "add", &id, "--library", "family"]).ok();
    on(
        &copy,
        &["trash", "empty", "--library", "family", "--older-than", "0d", "--apply"],
    )
    .ok();
    let refused = on(&copy, &["serve", "--port", "0"]);
    assert_eq!(refused.code, 2, "{}", refused.stderr);
    assert!(refused.stderr.contains("fotela originals take-over"), "{}", refused.stderr);
    assert_eq!(storage.originals().len(), 2);
    assert_eq!(first.get(&format!("/o/{id}")).status, 200);

    let taken = on(&copy, &["--json", "originals", "take-over"]).ok();
    assert_eq!(taken.json()["from_another"], true);
    let ended = first.child.wait().unwrap();
    assert_eq!(ended.code(), Some(1));
    let second = start(&copy);
    wait_for("what the copy purged to go", || storage.originals().len() == 1);
    assert_eq!(second.get(&format!("/o/{id}")).status, 404);
    let two = item_named(&second, "two.jpg")["id"].as_str().unwrap().to_owned();
    assert_eq!(second.get(&format!("/o/{two}")).body, crate::collect::photo("two.jpg"));
    let refused = on(&cli, &["serve", "--port", "0"]);
    assert_eq!(refused.code, 2, "the first one does not come back: {}", refused.stderr);
}

#[test]
fn a_copy_that_cannot_ask_whose_the_folder_is_serves_and_touches_nothing_there_and_ends_once_it_can() {
    let cli = Cli::with_storage();
    let storage = cli.storage.as_ref().unwrap();
    let first = start(&cli);
    send(&first, "one.jpg");
    moved(&cli, 1);
    let id = item_named(&first, "one.jpg")["id"].as_str().unwrap().to_owned();
    drop(first);
    let there = storage.names();

    let copy = copied(&cli);
    on(&copy, &["trash", "add", &id, "--library", "family"]).ok();
    let empty = ["trash", "empty", "--library", "family", "--older-than", "0d", "--apply"];
    on(&copy, &empty).ok();
    storage.asked();
    storage.trouble(Trouble {
        away: true,
        ..Default::default()
    });
    let mut server = start(&copy);
    send(&server, "two.jpg");
    let shown = || server.get("/api/admin/server").json()["originals"].clone();
    wait_for("the page to say that the storage is away", || shown()["away"] == true);
    assert_eq!((&shown()["waiting"], &shown()["to_delete"]), (&1.into(), &1.into()));

    storage.trouble(Trouble::default());
    let ended = server.child.wait().unwrap();
    assert_eq!(ended.code(), Some(1), "it learns that the folder is another's");
    assert_eq!(storage.names(), there);
    let asked = storage.asked();
    let changes = asked.iter().filter(|line| !line.starts_with("GET ")).collect::<Vec<_>>();
    assert_eq!(changes, Vec::<&String>::new());
}

#[test]
fn photos_on_the_disk_are_not_moved_to_a_storage_because_a_setting_was_added() {
    let mut cli = Cli::on_the_disk();
    on(&cli, &["import", cli.src().to_str().unwrap(), "--library", "family"]).ok();
    let config = cli.data().join("config.toml");
    let before = std::fs::read_to_string(&config).unwrap();
    let was = std::fs::read(cli.data().join("instance.json")).unwrap();
    cli.store_originals();
    for args in [&["verify"][..], &["repair"], &["serve", "--port", "0"]] {
        let refused = on(&cli, args);
        assert_eq!(refused.code, 2, "{args:?}: {}", refused.stderr);
        assert!(refused.stderr.contains("has its photos on the disk"), "{}", refused.stderr);
    }
    assert_eq!(std::fs::read(cli.data().join("instance.json")).unwrap(), was);
    assert_eq!(cli.storage.as_ref().unwrap().asked(), Vec::<String>::new());
    std::fs::write(&config, before).unwrap();
    on(&cli, &["verify", "--full"]).ok();
}

#[test]
fn a_data_directory_whose_originals_are_in_a_storage_does_not_open_without_its_setting() {
    let cli = Cli::with_storage();
    drop(start(&cli));
    let config = cli.data().join("config.toml");
    let before = std::fs::read_to_string(&config).unwrap();
    let without = &before[..before.find("[originals]").unwrap()];
    std::fs::write(&config, without).unwrap();
    for args in [&["verify"][..], &["repair"], &["serve", "--port", "0"]] {
        let refused = on(&cli, args);
        assert_eq!(refused.code, 2, "{args:?}: {}", refused.stderr);
        assert!(refused.stderr.contains("[originals] is missing"), "{}", refused.stderr);
    }
    std::fs::write(&config, before).unwrap();
    on(&cli, &["verify"]).ok();
}

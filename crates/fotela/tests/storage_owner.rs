//! Two data directories that know the same storage: only one of them deletes there.

use crate::common::*;
use crate::storage_behind::{TUNED, UPLOADS, moved, start, wait_for};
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

/// Another data directory with what a backup of `cli`'s has in it.
fn restored(cli: &Cli) -> Cli {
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
fn a_restored_copy_deletes_nothing_in_the_storage_until_it_took_the_folder_over_and_then_the_first_stops() {
    let cli = Cli::with_storage();
    let storage = cli.storage.as_ref().unwrap();
    let mut first = start(&cli);
    send(&first, "one.jpg");
    send(&first, "two.jpg");
    moved(&cli, 2);
    let id = item_named(&first, "one.jpg")["id"].as_str().unwrap().to_owned();

    let copy = restored(&cli);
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
fn a_server_that_cannot_ask_whose_the_folder_is_serves_and_sends_nothing_until_it_can() {
    let cli = Cli::with_storage();
    let storage = cli.storage.as_ref().unwrap();
    drop(start(&cli));
    let copy = restored(&cli);
    storage.trouble(Trouble {
        away: true,
        ..Default::default()
    });
    let env = [("FOTELA_DEBUG_TUNING", OsStr::new(TUNED)), (ON.0, OsStr::new(ON.1))];
    let (mut server, _) = Server::start_plain(&copy, &env);
    send(&server, "one.jpg");
    storage.trouble(Trouble::default());
    assert_eq!(
        server.child.wait().unwrap().code(),
        Some(1),
        "it learns that the folder is another's"
    );
    assert_eq!(storage.originals(), Vec::<String>::new());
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

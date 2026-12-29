//! `fotela migrate --from`: the real binary on a made-up Takeout.

use crate::common;
use common::*;
use fotela_media::testkit::{JpegSpec, jpeg};
use std::path::{Path, PathBuf};

const YEAR: &str = "Takeout/Google Photos/Photos from 2019";
const SUMMER: &str = "Takeout/Google Photos/Summer";

fn picture(payload: &str) -> Vec<u8> {
    jpeg(&JpegSpec {
        date_time_original: None,
        payload: payload.as_bytes(),
        ..Default::default()
    })
}

fn put(root: &Path, rel: &str, bytes: &[u8]) {
    let path = root.join(rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, bytes).unwrap();
}

/// A photo and its JSON as Google writes it, taken 2019-07-04 12:00 UTC.
fn photo(root: &Path, dir: &str, name: &str, payload: &str) {
    put(root, &format!("{dir}/{name}"), &picture(payload));
    let said = format!(
        r#"{{"title":"{name}","description":"at the lake","favorited":true,"photoTakenTime":{{"timestamp":"1562241600"}},"creationTime":{{"timestamp":"1600000000"}}}}"#
    );
    put(root, &format!("{dir}/{name}.json"), said.as_bytes());
}

/// A Takeout beside the data directory: one photo in a year folder and in the album "Summer",
/// and an edited copy of it.
fn takeout(cli: &Cli) -> PathBuf {
    let root = cli.dir.path().join("takeout");
    photo(&root, YEAR, "a.jpg", "the lake");
    put(&root, &format!("{YEAR}/a-edited.jpg"), &picture("the lake, brighter"));
    photo(&root, SUMMER, "a.jpg", "the lake");
    put(
        &root,
        &format!("{SUMMER}/metadata.json"),
        br#"{"title":"Summer","description":""}"#,
    );
    root
}

fn migrate(cli: &Cli, folder: &Path, more: &[&str]) -> Run {
    let mut args = vec![
        "migrate",
        "--from",
        "takeout",
        folder.to_str().unwrap(),
        "--library",
        "family",
    ];
    args.extend(more);
    cli.run(&args)
}

fn dump(cli: &Cli) -> String {
    cli.run(&["debug", "dump"]).ok().stdout
}

/// The files under `dir`, however deep.
fn files(dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(dir).into_iter().flatten() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            found.extend(files(&path));
        } else {
            found.push(path);
        }
    }
    found
}

#[test]
fn a_check_writes_nothing_and_apply_brings_what_it_said_once() {
    let cli = Cli::new();
    let export = takeout(&cli);
    let before = dump(&cli);

    let check = migrate(&cli, &export, &["--json"]).ok().json();
    assert_eq!(check["applied"], false);
    assert_eq!(check["files"]["total"], 3);
    assert_eq!(check["files"]["new"], 1);
    assert_eq!(check["files"]["another_copy"], 1);
    assert_eq!(check["albums"]["new"], serde_json::json!(["Summer"]));
    assert_eq!(dump(&cli), before);
    assert_eq!(files(&cli.data().join("originals")), Vec::<PathBuf>::new());

    let said = migrate(&cli, &export, &[]).ok().stdout;
    assert!(said.starts_with("3 files in the export: 1 to import ("), "{said}");
    assert!(
        said.contains("\n  1 with the same content as another file of the export\n"),
        "{said}"
    );
    assert!(
        said.contains("\n  1 left out: an edited copy; the original comes along\n"),
        "{said}"
    );
    assert!(said.contains("\nalbums: 1 new\n    Summer\n"), "{said}");
    assert!(said.contains("\ndates: 1 to record\n"), "{said}");
    assert!(
        said.ends_with("\nonly a check, by names, sizes and dates: nothing was written; run it again with --apply to import\n"),
        "{said}"
    );
    assert_eq!(dump(&cli), before);

    let applied = migrate(&cli, &export, &["--apply"]).ok().stdout;
    assert!(applied.starts_with("3 files in the export: 1 imported ("), "{applied}");
    assert!(applied.contains("\nphotos in albums: 1 recorded\n"), "{applied}");
    assert!(applied.contains("\n  2019-07  1 tagged, no suggestion\n"), "{applied}");
    assert!(!applied.contains("only a check"), "{applied}");
    assert_eq!(files(&cli.data().join("originals")).len(), 1);
    let brought = dump(&cli);
    assert!(brought.contains("Summer") && brought.contains("at the lake"), "{brought}");

    let again = migrate(&cli, &export, &["--apply", "--json"]).ok().json();
    assert_eq!(again["files"]["new"], 0);
    assert_eq!(again["albums"]["new"], serde_json::json!([]));
    assert_eq!(again["decided"]["captured"]["recorded"], 0);
    assert_eq!(dump(&cli), brought);
}

#[test]
fn a_folder_given_relative_to_the_current_one_is_read() {
    let cli = Cli::new();
    takeout(&cli);
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_fotela"))
        .args(["migrate", "--from", "takeout", "takeout", "--library", "family", "--json"])
        .env("FOTELA_DATA", cli.data())
        .current_dir(cli.dir.path())
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report["files"]["total"], 3);
}

#[test]
fn a_folder_of_photos_that_is_no_takeout_is_refused_and_told_where_it_belongs() {
    let cli = Cli::new();
    let before = dump(&cli);
    for more in [&[][..], &["--apply"], &["--apply", "--json"]] {
        let run = migrate(&cli, &cli.src(), more);
        assert_eq!(run.code, 2, "stdout:\n{}\nstderr:\n{}", run.stdout, run.stderr);
        assert!(run.stderr.contains("watched folder"), "{}", run.stderr);
        assert!(run.stderr.contains("external library"), "{}", run.stderr);
        assert_eq!(run.stdout, "");
    }
    assert_eq!(dump(&cli), before);
    assert_eq!(files(&cli.data().join("originals")), Vec::<PathBuf>::new());
}

#[test]
fn an_unknown_service_is_refused_and_those_there_are_are_named() {
    let cli = Cli::new();
    let export = takeout(&cli);
    let run = cli.run(&[
        "migrate",
        "--from",
        "elsewhere",
        export.to_str().unwrap(),
        "--library",
        "family",
    ]);
    assert_eq!(run.code, 2, "stdout:\n{}\nstderr:\n{}", run.stdout, run.stderr);
    assert!(run.stderr.contains("takeout (Google Photos)"), "{}", run.stderr);
}

#[test]
fn a_folder_inside_the_data_directory_is_refused() {
    let cli = Cli::new();
    let run = migrate(&cli, &cli.data().join("originals"), &["--apply"]);
    assert_eq!(run.code, 2, "stdout:\n{}\nstderr:\n{}", run.stdout, run.stderr);
    assert!(run.stderr.contains("the data directory"), "{}", run.stderr);
}

#[test]
fn a_file_that_is_no_photo_is_named_and_is_no_failure() {
    let cli = Cli::new();
    let export = takeout(&cli);
    put(&export, &format!("{YEAR}/notes.txt"), b"not a picture");
    let said = migrate(&cli, &export, &["--apply"]).ok().stdout;
    assert!(said.contains(&format!("\nnot imported {YEAR}/notes.txt: ")), "{said}");
}

#[test]
fn with_json_only_the_report_is_printed() {
    let cli = Cli::new();
    let export = takeout(&cli);
    for more in [&["--json"][..], &["--apply", "--json"]] {
        let run = migrate(&cli, &export, more).ok();
        assert_eq!(run.stderr, "");
        assert_eq!(run.json()["files"]["total"], 3);
    }
}

#[test]
fn an_import_killed_at_any_point_and_run_again_ends_as_if_it_had_not_been_killed() {
    let points = [
        "import.committed_one@2",
        "import.sidecar_one@2",
        "import.sidecars@1",
        "op.appended@1",
    ];
    for point in points {
        let cli = Cli::new();
        let export = takeout(&cli);
        for n in 0..5 {
            photo(&export, SUMMER, &format!("n{n}.jpg"), &format!("another {n}"));
        }
        let folder = export.to_str().unwrap();
        let args = ["migrate", "--from", "takeout", folder, "--library", "family", "--apply"];
        assert_eq!(cli.crash(point, &args).code, 86, "{point}");

        cli.run(&args).ok();
        let said = dump(&cli);
        assert_eq!(cli.assets().len(), 6, "{point}");
        assert_eq!(said.matches("at the lake").count() % 6, 0, "{point}: {said}");
        assert!(said.contains("Summer"), "{point}");
        let again = migrate(&cli, &export, &["--apply", "--json"]).ok().json();
        // One of the six is in the export twice.
        assert_eq!(again["files"]["already_there"], 7, "{point}");
        for kind in ["captured", "description", "favorite", "in_albums"] {
            let counts = &again["decided"][kind];
            assert_eq!(
                (&counts["recorded"], &counts["already_had"]),
                (&0.into(), &6.into()),
                "{point} {kind}"
            );
        }
        assert_eq!(dump(&cli), said, "{point}");
        cli.run(&["verify", "--full"]).ok();
        assert!(cli.files("originals/family/.staging").is_empty(), "{point}");
    }
}

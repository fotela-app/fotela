//! `fotela library create --external` and `fotela scan`, through the real binary.

use crate::common;

use common::Cli;
use std::path::Path;

/// Every file and folder below `root` with its size and modification time.
fn snapshot(root: &Path) -> Vec<(String, u64, std::time::SystemTime)> {
    fn walk(dir: &Path, root: &Path, out: &mut Vec<(String, u64, std::time::SystemTime)>) {
        for entry in std::fs::read_dir(dir).unwrap().flatten() {
            let path = entry.path();
            let meta = std::fs::metadata(&path).unwrap();
            let rel = path.strip_prefix(root).unwrap().to_string_lossy().into_owned();
            out.push((rel, meta.len(), meta.modified().unwrap()));
            if meta.is_dir() {
                walk(&path, root, out);
            }
        }
    }
    let mut out = Vec::new();
    walk(root, root, &mut out);
    out.sort();
    out
}

/// A data directory with the external library `trips` on `cli.src()`.
fn external() -> Cli {
    let cli = Cli::new();
    cli.run(&["library", "create", "trips", "--external", cli.src().to_str().unwrap()])
        .ok();
    cli
}

fn scan(cli: &Cli) -> common::Run {
    cli.run(&["scan", "--library", "trips", "--json"])
}

#[test]
fn an_external_library_is_created_scanned_and_listed_without_touching_its_folder() {
    let cli = Cli::new();
    let before = snapshot(&cli.src());
    let created = cli
        .run(&["library", "create", "trips", "--external", cli.src().to_str().unwrap()])
        .ok();
    assert!(
        created.stdout.contains("created external library trips"),
        "{}",
        created.stdout
    );
    let report = scan(&cli).ok().json();
    assert_eq!(report["scanned"], 13);
    let assets = report["assets"].as_u64().unwrap();
    assert_eq!(assets, 13, "a scan pairs nothing, every file is an asset: {report}");
    let status = cli.run(&["status", "--json"]).ok().json();
    let trips = status["libraries"]
        .as_array()
        .unwrap()
        .iter()
        .find(|l| l["slug"] == "trips")
        .unwrap_or_else(|| panic!("{status}"));
    assert_eq!(trips["assets"].as_u64().unwrap(), assets);
    cli.run(&["verify", "--full"]).ok();
    assert_eq!(snapshot(&cli.src()), before);
}

#[test]
fn scanning_again_reads_nothing() {
    let cli = external();
    scan(&cli).ok();
    let again = scan(&cli).ok().json();
    assert_eq!(again["hashed"], 0, "{again}");
    assert_eq!(again["assets"], 0, "{again}");
}

#[test]
fn a_renamed_file_is_reported_as_moved() {
    let cli = external();
    scan(&cli).ok();
    std::fs::rename(cli.src().join("shot.png"), cli.src().join("renamed.png")).unwrap();
    let report = scan(&cli).ok().json();
    assert_eq!(report["moved"], 1, "{report}");
    assert_eq!(report["assets"], 0, "{report}");
}

#[test]
fn a_deleted_file_is_reported_as_missing_and_exits_zero() {
    let cli = external();
    scan(&cli).ok();
    std::fs::remove_file(cli.src().join("shot.png")).unwrap();
    let run = scan(&cli);
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert_eq!(run.json()["missing"], 1);
}

#[test]
fn scan_of_an_internal_library_exits_with_two() {
    let cli = Cli::new();
    let run = cli.run(&["scan", "--library", "family"]);
    assert_eq!(run.code, 2, "{}", run.stdout);
    assert!(run.stderr.contains("fotela import"), "{}", run.stderr);
}

#[test]
fn import_into_an_external_library_exits_with_two() {
    let cli = external();
    let run = cli.run(&["import", cli.src().to_str().unwrap(), "--library", "trips"]);
    assert_eq!(run.code, 2, "{}", run.stderr);
}

#[test]
fn a_missing_folder_exits_with_two_and_says_offline() {
    let cli = external();
    scan(&cli).ok();
    let away = cli.dir.path().join("away");
    std::fs::rename(cli.src(), &away).unwrap();
    let run = scan(&cli);
    assert_eq!(run.code, 2, "{}", run.stdout);
    assert!(run.stderr.contains("offline"), "{}", run.stderr);
    std::fs::rename(&away, cli.src()).unwrap();
    let back = scan(&cli);
    assert_eq!(back.code, 0, "{}", back.stderr);
    assert_eq!(back.json()["missing"], 0);
}

#[test]
fn an_external_folder_that_does_not_exist_is_refused() {
    let cli = Cli::new();
    let nowhere = cli.dir.path().join("nowhere");
    let run = cli.run(&["library", "create", "x", "--external", nowhere.to_str().unwrap()]);
    assert_eq!(run.code, 2, "{}", run.stdout);
    let list = cli.run(&["library", "list"]).ok();
    assert!(!list.stdout.lines().any(|l| l.starts_with("x\t")), "{}", list.stdout);
}

//! `fotela trash`, `fotela restore`: the real binary, its output and its exit codes.

use crate::common;
use common::*;
use std::collections::BTreeMap;

/// Every file under `sub` with its bytes.
fn contents(cli: &Cli, sub: &str) -> BTreeMap<String, Vec<u8>> {
    let root = cli.data().join(sub);
    cli.files(sub)
        .into_iter()
        .map(|rel| {
            let bytes = std::fs::read(root.join(&rel)).unwrap();
            (rel, bytes)
        })
        .collect()
}

/// What `debug dump` says about the assets, blobs and tags: everything but the
/// journal's own bookkeeping (the library's sequence number and applied ops).
fn dump_of_assets(cli: &Cli) -> String {
    let dump = cli.run(&["debug", "dump"]).ok().stdout;
    let from = dump.find("# asset (").unwrap();
    let to = dump.find("# applied_op").unwrap();
    dump[from..to].to_owned()
}

/// A library with the usual twelve assets and the id of a one-file asset.
fn library() -> (Cli, String) {
    let cli = Cli::new();
    cli.import().ok();
    let one = cli.assets().into_iter().find(|(_, blobs)| *blobs == 1).unwrap().0;
    (cli, one)
}

fn trash(cli: &Cli, args: &[&str]) -> Run {
    let mut all = vec!["trash"];
    all.extend_from_slice(args);
    all.extend_from_slice(&["--library", "family"]);
    cli.run(&all)
}

#[test]
fn trashing_listing_restoring_and_listing_again_leaves_the_asset_as_it_was() {
    let (cli, id) = library();
    let before = dump_of_assets(&cli);

    trash(&cli, &["add", &id]).ok();
    let listed = trash(&cli, &["list", "--json"]).ok().json();
    assert_eq!(listed.as_array().unwrap().len(), 1, "{listed:#}");
    assert_eq!(listed[0]["asset_id"], id.as_str());
    assert!(trash(&cli, &["list"]).ok().stdout.contains(&id));

    cli.run(&["restore", &id, "--library", "family"]).ok();
    let listed = trash(&cli, &["list", "--json"]).ok().json();
    assert!(listed.as_array().unwrap().is_empty(), "{listed:#}");
    assert!(trash(&cli, &["list"]).ok().stdout.contains("empty"));

    assert_eq!(dump_of_assets(&cli), before);
    assert_eq!(cli.run(&["verify", "--full"]).code, 0);
}

#[test]
fn an_unknown_asset_among_two_refuses_both_and_leaves_the_journal_alone() {
    let (cli, id) = library();
    let journal = contents(&cli, "meta/family/journal");
    let run = trash(&cli, &["add", &id, "01JZZZZZZZZZZZZZZZZZZZZZZZ"]);
    assert_eq!(run.code, 2, "{}{}", run.stdout, run.stderr);
    assert_eq!(contents(&cli, "meta/family/journal"), journal);
    assert!(trash(&cli, &["list", "--json"]).ok().json().as_array().unwrap().is_empty());
}

#[test]
fn a_dry_run_leaves_originals_and_meta_byte_for_byte_as_they_were() {
    let (cli, id) = library();
    trash(&cli, &["add", &id]).ok();
    let originals = contents(&cli, "originals");
    let meta = contents(&cli, "meta");

    let run = trash(&cli, &["empty", "--older-than", "0d"]).ok();
    assert!(
        run.stdout
            .contains("dry run: nothing was removed; run again with --apply to remove this for good"),
        "{}",
        run.stdout
    );
    let json = trash(&cli, &["empty", "--older-than", "0d", "--json"]).ok().json();
    assert_eq!(json["applied"], false);
    assert_eq!(json["assets"][0]["asset_id"], id.as_str());
    assert!(json["bytes"].as_u64().unwrap() > 0);
    assert!(json["leftovers"].as_array().unwrap().is_empty());

    assert_eq!(contents(&cli, "originals"), originals);
    assert_eq!(contents(&cli, "meta"), meta);
}

#[test]
fn emptying_with_zero_days_removes_the_asset_and_the_run_document_names_it() {
    let (cli, id) = library();
    trash(&cli, &["add", &id]).ok();
    let run = trash(&cli, &["empty", "--older-than", "0d", "--apply", "--json"]).ok();
    let report = run.json();
    assert_eq!(report["applied"], true);
    assert_eq!(report["purged"], 1);
    assert!(report["leftovers"].as_array().unwrap().is_empty());

    assert_eq!(cli.run(&["verify", "--full"]).code, 0);
    assert_eq!(cli.assets().len(), 11);
    let docs: Vec<String> = cli
        .files("meta/family")
        .into_iter()
        .filter(|f| f.contains("trash") && f.ends_with(".json"))
        .collect();
    assert_eq!(docs.len(), 1, "{:?}", cli.files("meta/family"));
    let doc = std::fs::read_to_string(cli.data().join("meta/family").join(&docs[0])).unwrap();
    assert!(doc.contains(&id), "{doc}");
    assert_eq!(report["run_id"].as_str().map(|r| docs[0].contains(r)), Some(true));
}

#[test]
fn emptying_with_the_default_keeps_an_asset_trashed_a_moment_ago() {
    let (cli, id) = library();
    trash(&cli, &["add", &id]).ok();
    let report = trash(&cli, &["empty", "--apply", "--json"]).ok().json();
    assert_eq!(report["applied"], true);
    assert_eq!(report["purged"], 0);
    assert_eq!(cli.assets().len(), 12);
    assert_eq!(trash(&cli, &["list", "--json"]).ok().json().as_array().unwrap().len(), 1);
}

#[test]
fn an_older_than_that_is_not_whole_days_is_a_usage_error() {
    let (cli, _) = library();
    for bad in ["30", "1h", "d", "-1d", "1.5d", ""] {
        let run = trash(&cli, &["empty", "--older-than", bad]);
        assert_eq!(run.code, 2, "{bad:?}: {}{}", run.stdout, run.stderr);
    }
}

#[test]
fn importing_a_trashed_file_again_says_one_was_restored() {
    let (cli, id) = library();
    trash(&cli, &["add", &id]).ok();
    let run = cli.import().ok();
    assert!(run.stdout.contains("1 restored from the trash"), "{}", run.stdout);
    assert!(trash(&cli, &["list", "--json"]).ok().json().as_array().unwrap().is_empty());
    assert_eq!(cli.assets().len(), 12);
}

#[test]
fn the_trash_is_listed_when_the_index_is_missing() {
    let (cli, id) = library();
    trash(&cli, &["add", &id]).ok();
    std::fs::remove_file(cli.data().join("db/index.db")).unwrap();
    let listed = trash(&cli, &["list", "--json"]).ok().json();
    assert_eq!(listed[0]["asset_id"], id.as_str(), "{listed:#}");
}

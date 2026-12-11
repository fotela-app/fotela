//! `fotela reextract`: the real binary, its report and its exit codes.

use crate::common;
use common::*;

fn sidecar_bytes(cli: &Cli) -> Vec<Vec<u8>> {
    let root = cli.data().join("meta/family/assets");
    cli.files("meta/family/assets")
        .iter()
        .map(|rel| std::fs::read(root.join(rel)).unwrap())
        .collect()
}

#[test]
fn a_dry_run_says_so_exits_0_and_writes_nothing() {
    let cli = Cli::new();
    cli.import().ok();
    as_if_extractor_1(&cli);
    let before = sidecar_bytes(&cli);

    let run = cli.run(&["reextract", "--library", "family"]).ok();
    assert!(run.stdout.contains("12 to rewrite"), "{}", run.stdout);
    assert!(
        run.stdout
            .contains("dry run: nothing was written; run again with --apply to rewrite"),
        "{}",
        run.stdout
    );
    assert_eq!(sidecar_bytes(&cli), before);

    let applied = cli.run(&["reextract", "--library", "family", "--apply"]).ok();
    assert!(applied.stdout.contains("12 rewritten"), "{}", applied.stdout);
    assert!(!applied.stdout.contains("dry run"), "{}", applied.stdout);
    let again = cli.run(&["reextract", "--library", "family", "--json"]).ok().json();
    assert_eq!((again["current"].as_u64(), again["rewritten"].as_u64()), (Some(12), Some(0)));
}

#[test]
fn a_damaged_original_is_listed_as_failed_and_the_exit_code_is_1() {
    let cli = Cli::new();
    cli.import().ok();
    as_if_extractor_1(&cli);
    let jpg = cli
        .files("originals/family")
        .into_iter()
        .find(|f| f.ends_with(".jpg"))
        .unwrap();
    std::fs::write(cli.data().join("originals/family").join(&jpg), b"not the same").unwrap();

    let run = cli.run(&["reextract", "--library", "family", "--apply"]);
    assert_eq!(run.code, 1, "{}\n{}", run.stdout, run.stderr);
    assert!(
        run.stdout.contains("FAILED  ") && run.stdout.contains("no longer matches"),
        "{}",
        run.stdout
    );
    assert!(run.stdout.contains("11 rewritten"), "{}", run.stdout);
}

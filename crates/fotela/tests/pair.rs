//! `fotela repair --pair-live-photos`: the real binary, its output and its exit codes.

use crate::common;
use common::*;
use fotela_media::testkit::{JpegSpec, MovSpec, jpeg, mov};

const IDENTIFIER: &str = "5A1B2C3D-0000-4000-8000-000000000001";

/// The usual library, plus a picture and a video with one identifier in
/// different folders under different names.
fn library() -> Cli {
    let cli = Cli::new();
    cli.write(
        "x/IMG_50.JPG",
        &jpeg(&JpegSpec {
            date_time_original: Some("2021:03:04 05:06:07"),
            content_identifier: Some(IDENTIFIER),
            payload: b"apart picture",
            ..Default::default()
        }),
    );
    cli.write(
        "y/clip.MOV",
        &mov(&MovSpec {
            content_identifier: Some(IDENTIFIER),
            duration_ms: 2500,
            payload: b"apart video",
            ..Default::default()
        }),
    );
    cli.import().ok();
    cli
}

fn asset_count(cli: &Cli) -> u64 {
    let status = cli.run(&["status", "--json"]).ok().json();
    status["libraries"][0]["assets"].as_u64().unwrap()
}

#[test]
fn a_dry_run_says_would_pair_and_apply_merges_the_halves() {
    let cli = library();
    let before = asset_count(&cli);

    let dry = cli.run(&["repair", "--pair-live-photos"]).ok();
    assert!(dry.stdout.contains("would pair "), "{}", dry.stdout);
    assert!(dry.stdout.contains("1 paired, 0 groups left alone"), "{}", dry.stdout);
    assert!(
        dry.stdout
            .contains("dry run: nothing was written; run again with --apply to merge"),
        "{}",
        dry.stdout
    );
    assert_eq!(asset_count(&cli), before);

    let applied = cli.run(&["repair", "--pair-live-photos", "--apply"]).ok();
    assert!(applied.stdout.contains("paired  "), "{}", applied.stdout);
    assert!(!applied.stdout.contains("dry run"), "{}", applied.stdout);
    assert_eq!(asset_count(&cli), before - 1);
    cli.run(&["verify", "--full"]).ok();

    let again = cli.run(&["repair", "--pair-live-photos", "--apply"]).ok();
    assert!(again.stdout.contains("0 paired, 0 groups left alone"), "{}", again.stdout);
}

#[test]
fn apply_without_pair_live_photos_is_a_usage_error() {
    let cli = library();
    let run = cli.run(&["repair", "--apply"]);
    assert_eq!(run.code, 2, "{}\n{}", run.stdout, run.stderr);
}

#[test]
fn json_has_applied_paired_and_skipped() {
    let cli = library();
    let json = cli.run(&["repair", "--pair-live-photos", "--json"]).ok().json();
    assert_eq!(json["applied"], false);
    assert_eq!(json["paired"].as_array().unwrap().len(), 1);
    assert!(json["skipped"].as_array().unwrap().is_empty());

    let both = cli
        .run(&["repair", "--adopt-orphans", "--pair-live-photos", "--json"])
        .ok()
        .json();
    assert!(
        both["adopt"]["adopted"].is_array() && both["pair"]["paired"].is_array(),
        "{both}"
    );
}

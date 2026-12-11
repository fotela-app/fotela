//! `fotela merge`: the real binary, its output and its exit codes.

use crate::common;
use common::*;
use fotela_media::testkit::{MovSpec, mov};
use serde_json::Value;
use std::collections::BTreeMap;

/// A library with a lone short video as well as the usual files.
fn library() -> Cli {
    let cli = Cli::new();
    cli.write(
        "VID_9.MOV",
        &mov(&MovSpec {
            duration_ms: 2500,
            payload: b"lone video",
            ..Default::default()
        }),
    );
    cli.import().ok();
    cli
}

/// Every sidecar: relative path and parsed content.
fn sidecars(cli: &Cli) -> Vec<(String, Value)> {
    let root = cli.data().join("meta/family/assets");
    cli.files("meta/family/assets")
        .into_iter()
        .map(|rel| {
            let v = serde_json::from_slice(&std::fs::read(root.join(&rel)).unwrap()).unwrap();
            (rel, v)
        })
        .collect()
}

/// `(picture id, video id, video sidecar path)`: a one-JPEG asset and the lone video.
fn pair(cli: &Cli) -> (String, String, String) {
    let all = sidecars(cli);
    let only_mime = |v: &Value, mime: &str| {
        let blobs = v["blobs"].as_array().map(Vec::as_slice).unwrap_or_default();
        blobs.len() == 1 && blobs[0]["mime"] == mime
    };
    let picture = all.iter().find(|(_, v)| only_mime(v, "image/jpeg")).unwrap();
    let video = all.iter().find(|(_, v)| only_mime(v, "video/quicktime")).unwrap();
    (
        picture.1["asset_id"].as_str().unwrap().to_owned(),
        video.1["asset_id"].as_str().unwrap().to_owned(),
        video.0.clone(),
    )
}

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

fn merge(cli: &Cli, kept: &str, absorbed: &str, extra: &[&str]) -> Run {
    let mut args = vec!["merge", kept, absorbed, "--library", "family"];
    args.extend_from_slice(extra);
    cli.run(&args)
}

#[test]
fn merging_a_video_into_a_picture_leaves_one_asset_with_both_files_where_they_were() {
    let cli = library();
    let (kept, absorbed, video_key) = pair(&cli);
    let video_locator = sidecars(&cli)
        .into_iter()
        .find(|(_, v)| v["asset_id"] == absorbed.as_str())
        .unwrap()
        .1["blobs"][0]["locator"]
        .clone();
    let before = cli.files("originals");

    let run = merge(&cli, &kept, &absorbed, &["--apply"]).ok();
    assert!(
        run.stdout
            .contains(&format!("merged {absorbed} into {kept} as its live_video")),
        "{}",
        run.stdout
    );

    let all = sidecars(&cli);
    let kept_sidecar = &all.iter().find(|(_, v)| v["asset_id"] == kept.as_str()).unwrap().1;
    let blobs = kept_sidecar["blobs"].as_array().unwrap();
    assert_eq!(blobs.len(), 2, "{kept_sidecar}");
    assert_eq!(blobs[1]["role"], "live_video");
    assert_eq!(blobs[1]["locator"], video_locator);

    let stub = &all.iter().find(|(rel, _)| *rel == video_key).unwrap().1;
    assert_eq!(*stub, serde_json::json!({"v": 1, "asset_id": absorbed, "merged_into": kept}));
    assert_eq!(cli.files("originals"), before);
    cli.run(&["verify", "--full", "--json"]).ok();
}

#[test]
fn what_was_decided_about_the_video_is_on_the_picture_afterwards() {
    let cli = library();
    let (kept, absorbed, _) = pair(&cli);
    let args = format!("{{\"assets\":[\"{absorbed}\"],\"tag\":\"beach\"}}");
    cli.run(&["debug", "op", "--library", "family", "tag.add", &args]).ok();

    merge(&cli, &kept, &absorbed, &["--apply"]).ok();

    let dump = cli.run(&["debug", "dump"]).ok().stdout;
    // The `asset_tag` section: the lines between its header and the next one.
    let tag_lines: Vec<&str> = dump
        .lines()
        .skip_while(|l| !l.starts_with("# asset_tag"))
        .skip(1)
        .take_while(|l| !l.starts_with('#'))
        .collect();
    assert_eq!(tag_lines.len(), 1, "{dump}");
    assert!(tag_lines.iter().any(|l| l.contains(&kept) && l.contains("beach")), "{dump}");
    assert!(!tag_lines.iter().any(|l| l.contains(&absorbed)), "{dump}");

    cli.run(&["rebuild"]).ok();
    assert_eq!(cli.run(&["debug", "dump"]).ok().stdout, dump);
}

#[test]
fn the_journal_is_not_written_by_a_merge() {
    let cli = library();
    let (kept, absorbed, _) = pair(&cli);
    let args = format!("{{\"assets\":[\"{absorbed}\"],\"tag\":\"beach\"}}");
    cli.run(&["debug", "op", "--library", "family", "tag.add", &args]).ok();
    let before = contents(&cli, "meta/family/journal");
    assert!(!before.is_empty());

    merge(&cli, &kept, &absorbed, &["--apply"]).ok();
    assert_eq!(contents(&cli, "meta/family/journal"), before);
}

#[test]
fn a_dry_run_says_what_it_would_do_and_writes_nothing() {
    let cli = library();
    let (kept, absorbed, _) = pair(&cli);
    let meta = contents(&cli, "meta");
    let originals = contents(&cli, "originals");

    let run = merge(&cli, &kept, &absorbed, &[]).ok();
    assert!(
        run.stdout
            .contains(&format!("would merge {absorbed} into {kept} as its live_video")),
        "{}",
        run.stdout
    );
    assert!(
        run.stdout
            .contains("dry run: nothing was written; run again with --apply to merge"),
        "{}",
        run.stdout
    );
    assert_eq!(contents(&cli, "meta"), meta);
    assert_eq!(contents(&cli, "originals"), originals);
}

#[test]
fn two_pictures_are_refused_and_nothing_changes() {
    let cli = library();
    let pictures: Vec<String> = sidecars(&cli)
        .into_iter()
        .filter(|(_, v)| {
            v["blobs"]
                .as_array()
                .is_some_and(|b| b.len() == 1 && b[0]["mime"] == "image/jpeg")
        })
        .map(|(_, v)| v["asset_id"].as_str().unwrap().to_owned())
        .collect();
    let meta = contents(&cli, "meta");

    let run = merge(&cli, &pictures[0], &pictures[1], &["--apply"]);
    // Error::Rejected is a usage failure in main.rs: exit code 2.
    assert_eq!(run.code, 2, "{}\n{}", run.stdout, run.stderr);
    assert!(run.stderr.contains("is not a video"), "{}", run.stderr);
    assert_eq!(contents(&cli, "meta"), meta);
}

#[test]
fn an_asset_already_merged_is_refused() {
    let cli = library();
    let (kept, absorbed, _) = pair(&cli);
    merge(&cli, &kept, &absorbed, &["--apply"]).ok();
    let other = sidecars(&cli)
        .into_iter()
        .map(|(_, v)| v["asset_id"].as_str().unwrap().to_owned())
        .find(|id| *id != kept && *id != absorbed)
        .unwrap();
    let meta = contents(&cli, "meta");

    for run in [
        merge(&cli, &kept, &absorbed, &["--apply"]),
        merge(&cli, &other, &absorbed, &["--apply"]),
        merge(&cli, &absorbed, &other, &["--apply"]),
    ] {
        assert_eq!(run.code, 2, "{}\n{}", run.stdout, run.stderr);
        assert!(
            run.stderr.contains(&format!("{absorbed} was already merged into {kept}")),
            "{}",
            run.stderr
        );
    }
    assert_eq!(contents(&cli, "meta"), meta);
}

#[test]
fn the_report_is_json_when_asked() {
    let cli = library();
    let (kept, absorbed, _) = pair(&cli);

    let report = merge(&cli, &kept, &absorbed, &["--apply", "--json"]).ok().json();
    assert_eq!(report["applied"], true);
    assert_eq!(report["merged"][0]["kept"], kept.as_str());
    assert_eq!(report["merged"][0]["absorbed"], absorbed.as_str());
    assert_eq!(report["merged"][0]["role"], "live_video");
}

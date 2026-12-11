//! Names that differ only in case. Only a case-sensitive file system can hold
//! two of them in one folder, so this runs on Linux; macOS and Windows fold
//! case by default and could not even set the scene.
#![cfg(target_os = "linux")]

use crate::common;
use common::*;
use fotela_media::testkit::{JpegSpec, MovSpec, jpeg, mov};

/// `(original_name, content_hash)` of every blob of every asset.
fn blobs(cli: &Cli) -> Vec<Vec<(String, String)>> {
    let root = cli.data().join("meta/family/assets");
    let mut out: Vec<Vec<(String, String)>> = list(&root)
        .iter()
        .map(|rel| {
            let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(root.join(rel)).unwrap()).unwrap();
            v["blobs"]
                .as_array()
                .unwrap()
                .iter()
                .map(|b| {
                    (
                        b["original_name"].as_str().unwrap().to_owned(),
                        b["content_hash"].as_str().unwrap().to_owned(),
                    )
                })
                .collect()
        })
        .collect();
    out.sort();
    out
}

fn photo(date: &str, payload: &[u8]) -> Vec<u8> {
    jpeg(&JpegSpec {
        date_time_original: Some(date),
        payload,
        ..Default::default()
    })
}

/// A library holding only what the test writes after this.
fn empty_source() -> Cli {
    let cli = Cli::new();
    std::fs::remove_dir_all(cli.src()).unwrap();
    cli
}

#[test]
fn two_names_differing_only_in_case_are_two_assets() {
    let cli = empty_source();
    cli.write("trip/A.JPG", &photo("2022:05:01 09:00:00", b"the upper one"));
    cli.write("trip/a.jpg", &photo("2022:05:02 09:00:00", b"the lower one"));
    assert_eq!(
        list(&cli.src()),
        ["trip/A.JPG", "trip/a.jpg"],
        "this file system keeps both names"
    );

    let import = cli.import().ok();
    assert!(import.stdout.contains("2 files scanned: 2 new assets"), "{}", import.stdout);
    let found = blobs(&cli);
    assert_eq!(found.len(), 2, "{found:?}");
    let names: Vec<&str> = found.iter().map(|a| a[0].0.as_str()).collect();
    assert_eq!(names, ["A.JPG", "a.jpg"]);
    assert_ne!(found[0][0].1, found[1][0].1, "each has its own content");

    // Each original holds the bytes of the file it is named after.
    let originals = cli.files("originals/family");
    let stored = |day: &str| {
        let rel = originals
            .iter()
            .find(|f| f.contains(day))
            .unwrap_or_else(|| panic!("{day} in {originals:?}"));
        std::fs::read(cli.data().join("originals/family").join(rel)).unwrap()
    };
    assert_eq!(
        stored("20220501-090000"),
        std::fs::read(cli.src().join("trip/A.JPG")).unwrap()
    );
    assert_eq!(
        stored("20220502-090000"),
        std::fs::read(cli.src().join("trip/a.jpg")).unwrap()
    );

    // Again: nothing new, nothing changed.
    let again = cli.import().ok();
    assert!(again.stdout.contains("0 new assets"), "{}", again.stdout);
    assert_eq!(blobs(&cli), found);
    cli.run(&["verify", "--full"]).ok();
}

#[test]
fn a_live_photo_whose_halves_differ_in_case_still_pairs() {
    let cli = empty_source();
    cli.write("IMG_7.heic", &photo("2022:06:01 09:00:00", b"still"));
    cli.write(
        "img_7.MOV",
        &mov(&MovSpec {
            duration_ms: 2500,
            payload: b"moving",
            ..Default::default()
        }),
    );
    cli.import().ok();
    let found = blobs(&cli);
    assert_eq!(found.len(), 1, "{found:?}");
    let names: Vec<&str> = found[0].iter().map(|b| b.0.as_str()).collect();
    assert_eq!(names, ["IMG_7.heic", "img_7.MOV"]);
}

#[test]
fn a_third_file_in_a_case_folded_unit_loses_nothing_and_keeps_its_own_name() {
    // Two stills whose names differ only in case, and a short video: not a
    // pair, so three assets, each holding exactly its own file.
    let cli = empty_source();
    let upper = photo("2022:07:01 09:00:00", b"the upper one");
    let lower = photo("2022:07:02 09:00:00", b"the lower one");
    let video = mov(&MovSpec {
        duration_ms: 2500,
        payload: b"moving",
        ..Default::default()
    });
    cli.write("IMG_1.HEIC", &upper);
    cli.write("img_1.heic", &lower);
    cli.write("IMG_1.MOV", &video);
    let import = cli.import().ok();
    assert!(import.stdout.contains("3 files scanned: 3 new assets"), "{}", import.stdout);
    let found = blobs(&cli);
    assert_eq!(found.len(), 3, "{found:?}");
    assert!(
        found.iter().all(|a| a.len() == 1),
        "no half was attached to a wrong still: {found:?}"
    );
    let names: Vec<&str> = found.iter().map(|a| a[0].0.as_str()).collect();
    assert_eq!(names, ["IMG_1.HEIC", "IMG_1.MOV", "img_1.heic"]);
    let hashes: std::collections::HashSet<&str> = found.iter().map(|a| a[0].1.as_str()).collect();
    assert_eq!(hashes.len(), 3, "three different contents: {found:?}");
    cli.run(&["verify", "--full"]).ok();
}

#[test]
fn a_library_made_here_has_no_two_paths_differing_only_in_case() {
    // Such a library can be copied to a system that folds case.
    let cli = Cli::new();
    cli.write("trip/A.JPG", &photo("2022:05:01 09:00:00", b"the upper one"));
    cli.write("trip/a.jpg", &photo("2022:05:02 09:00:00", b"the lower one"));
    cli.write("trip/B.PNG", &photo("2022:05:03 09:00:00", b"a jpeg called png"));
    cli.import().ok();
    for sub in ["originals", "meta"] {
        let paths = cli.files(sub);
        let mut folded: Vec<String> = paths.iter().map(|p| p.to_lowercase()).collect();
        folded.sort();
        folded.dedup();
        assert_eq!(folded.len(), paths.len(), "{paths:?}");
        assert!(
            paths.iter().all(|p| *p == p.to_lowercase() || p.contains("/journal/")),
            "every path fotela makes is lower case: {paths:?}"
        );
    }
}

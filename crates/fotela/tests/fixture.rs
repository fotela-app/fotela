//! A data directory written on one system is read on the others.
//!
//! `fixtures/plain-v1/` holds the truth files (originals, sidecars, journal)
//! of a small synthetic library, made once on macOS by the real binary and
//! checked in byte for byte. Each platform's test run copies it, rebuilds the
//! index from it and serves it. It is never made again: see
//! `fixtures/README.md`.

use crate::common;
use common::*;
use std::path::{Path, PathBuf};

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
}

fn copy_tree(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), &target).unwrap();
        }
    }
}

/// A copy of the checked-in data directory, where commands may write.
fn copy_of_the_fixture() -> Cli {
    let cli = Cli {
        dir: tempfile::tempdir().unwrap(),
    };
    copy_tree(&fixtures().join("plain-v1"), &cli.data());
    cli
}

fn kinds(report: &serde_json::Value, what: &str) -> Vec<String> {
    report[what]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["kind"].as_str().unwrap().to_owned())
        .collect()
}

#[test]
fn a_data_directory_made_on_macos_verifies_rebuilds_and_serves_here() {
    let cli = copy_of_the_fixture();

    // As copied there is no index, and that is all `verify` has to say. A
    // checkout that rewrote line endings would show up here as hash and
    // journal errors: `.gitattributes` marks the fixture as binary.
    let fresh = cli.run(&["verify", "--full", "--json"]).json();
    assert_eq!(kinds(&fresh, "errors"), [] as [&str; 0], "{fresh:#}");
    assert_eq!(kinds(&fresh, "warnings"), ["no-index"], "{fresh:#}");

    // The index comes back from another system's truth files, and is the one
    // the system that wrote them had.
    let rebuild = cli.run(&["rebuild"]).ok();
    assert!(
        rebuild.stdout.contains("family: 13 assets, 6 journal records"),
        "{}",
        rebuild.stdout
    );
    let expected = std::fs::read_to_string(fixtures().join("plain-v1.dump")).unwrap();
    assert_eq!(cli.run(&["debug", "dump"]).ok().stdout, expected);
    let verify = cli.run(&["verify", "--full"]).ok();
    assert!(verify.stdout.contains("0 errors, 0 warnings"), "{}", verify.stdout);

    // What a person decided there is here too.
    let server = Server::start(&cli);
    assert_eq!(server.get("/api/v1/libraries").json()["libraries"][0]["slug"], "family");
    let upright = item_named(&server, "upright.jpg");
    assert_eq!(upright["captured"], "2021-03-01T10:00:00");
    let (id, version) = (upright["id"].as_str().unwrap(), upright["version"].as_str().unwrap());
    let thumb = server.get(&format!("/t/{id}/256?v={version}"));
    assert_eq!(thumb.status, 200);
    assert_eq!(jpeg_size(&thumb.body), (256, 128));
    let original = server.get(&format!("/o/{id}"));
    assert_eq!(original.status, 200);
    assert_eq!(&original.body[..2], [0xFF, 0xD8]);
    drop(server);

    // A writer on this system adds to it, and it stays whole.
    cli.run(&[
        "debug",
        "op",
        "--library",
        "family",
        "tag.add",
        &format!("{{\"assets\":[\"{id}\"],\"tag\":\"here\"}}"),
    ])
    .ok();
    let verify = cli.run(&["verify", "--full"]).ok();
    assert!(verify.stdout.contains("0 errors, 0 warnings"), "{}", verify.stdout);
}

/// How the fixture was made. Not run by anything: the fixture is made once.
/// `FOTELA_MAKE_FIXTURE=<empty dir> cargo test --release -p fotela --test integration fixture:: -- --ignored`
#[test]
#[ignore]
fn make_the_fixture() {
    use fotela_media::testkit::{JpegSpec, photo_jpeg};
    let out = PathBuf::from(std::env::var_os("FOTELA_MAKE_FIXTURE").expect("FOTELA_MAKE_FIXTURE names an empty folder"));
    let cli = Cli::new();
    cli.write(
        "real/upright.jpg",
        &photo_jpeg(
            &JpegSpec {
                date_time_original: Some("2021:03:01 10:00:00"),
                payload: b"upright",
                ..Default::default()
            },
            400,
            200,
        ),
    );
    cli.import().ok();
    let asset = cli.assets()[0].0.clone();
    for (op, args) in [
        ("album.create", "{\"album_id\":\"A1\",\"title\":\"Holiday\"}".to_owned()),
        ("album.add", format!("{{\"album_id\":\"A1\",\"assets\":[\"{asset}\"]}}")),
        ("tag.add", format!("{{\"assets\":[\"{asset}\"],\"tag\":\"海边\"}}")),
        ("favorite.set", format!("{{\"assets\":[\"{asset}\"],\"value\":true}}")),
        (
            "field.set",
            format!("{{\"asset\":\"{asset}\",\"name\":\"title\",\"value\":\"First\"}}"),
        ),
        (
            "field.set",
            format!("{{\"asset\":\"{asset}\",\"name\":\"description\",\"value\":\"Été à la plage\"}}"),
        ),
    ] {
        cli.run(&["debug", "op", "--library", "family", op, &args]).ok();
    }
    cli.run(&["verify", "--full"]).ok();
    let dump = cli.run(&["debug", "dump"]).ok().stdout;
    let all = list(&cli.data());
    eprintln!("the data directory holds:\n{}", all.join("\n"));
    for rel in &all {
        if rel.starts_with("originals/") || rel.starts_with("meta/") || rel == "instance.json" {
            let to = out.join("plain-v1").join(rel);
            std::fs::create_dir_all(to.parent().unwrap()).unwrap();
            std::fs::copy(cli.data().join(rel), to).unwrap();
        }
    }
    std::fs::write(out.join("plain-v1.dump"), dump).unwrap();
}

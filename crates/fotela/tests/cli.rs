//! The command line as a user or a script meets it.

use crate::common;
use common::*;

#[test]
fn a_whole_session() {
    let cli = Cli::new();
    let import = cli.import().ok();
    assert!(
        import.stdout.contains("13 files scanned: 12 new assets (13 files"),
        "{}",
        import.stdout
    );

    let status = cli.run(&["status", "--json"]).ok().json();
    assert_eq!(status["mode"], "plain");
    assert_eq!(status["libraries"][0]["slug"], "family");
    assert_eq!(status["libraries"][0]["assets"], 12);
    assert_eq!(status["libraries"][0]["blobs"], 13);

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
    ] {
        cli.run(&["debug", "op", "--library", "family", op, &args]).ok();
    }
    let dump = cli.run(&["debug", "dump"]).ok().stdout;
    assert!(
        dump.contains("海边") && dump.contains("Holiday") && dump.contains("\"First\""),
        "{dump}"
    );

    // Delete the index; the next command brings it back, identical.
    for f in cli.files("db") {
        std::fs::remove_file(cli.data().join("db").join(f)).unwrap();
    }
    assert!(cli.run(&["verify"]).ok().stdout.contains("no-index"));
    let rebuild = cli.run(&["rebuild"]).ok();
    assert!(
        rebuild.stdout.contains("family: 12 assets, 5 journal records"),
        "{}",
        rebuild.stdout
    );
    assert_eq!(cli.run(&["debug", "dump"]).ok().stdout, dump);
    let verify = cli.run(&["verify", "--full"]).ok();
    assert!(
        verify
            .stdout
            .contains("12 sidecars, 13 originals (13 hashed), 5 journal records: 0 errors, 0 warnings"),
        "{}",
        verify.stdout
    );

    // Originals can be found and opened without this program.
    let originals = cli.files("originals/family");
    assert!(
        originals
            .iter()
            .any(|f| f.starts_with("2019/06/20190601-080000-") && f.ends_with(".jpg")),
        "{originals:?}"
    );
}

#[test]
fn exit_codes() {
    let cli = Cli::new();
    cli.import().ok();
    // 2: usage and environment.
    assert_eq!(cli.run(&["import", "/nonexistent", "--library", "family"]).code, 2);
    assert_eq!(cli.run(&["import", cli.src().to_str().unwrap(), "--library", "nope"]).code, 2);
    assert_eq!(cli.run(&["library", "create", "Not Valid"]).code, 2);
    assert_eq!(cli.run(&["library", "create", "family"]).code, 2);
    assert_eq!(cli.run(&["init", cli.data().to_str().unwrap()]).code, 2);
    assert_eq!(
        cli.run(&["debug", "op", "--library", "family", "tag.add", "not json"]).code,
        2
    );
    assert_eq!(cli.run(&["debug", "op", "--library", "family", "no.such.op", "{}"]).code, 2);
    assert_eq!(cli.run(&["frobnicate"]).code, 2);
    let no_dir = std::process::Command::new(env!("CARGO_BIN_EXE_fotela"))
        .arg("status")
        .env_remove("FOTELA_DATA")
        .output()
        .unwrap();
    assert_eq!(no_dir.status.code(), Some(2));

    // 1: verify found a problem with the data.
    let victim = cli
        .files("originals/family")
        .into_iter()
        .find(|f| f.ends_with(".png"))
        .unwrap();
    std::fs::remove_file(cli.data().join("originals/family").join(&victim)).unwrap();
    let verify = cli.run(&["verify", "--json"]);
    assert_eq!(verify.code, 1);
    let report = verify.json();
    assert_eq!(report["errors"][0]["kind"], "missing-blob");
    assert_eq!(report["errors"][0]["subject"], format!("p:{victim}"));
    let human = cli.run(&["verify"]);
    assert!(human.stdout.contains("ERROR   [family] missing-blob"), "{}", human.stdout);

    // Importing the source again puts the file back.
    assert!(
        cli.import()
            .ok()
            .stdout
            .contains("1 missing or damaged originals were restored")
    );
    cli.run(&["verify", "--full"]).ok();
}

#[test]
fn two_libraries_keep_to_themselves() {
    let cli = Cli::new();
    cli.run(&["library", "create", "work", "--name", "Work stuff"]).ok();
    cli.import().ok();
    // The same files into the other library: deduplication is per library.
    let other = cli
        .run(&["import", cli.src().to_str().unwrap(), "--library", "work", "--json"])
        .ok()
        .json();
    assert_eq!(other["assets"], 12);
    assert_eq!(cli.files("originals/work").len(), 13);
    let list = cli.run(&["library", "list"]).ok().stdout;
    assert_eq!(list, "family\tfamily\nwork\tWork stuff\n");

    // An operation on one library cannot name an asset of the other.
    let work_asset = {
        let root = cli.data().join("meta/work/assets");
        let rel = &list_files(&root)[0];
        let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(root.join(rel)).unwrap()).unwrap();
        v["asset_id"].as_str().unwrap().to_owned()
    };
    let args = format!("{{\"assets\":[\"{work_asset}\"]}}");
    assert_eq!(cli.run(&["debug", "op", "--library", "family", "asset.trash", &args]).code, 2);
    cli.run(&["debug", "op", "--library", "work", "asset.trash", &args]).ok();
    let status = cli.run(&["status", "--json"]).ok().json();
    assert_eq!(status["libraries"][0]["trashed"], 0);
    assert_eq!(status["libraries"][1]["trashed"], 1);
    cli.run(&["verify", "--full"]).ok();
    cli.run(&["verify", "--library", "work"]).ok();
}

fn list_files(root: &std::path::Path) -> Vec<String> {
    common::list(root)
}

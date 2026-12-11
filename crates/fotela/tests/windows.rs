//! What Windows does to paths and names: paths longer than 260 characters,
//! names it reserves, names whose trailing dot or space it strips, files
//! another program holds. The awkward files are made through `\\?\` paths,
//! which Windows takes as written.
//!
//! The one rule with no exception: a file is imported with its own content
//! or named in the report, never imported as another file.

use crate::common;
use common::*;
use fotela_media::testkit::{JpegSpec, jpeg};
#[cfg(windows)]
use std::path::{Path, PathBuf};

fn photo(n: u32) -> Vec<u8> {
    jpeg(&JpegSpec {
        date_time_original: Some(&format!("2023:01:{:02} 12:00:00", n)),
        payload: format!("windows photo {n}").as_bytes(),
        ..Default::default()
    })
}

/// Names Windows reserves, with or without an extension.
const RESERVED: [&str; 22] = [
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8", "COM9", "LPT1", "LPT2", "LPT3",
    "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

#[test]
fn nothing_fotela_writes_has_a_name_windows_would_refuse_or_rewrite() {
    // Holds on every system: a library made on Linux or macOS can be copied
    // to Windows.
    let cli = Cli::new();
    // Source names fotela must not let through into its own paths.
    cli.write("odd/CON.jpg", &photo(1));
    cli.write("odd/aux.jpg", &photo(2));
    #[cfg(not(windows))]
    cli.write("odd/has:colon and a trailing dot.jpg.", &photo(3));
    cli.import().ok();
    cli.run(&[
        "debug",
        "op",
        "--library",
        "family",
        "album.create",
        "{\"album_id\":\"A1\",\"title\":\"NUL\"}",
    ])
    .ok();
    let server = Server::start(&cli);
    for item in server.get("/api/v1/libraries/family/timeline?limit=100").json()["items"]
        .as_array()
        .unwrap()
    {
        server.get(&format!("/t/{}/256", item["id"].as_str().unwrap()));
    }
    drop(server);

    let paths = cli.files("");
    assert!(paths.len() > 30, "{paths:?}");
    for path in &paths {
        for part in path.split('/') {
            let stem = part.split('.').next().unwrap().to_uppercase();
            assert!(!RESERVED.contains(&stem.as_str()), "{part:?} in {path} is a reserved name");
            assert!(
                !part.ends_with('.') && !part.ends_with(' '),
                "{part:?} in {path} ends in a dot or a space"
            );
            assert!(
                !part.contains(['<', '>', ':', '"', '\\', '|', '?', '*']) && !part.chars().any(|c| c.is_control()),
                "{part:?} in {path} has a character Windows refuses"
            );
            assert!(part.encode_utf16().count() <= 255, "{part:?} in {path} is too long");
        }
        // Room to spare under 260 for the data directory's own path.
        assert!(path.encode_utf16().count() <= 120, "{path} is {} long", path.len());
    }
}

/// `\\?\`-prefixed, so Windows takes every character as written.
#[cfg(windows)]
fn verbatim(path: &Path) -> PathBuf {
    let s = path.to_str().unwrap();
    assert!(path.is_absolute() && !s.starts_with(r"\\"), "{s}");
    PathBuf::from(format!(r"\\?\{s}"))
}

/// A library with an empty source folder.
#[cfg(windows)]
fn empty_source() -> Cli {
    let cli = Cli::new();
    std::fs::remove_dir_all(cli.src()).unwrap();
    std::fs::create_dir_all(cli.src()).unwrap();
    cli
}

/// The bytes of every stored original.
#[cfg(windows)]
fn stored(cli: &Cli) -> Vec<Vec<u8>> {
    cli.files("originals/family")
        .iter()
        .map(|rel| std::fs::read(cli.data().join("originals/family").join(rel)).unwrap())
        .collect()
}

/// `(original_name, bytes of the stored original)` of every asset's first file.
#[cfg(windows)]
fn named(cli: &Cli) -> Vec<(String, Vec<u8>)> {
    let root = cli.data().join("meta/family/assets");
    list(&root)
        .iter()
        .map(|rel| {
            let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(root.join(rel)).unwrap()).unwrap();
            let blob = &v["blobs"][0];
            let locator = blob["locator"].as_str().unwrap().strip_prefix("p:").unwrap();
            (
                blob["original_name"].as_str().unwrap().to_owned(),
                std::fs::read(cli.data().join("originals/family").join(locator)).unwrap(),
            )
        })
        .collect()
}

/// Every source file is in the library with its own bytes under its own
/// name, or the import's output names it. Never anything else.
#[cfg(windows)]
#[track_caller]
fn each_is_itself_or_reported(cli: &Cli, import: &Run, files: &[(&str, Vec<u8>)]) -> usize {
    let assets = named(cli);
    let mut imported = 0;
    for (name, bytes) in files {
        let mine: Vec<&(String, Vec<u8>)> = assets.iter().filter(|(n, _)| n == name).collect();
        for (_, content) in &mine {
            assert!(
                content == bytes,
                "{name:?} was imported with another file's content\n{}",
                import.stdout
            );
        }
        if mine.is_empty() {
            let reported = import
                .stdout
                .lines()
                .any(|l| (l.starts_with("skipped ") || l.starts_with("FAILED ")) && l.contains(name.trim_end()));
            assert!(
                reported,
                "{name:?} is neither imported nor named in the report:\n{}",
                import.stdout
            );
        } else {
            imported += 1;
        }
    }
    for content in stored(cli) {
        assert!(
            files.iter().any(|(_, b)| *b == content),
            "an original that is none of the source files"
        );
    }
    imported
}

#[cfg(windows)]
#[test]
fn a_source_path_longer_than_260_characters_is_imported() {
    let cli = empty_source();
    let mut dir = cli.src();
    for n in 0..6 {
        dir = dir.join(format!("{n}-{}", "d".repeat(48)));
    }
    let file = dir.join("deep.jpg");
    assert!(file.to_str().unwrap().len() > 300, "{}", file.display());
    std::fs::create_dir_all(verbatim(&dir)).unwrap();
    std::fs::write(verbatim(&file), photo(1)).unwrap();

    let import = cli.import();
    eprintln!("long source path: exit {}\n{}{}", import.code, import.stdout, import.stderr);
    assert_eq!(import.code, 0, "{}{}", import.stdout, import.stderr);
    assert_eq!(each_is_itself_or_reported(&cli, &import, &[("deep.jpg", photo(1))]), 1);
    cli.run(&["verify", "--full"]).ok();
}

#[cfg(windows)]
#[test]
fn a_data_directory_deeper_than_260_characters_works() {
    let outer = tempfile::tempdir().unwrap();
    let mut deep = outer.path().to_owned();
    for n in 0..6 {
        deep = deep.join(format!("{n}-{}", "x".repeat(48)));
    }
    std::fs::create_dir_all(verbatim(&deep)).unwrap();
    let cli = Cli {
        dir: tempfile::tempdir_in(&deep).unwrap(),
    };
    let data = cli.data();
    // An ordinary path, as a person would type it: no `\\?\` in front.
    let typed = data.to_str().unwrap();
    assert!(typed.len() > 300 && !typed.starts_with(r"\\"), "{typed}");

    let say = |what: &str, run: &Run| eprintln!("long data directory, {what}: exit {}\n{}{}", run.code, run.stdout, run.stderr);
    let init = cli.run(&["init", data.to_str().unwrap()]);
    say("init", &init);
    init.ok();
    let create = cli.run(&["library", "create", "family"]);
    say("library create", &create);
    create.ok();
    cli.write("a.jpg", &photo(1));
    cli.write("b.jpg", &photo(2));
    let import = cli.import();
    say("import", &import);
    assert!(import.ok().stdout.contains("2 files scanned: 2 new assets"));
    let verify = cli.run(&["verify", "--full"]);
    say("verify", &verify);
    verify.ok();
    let rebuild = cli.run(&["rebuild"]);
    say("rebuild", &rebuild);
    rebuild.ok();
    let server = Server::start(&cli);
    assert_eq!(
        server.get("/api/v1/libraries/family/timeline?limit=10").json()["items"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    drop(server);
    cli.run(&["verify", "--full"]).ok();
}

#[cfg(windows)]
#[test]
fn a_name_ending_in_a_dot_or_a_space_is_imported_as_itself_not_as_its_neighbour() {
    let cli = empty_source();
    let files = [
        ("a.jpg", photo(1)),
        ("a.jpg.", photo(2)),
        ("b.jpg", photo(3)),
        ("b.jpg ", photo(4)),
        ("lonely.jpg.", photo(5)),
    ];
    for (name, bytes) in &files {
        std::fs::write(verbatim(&cli.src()).join(name), bytes).unwrap();
    }
    let seen: Vec<String> = std::fs::read_dir(cli.src())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_str().unwrap().to_owned())
        .collect();
    assert_eq!(seen.len(), 5, "the folder holds all five names: {seen:?}");

    let import = cli.import();
    eprintln!(
        "trailing dot and space: exit {}\n{}{}",
        import.code, import.stdout, import.stderr
    );
    let imported = each_is_itself_or_reported(&cli, &import, &files);
    assert_eq!(imported, 5, "{}", import.stdout);
    cli.run(&["verify", "--full"]).ok();
}

#[cfg(windows)]
#[test]
fn reserved_names_are_imported_as_themselves() {
    let cli = empty_source();
    let files = [
        ("CON.jpg", photo(1)),
        ("NUL.jpg", photo(2)),
        ("aux.png", photo(3)),
        ("NUL", photo(4)),
        ("ordinary.jpg", photo(5)),
    ];
    for (name, bytes) in &files {
        std::fs::write(verbatim(&cli.src()).join(name), bytes).unwrap();
    }
    let import = cli.import();
    eprintln!("reserved names: exit {}\n{}{}", import.code, import.stdout, import.stderr);
    let imported = each_is_itself_or_reported(&cli, &import, &files);
    assert_eq!(imported, 5, "{}", import.stdout);
    cli.run(&["verify", "--full"]).ok();
}

#[cfg(windows)]
#[test]
fn a_file_another_program_holds_is_reported_and_the_rest_are_imported() {
    use std::os::windows::fs::OpenOptionsExt;
    let cli = empty_source();
    cli.write("free-1.jpg", &photo(1));
    cli.write("held.jpg", &photo(2));
    cli.write("free-2.jpg", &photo(3));
    let held = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(cli.src().join("held.jpg"))
        .unwrap();

    let import = cli.import();
    eprintln!("held file: exit {}\n{}{}", import.code, import.stdout, import.stderr);
    assert_eq!(import.code, 1, "a file that could not be read is a problem found");
    assert!(import.stdout.contains("3 files scanned: 2 new assets"), "{}", import.stdout);
    assert!(
        import
            .stdout
            .lines()
            .any(|l| l.starts_with("FAILED ") && l.contains("held.jpg")),
        "{}",
        import.stdout
    );
    cli.run(&["verify", "--full"]).ok();

    // Let go of it, and the same import picks it up.
    drop(held);
    let again = cli.import().ok();
    assert!(again.stdout.contains("1 new assets"), "{}", again.stdout);
    assert_eq!(stored(&cli).len(), 3);
}

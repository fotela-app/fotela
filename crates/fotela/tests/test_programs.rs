//! Each crate's integration tests are one test program (`tests/integration.rs`), and cargo no longer
//! finds the files by itself (`autotests = false`): a file nobody declared would compile into
//! nothing and its tests would never run, silently.

use std::path::Path;

#[test]
fn every_test_file_of_every_crate_is_part_of_a_test_program() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let mut seen = 0;
    for entry in std::fs::read_dir(crates).unwrap() {
        let dir = entry.unwrap().path();
        let cargo = std::fs::read_to_string(dir.join("Cargo.toml")).unwrap_or_default();
        if !cargo.lines().any(|l| l.trim() == "autotests = false") {
            continue;
        }
        let tests = dir.join("tests");
        let integration = std::fs::read_to_string(tests.join("integration.rs")).unwrap();
        for file in std::fs::read_dir(&tests).unwrap() {
            let file = file.unwrap().path();
            if file.extension().is_none_or(|e| e != "rs") {
                continue;
            }
            let stem = file.file_stem().unwrap().to_str().unwrap();
            let declared = integration.lines().any(|l| l.trim() == format!("mod {stem};"));
            let own = cargo.lines().any(|l| l.trim() == format!("path = \"tests/{stem}.rs\""));
            assert!(
                declared || own,
                "{}: neither a module of tests/integration.rs nor a [[test]] of Cargo.toml, so its tests do not run",
                file.display()
            );
            assert!(!(declared && own), "{}: in two test programs", file.display());
            seen += 1;
        }
    }
    // fotela, fotela-core, fotela-store, fotela-media and fotela-raw: about a hundred files.
    assert!(seen > 90, "only {seen} test files seen: is the crates folder where it was?");
}

/// nextest runs what a profile's filter matches and says nothing of a name that matches no test: one
/// renamed would drop out of the run on an encrypted data directory unseen.
#[test]
fn every_test_and_file_the_profiles_name_is_there() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let profiles = std::fs::read_to_string(crates.join("../.config/nextest.toml")).unwrap();
    let source = |file: &str| {
        let of = |package: &str| std::fs::read_to_string(crates.join(package).join(format!("tests/{file}.rs")));
        [of("fotela"), of("fotela-core")].into_iter().flatten().collect::<String>()
    };
    let mut seen = 0;
    for named in profiles.split("test(=").skip(1) {
        let (file, test) = named.split(')').next().unwrap().split_once("::").unwrap();
        if let Some(test) = test.strip_prefix("tests::") {
            let module = std::fs::read_to_string(crates.join(format!("fotela-core/src/{file}.rs"))).unwrap();
            assert!(module.contains(&format!("fn {test}()")), "{file}::tests::{test} is no test");
            continue;
        }
        assert!(source(file).contains(&format!("fn {test}()")), "{file}::{test} is no test");
        seen += 1;
    }
    for files in profiles.split("test(/^(").skip(1) {
        for file in files.split(')').next().unwrap().split('|') {
            assert!(!source(file).is_empty(), "there is no tests/{file}.rs");
            seen += 1;
        }
    }
    assert!(seen > 80, "only {seen} names seen: is the filter written in another way now?");
}

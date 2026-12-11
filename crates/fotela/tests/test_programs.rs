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

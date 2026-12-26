//! Rules about the crate itself: what it may depend on, what a source may do, and that the guide
//! for writing one shows code that is there.

use std::path::Path;

#[test]
fn the_crate_depends_on_the_protocol_and_no_other_crate_of_fotela() {
    let manifest = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml")).unwrap();
    let dependencies: Vec<&str> = manifest
        .lines()
        .map(str::trim)
        .skip_while(|l| *l != "[dependencies]")
        .skip(1)
        .take_while(|l| !l.starts_with('['))
        .collect();
    assert!(
        dependencies.iter().any(|l| l.starts_with("fotela-protocol")),
        "no [dependencies] found"
    );
    for line in dependencies {
        assert!(
            !line.starts_with("fotela-") || line.starts_with("fotela-protocol"),
            "a source is given nothing to write to the library with: {line}"
        );
    }
}

#[test]
fn no_source_writes_a_file_or_opens_a_connection_of_its_own() {
    const WORDS: [&str; 10] = [
        "File::create",
        "fs::write",
        "OpenOptions",
        "remove_file",
        "remove_dir",
        "fs::rename",
        "create_dir",
        "TcpStream",
        "UdpSocket",
        "ureq",
    ];
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut seen = 0;
    for entry in walkdir::WalkDir::new(&src) {
        let path = entry.unwrap().into_path();
        if path.extension().is_none_or(|e| e != "rs") {
            continue;
        }
        let text = std::fs::read_to_string(&path).unwrap();
        // The tests below the code may write their own made-up exports.
        let code = text.split("#[cfg(test)]").next().unwrap_or_default();
        for word in WORDS {
            assert!(!code.contains(word), "{}: has {word}", path.display());
        }
        seen += 1;
    }
    assert!(seen >= 2, "only {seen} source files seen");
}

#[test]
fn the_code_the_guide_shows_is_in_the_crate() {
    let here = Path::new(env!("CARGO_MANIFEST_DIR"));
    let read = |path: &str| std::fs::read_to_string(here.join(path)).unwrap();
    // Without the indentation, which a guide may leave out.
    let plain = |text: &str| text.lines().map(str::trim).collect::<Vec<_>>().join("\n");
    let code = plain(&(read("src/example.rs") + "\n" + &read("src/lib.rs")));
    let guide = plain(&read("../../docs/guides/writing-an-import-source.md"));
    let mut seen = 0;
    for shown in guide.split("```rust\n").skip(1) {
        let shown = shown.split("```").next().unwrap_or_default();
        assert!(code.contains(shown), "the guide shows code that is not there:\n{shown}");
        seen += 1;
    }
    assert!(seen >= 4, "only {seen} pieces of code seen in the guide");
}

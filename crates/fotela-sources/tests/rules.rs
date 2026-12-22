//! Two rules about the crate itself: what it may depend on, and what a source may do.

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

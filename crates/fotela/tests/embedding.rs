//! The build's table of the front end's files (`build/table.rs`).

#[path = "../build/table.rs"]
mod table;

use std::fs;
use std::path::Path;

fn built(dir: &Path) {
    fs::write(dir.join("index.html"), "<html></html>").unwrap();
}

fn asset(dir: &Path, name: &str) {
    fs::create_dir_all(dir.join("assets")).unwrap();
    fs::write(dir.join("assets").join(name), "x").unwrap();
}

fn stand_in(source: &str) {
    assert!(source.contains("pub const BUILT: bool = false;"));
    assert!(source.contains("fotela-page"));
    assert!(source.contains("not built"));
    assert!(source.contains("This fotela was built without its front end."));
    assert!(
        source.contains("npm ci --ignore-scripts and npm run build in the web folder of the source, then build fotela again.")
    );
    assert!(source.contains("= &[];"));
    assert!(!source.contains("include_bytes"));
}

#[test]
fn a_missing_folder_gives_the_stand_in_page() {
    let dir = tempfile::tempdir().unwrap();
    stand_in(&table::decide(&dir.path().join("none"), false).unwrap());
}

#[test]
fn an_empty_folder_gives_the_stand_in_page() {
    let dir = tempfile::tempdir().unwrap();
    stand_in(&table::decide(dir.path(), false).unwrap());
}

#[test]
fn a_required_front_end_that_is_missing_fails_naming_the_folder_and_the_commands() {
    let dir = tempfile::tempdir().unwrap();
    let message = table::decide(dir.path(), true).unwrap_err();
    assert!(message.contains(&dir.path().display().to_string()), "{message}");
    assert!(message.contains("npm ci --ignore-scripts"), "{message}");
    assert!(message.contains("npm run build"), "{message}");
    assert!(message.contains("FOTELA_REQUIRE_WEB"), "{message}");
}

#[test]
fn a_required_front_end_that_is_there_is_embedded() {
    let dir = tempfile::tempdir().unwrap();
    built(dir.path());
    assert!(table::decide(dir.path(), true).unwrap().contains("BUILT: bool = true"));
}

#[test]
fn a_folder_with_a_document_and_two_assets_lists_both_in_order_with_their_types() {
    let dir = tempfile::tempdir().unwrap();
    built(dir.path());
    asset(dir.path(), "z.css");
    asset(dir.path(), "a-1_b.js");
    let source = table::decide(dir.path(), false).unwrap();
    assert!(source.contains("pub const BUILT: bool = true;"));
    assert!(source.contains("pub static DOCUMENT: &[u8] = include_bytes!("));
    assert!(source.contains("pub static ASSETS: &[(&str, &str, &[u8])] = &["));
    let js = source
        .find("(\"a-1_b.js\", \"text/javascript; charset=utf-8\", include_bytes!(")
        .expect("js entry");
    let css = source
        .find("(\"z.css\", \"text/css; charset=utf-8\", include_bytes!(")
        .expect("css entry");
    assert!(js < css);
}

#[test]
fn every_known_extension_has_its_content_type() {
    let dir = tempfile::tempdir().unwrap();
    built(dir.path());
    let known = [
        ("a.js", "text/javascript; charset=utf-8"),
        ("a.css", "text/css; charset=utf-8"),
        ("a.txt", "text/plain; charset=utf-8"),
        ("a.svg", "image/svg+xml"),
        ("a.png", "image/png"),
        ("a.webp", "image/webp"),
        ("a.ico", "image/x-icon"),
    ];
    for (name, _) in known {
        asset(dir.path(), name);
    }
    let page = table::read(dir.path()).unwrap().unwrap();
    assert_eq!(page.assets.len(), known.len());
    for (name, content_type) in known {
        let file = page.assets.iter().find(|f| f.name == name).unwrap();
        assert_eq!(file.content_type, content_type);
    }
}

#[test]
fn an_unknown_extension_is_refused_by_name() {
    let dir = tempfile::tempdir().unwrap();
    built(dir.path());
    asset(dir.path(), "font.woff2");
    let message = table::read(dir.path()).err().unwrap();
    assert!(message.contains("font.woff2"), "{message}");
}

#[test]
fn a_stray_file_beside_the_document_is_refused_by_name() {
    let dir = tempfile::tempdir().unwrap();
    built(dir.path());
    fs::write(dir.path().join("stray.js"), "x").unwrap();
    let message = table::read(dir.path()).err().unwrap();
    assert!(message.contains("stray.js"), "{message}");
}

#[test]
fn a_folder_inside_assets_is_refused_by_name() {
    let dir = tempfile::tempdir().unwrap();
    built(dir.path());
    fs::create_dir_all(dir.path().join("assets").join("sub")).unwrap();
    let message = table::read(dir.path()).err().unwrap();
    assert!(message.contains("sub"), "{message}");
}

#[test]
fn a_name_with_a_space_is_refused_by_name() {
    let dir = tempfile::tempdir().unwrap();
    built(dir.path());
    asset(dir.path(), "my file.js");
    let message = table::read(dir.path()).err().unwrap();
    assert!(message.contains("my file.js"), "{message}");
}

#[test]
fn a_dot_file_is_ignored() {
    let dir = tempfile::tempdir().unwrap();
    built(dir.path());
    fs::write(dir.path().join(".gitignore"), "*").unwrap();
    asset(dir.path(), ".hidden");
    asset(dir.path(), "a.js");
    let page = table::read(dir.path()).unwrap().unwrap();
    assert_eq!(page.assets.len(), 1);
    assert_eq!(page.assets[0].name, "a.js");
}

#[test]
fn a_path_with_a_backslash_and_a_quote_comes_out_as_a_valid_rust_string() {
    let path = std::path::PathBuf::from("C:\\web\\\"dist\"\\index.html");
    let page = table::Page {
        document: path.clone(),
        assets: vec![table::File {
            name: "a.js".into(),
            content_type: "text/javascript; charset=utf-8",
            path: path.clone(),
        }],
    };
    let source = table::module(Some(&page));
    let written = format!("{:?}", std::path::absolute(&path).unwrap_or(path));
    assert!(source.contains(&format!("include_bytes!({written})")), "{source}");
    assert_eq!(source.matches(&written).count(), 2);
}

#[test]
fn a_missing_guests_page_gives_its_own_stand_in_under_its_own_names() {
    let dir = tempfile::tempdir().unwrap();
    let source = table::decide_as(&dir.path().join("none"), false, &table::GUEST).unwrap();
    assert!(source.contains("pub const GUEST_BUILT: bool = false;"), "{source}");
    assert!(source.contains("This fotela was built without its guest page."), "{source}");
    assert!(
        source.contains("pub static GUEST_ASSETS: &[(&str, &str, &[u8])] = &[];"),
        "{source}"
    );
    assert!(!source.contains("pub const BUILT"), "{source}");
}

#[test]
fn a_required_guests_page_that_is_missing_fails_naming_its_document() {
    let dir = tempfile::tempdir().unwrap();
    built(dir.path());
    let message = table::decide_as(dir.path(), true, &table::GUEST).unwrap_err();
    assert!(message.contains("guest.html"), "{message}");
}

#[test]
fn a_guests_page_is_embedded_from_its_own_document_and_a_page_document_beside_it_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("guest.html"), "<html></html>").unwrap();
    asset(dir.path(), "guest-12345678.js");
    let source = table::decide_as(dir.path(), true, &table::GUEST).unwrap();
    assert!(source.contains("pub const GUEST_BUILT: bool = true;"), "{source}");
    assert!(source.contains("\"guest-12345678.js\""), "{source}");
    built(dir.path());
    let message = table::decide_as(dir.path(), false, &table::GUEST).err().unwrap();
    assert!(message.contains("index.html"), "{message}");
}

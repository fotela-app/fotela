//! Writes `$OUT_DIR/page.rs`: the front end's files, embedded, or a stand-in
//! page when it has not been built.

use std::path::PathBuf;

#[path = "build/table.rs"]
mod table;

fn main() {
    println!("cargo:rerun-if-env-changed=FOTELA_WEB_DIST");
    println!("cargo:rerun-if-env-changed=FOTELA_REQUIRE_WEB");
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=build/table.rs");
    let manifest = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let (dist, watch) = match std::env::var_os("FOTELA_WEB_DIST") {
        Some(dir) => (PathBuf::from(&dir), PathBuf::from(dir)),
        None => (manifest.join("../../web/dist/page"), manifest.join("../../web/dist")),
    };
    println!("cargo:rerun-if-changed={}", watch.display());
    let required = std::env::var("FOTELA_REQUIRE_WEB").is_ok_and(|v| v == "1");
    match table::decide(&dist, required) {
        Ok(source) => {
            let out = PathBuf::from(std::env::var_os("OUT_DIR").expect("OUT_DIR")).join("page.rs");
            std::fs::write(out, source).expect("cannot write page.rs");
        }
        Err(message) => panic!("{message}"),
    }
}

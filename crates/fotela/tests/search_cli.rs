//! `fotela search` with a stand-in helper: what it says and how it exits
//! when search cannot be used. The real helper and pack are exercised by
//! `fotela-core`'s and `fotela-media`'s search tests.

use crate::common::*;
use std::ffi::OsStr;

/// A folder holding a stand-in `fotela-search` that knows EmbeddingGemma 2
/// but has it not installed, and refuses every file given to install.
#[cfg(unix)]
fn stand_in() -> tempfile::TempDir {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let script = r#"#!/bin/sh
case "$1" in
  install) echo "fotela-search: the files given are not every file of a pack this helper knows" >&2; exit 1 ;;
esac
while IFS= read -r request; do
  case "$request" in
    *'"hello"'*) echo '{"helper":"0","pipeline":"p","packs":[{"id":"eg2","name":"EmbeddingGemma 2","family":"eg2","dim":512,"licence":"Apache-2.0","size":10,"identity":"eg2-6fdcc303","installed":false}]}' ;;
    *) echo '{"error":"EmbeddingGemma 2 is not installed"}' ;;
  esac
done
"#;
    let path = dir.path().join("fotela-search");
    std::fs::write(&path, script).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    dir
}

#[cfg(unix)]
#[test]
fn the_command_line_says_why_search_cannot_be_used_and_exits_2_when_asked_to_search() {
    let cli = Cli::new();
    cli.import().ok();
    let folder = stand_in();
    let env: [(&str, &OsStr); 1] = [("FOTELA_SEARCH_DIR", folder.path().as_os_str())];
    let status = cli.run_with(&["search", "status", "--json"], &env).ok().json();
    assert_eq!(status["packs"][0]["id"], "eg2", "{status}");
    assert_eq!(status["packs"][0]["installed"], false, "{status}");
    assert!(status["unavailable"].as_str().unwrap().contains("not installed"), "{status}");
    assert!(status.get("identity").is_none(), "{status}");
    assert_eq!(status["libraries"][0]["library"], "family", "{status}");
    assert!(status["libraries"][0]["total"].as_u64().unwrap() > 0, "{status}");
    for args in [
        &["search", "index", "--library", "family"][..],
        &["search", "query", "--library", "family", "a dog"][..],
        &["search", "install", "/nowhere/words.f32"][..],
    ] {
        let run = cli.run_with(args, &env);
        assert_eq!(run.code, 2, "{args:?}: {}", run.stderr);
    }
    let refused = cli.run_with(&["search", "install", "/nowhere/words.f32"], &env);
    assert!(refused.stderr.contains("not every file of a pack"), "{}", refused.stderr);
    // No helper at all: status still answers.
    let empty = tempfile::tempdir().unwrap();
    let none = cli
        .run_with(
            &["search", "status", "--json"],
            &[("FOTELA_SEARCH_DIR", empty.path().as_os_str())],
        )
        .ok()
        .json();
    assert!(none["unavailable"].as_str().is_some(), "{none}");
    let cleared = cli.run(&["search", "clear", "--library", "family", "--json"]).ok().json();
    assert_eq!(cleared["removed"], 0, "{cleared}");
}

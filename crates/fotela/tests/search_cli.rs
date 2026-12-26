//! `fotela search` with a stand-in helper: what it says and how it exits
//! when search cannot be used. The real helper and pack are exercised by
//! `fotela-core`'s and `fotela-media`'s search tests.

use crate::common::*;
use std::ffi::OsStr;

/// A folder holding a stand-in `fotela-search` that knows EmbeddingGemma 2
/// but has it not installed, and refuses every file given to install.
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

/// A stand-in on a computer with so much memory, which installs EmbeddingGemma 2 from any file and
/// writes that it did to `installed.log`.
fn with_memory(bytes: u64, installed: bool) -> tempfile::TempDir {
    let dir = stand_in();
    let path = dir.path().join("fotela-search");
    let script = std::fs::read_to_string(&path).unwrap();
    let changed = script
        .replace(
            r#"echo "fotela-search: the files given are not every file of a pack this helper knows" >&2; exit 1"#,
            r#"echo done >> "$(dirname "$0")/installed.log"; echo '{"installed":"eg2","identity":"eg2-6fdcc303"}'; exit 0"#,
        )
        .replace(r#""pipeline":"p","#, &format!(r#""pipeline":"p","memory":{bytes},"#))
        .replace(
            r#""installed":false}"#,
            &format!(r#""installed":{installed},"files":["words.f32","notice.txt"]}}"#),
        );
    assert_ne!(changed, script);
    std::fs::write(&path, changed).unwrap();
    dir
}

const TOO_SMALL: &str = "EmbeddingGemma 2 needs at least 4 GB of memory, and the computer search runs on has 2.0 GB";

#[test]
fn search_install_refuses_a_computer_below_the_minimum() {
    let cli = Cli::new();
    cli.import().ok();
    let install = |folder: &tempfile::TempDir| {
        let env: [(&str, &OsStr); 1] = [("FOTELA_SEARCH_DIR", folder.path().as_os_str())];
        cli.run_with(&["search", "install", "a/words.f32", "a/notice.txt"], &env)
    };
    let small = with_memory(2 << 30, false);
    let refused = install(&small);
    assert_eq!(refused.code, 2, "{}", refused.stderr);
    assert!(refused.stderr.contains(TOO_SMALL), "{}", refused.stderr);
    assert!(!small.path().join("installed.log").exists(), "nothing was copied");
    // One sold with 4 GB says 3.7.
    let enough = with_memory(3_972_844_748, false);
    install(&enough).ok();
    assert!(enough.path().join("installed.log").exists());
}

#[test]
fn search_index_does_not_begin_with_a_model_below_its_minimum() {
    let cli = Cli::new();
    cli.import().ok();
    let small = with_memory(2 << 30, true);
    let env: [(&str, &OsStr); 1] = [("FOTELA_SEARCH_DIR", small.path().as_os_str())];
    let refused = cli.run_with(&["search", "index", "--library", "family"], &env);
    assert_eq!(refused.code, 2, "{}", refused.stderr);
    assert!(refused.stderr.contains(TOO_SMALL), "{}", refused.stderr);
}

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

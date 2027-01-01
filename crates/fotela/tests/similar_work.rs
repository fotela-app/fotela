//! The background search for similar photos: its settings, its speed and what it waits for.

use crate::common::*;
use serde_json::{Value, json};
use std::ffi::OsStr;

const SETTINGS: &str = "/api/admin/similar";
const PASSWORD: &str = "correct horse";

fn library() -> Cli {
    let cli = Cli::new();
    cli.import().ok();
    cli
}

fn text(reply: &Reply) -> String {
    String::from_utf8_lossy(&reply.body).into_owned()
}

#[track_caller]
fn get_ok(server: &Server, cookie: &str) -> Value {
    let reply = server.request(SETTINGS, &[("Cookie", cookie)]);
    assert_eq!(reply.status, 200, "{}", text(&reply));
    reply.json()
}

#[track_caller]
fn post_ok(server: &Server, path: &str, body: Value, cookie: &str) -> Value {
    let reply = server.post(path, &body.to_string(), &[("Cookie", cookie)]);
    assert_eq!(reply.status, 200, "{body}: {}", text(&reply));
    reply.json()
}

/// The answer without the libraries: what was chosen.
fn chosen(answer: &Value) -> Value {
    let mut answer = answer.clone();
    answer.as_object_mut().unwrap().remove("libraries");
    answer.as_object_mut().unwrap().remove("has_external");
    answer
}

fn settings_file(cli: &Cli) -> Value {
    serde_json::from_slice(&std::fs::read(cli.data().join("db/models/settings.json")).unwrap()).unwrap()
}

#[test]
fn nobody_was_asked_until_an_administrator_answers() {
    let cli = library();
    let server = Server::start(&cli);
    let anna = server.setup("anna", "Anna", PASSWORD);
    let before = get_ok(&server, &anna);
    assert_eq!(
        chosen(&before),
        json!({ "asked": false, "on": false, "speed": "low", "external": false })
    );
    assert_eq!(before["has_external"], false);
    let libraries = before["libraries"].as_array().unwrap();
    assert_eq!(libraries.len(), 1, "{before}");
    assert_eq!(libraries[0]["slug"], "family");
    assert_eq!(libraries[0]["external"], false);
    assert!(libraries[0]["state"]["state"].is_string(), "{before}");

    let after = post_ok(&server, SETTINGS, json!({ "on": true }), &anna);
    let expected = json!({ "asked": true, "on": true, "speed": "low", "external": false });
    assert_eq!(chosen(&after), expected);
    assert_eq!(chosen(&get_ok(&server, &anna)), expected);
}

#[test]
fn the_speed_outlives_a_restart() {
    let cli = library();
    let server = Server::start(&cli);
    let anna = server.setup("anna", "Anna", PASSWORD);
    post_ok(
        &server,
        SETTINGS,
        json!({ "on": true, "speed": "full", "external": true }),
        &anna,
    );
    // One key: the others stay.
    post_ok(&server, SETTINGS, json!({ "speed": "normal" }), &anna);
    drop(server);
    let server = Server::start(&cli);
    let anna = server.login("anna", PASSWORD);
    assert_eq!(
        chosen(&get_ok(&server, &anna)),
        json!({ "asked": true, "on": true, "speed": "normal", "external": true })
    );
}

#[test]
fn the_speed_is_kept_without_search_set_up() {
    let cli = library();
    let none = tempfile::tempdir().unwrap();
    let env: [(&str, &OsStr); 1] = [("FOTELA_SEARCH_DIR", none.path().as_os_str())];
    let server = Server::start_plain(&cli, &env).0;
    let anna = server.setup("anna", "Anna", PASSWORD);
    post_ok(&server, SETTINGS, json!({ "speed": "paused" }), &anna);
    assert_eq!(
        settings_file(&cli)["similar"],
        json!({ "on": false, "speed": "paused", "external": false })
    );
    drop(server);
    let server = Server::start_plain(&cli, &env).0;
    let anna = server.login("anna", PASSWORD);
    assert_eq!(get_ok(&server, &anna)["speed"], "paused");
}

#[test]
fn other_settings_there_are_kept() {
    let cli = library();
    let folder = cli.data().join("db/models");
    std::fs::create_dir_all(&folder).unwrap();
    // A speed of a later build: as if nobody had answered, and kept until somebody does.
    let written = json!({ "later": { "a": 1 }, "similar": { "on": true, "speed": "warp", "external": false, "later": 2 } });
    std::fs::write(folder.join("settings.json"), written.to_string()).unwrap();
    let server = Server::start(&cli);
    let anna = server.setup("anna", "Anna", PASSWORD);
    assert_eq!(get_ok(&server, &anna)["asked"], false);
    post_ok(&server, "/api/admin/search/indexing", json!({ "speed": "normal" }), &anna);
    let file = settings_file(&cli);
    assert_eq!(file["similar"], written["similar"]);
    assert_eq!(file["later"], written["later"]);

    post_ok(&server, SETTINGS, json!({ "on": true }), &anna);
    let file = settings_file(&cli);
    assert_eq!(
        file["similar"],
        json!({ "on": true, "speed": "low", "external": false, "later": 2 })
    );
    assert_eq!(file["later"], written["later"]);
    assert_eq!(file["speed"], "normal");
}

#[test]
fn a_change_of_search_keeps_the_settings_of_duplicates() {
    let cli = library();
    let server = Server::start(&cli);
    let anna = server.setup("anna", "Anna", PASSWORD);
    let choice = json!({ "on": true, "speed": "full", "external": true });
    post_ok(&server, SETTINGS, choice.clone(), &anna);
    post_ok(&server, "/api/admin/search/indexing", json!({ "speed": "paused" }), &anna);
    assert_eq!(settings_file(&cli)["similar"], choice);
    assert_eq!(settings_file(&cli)["speed"], "paused");
    assert_eq!(get_ok(&server, &anna)["speed"], "full");
}

#[test]
fn a_change_of_duplicates_keeps_the_settings_of_search() {
    let cli = library();
    let server = Server::start(&cli);
    let anna = server.setup("anna", "Anna", PASSWORD);
    post_ok(&server, "/api/admin/search/indexing", json!({ "speed": "paused" }), &anna);
    post_ok(&server, SETTINGS, json!({ "on": true, "speed": "full" }), &anna);
    assert_eq!(settings_file(&cli)["speed"], "paused");
    assert_eq!(settings_file(&cli)["similar"]["speed"], "full");
    let search = server.request("/api/admin/search/model", &[("Cookie", &anna)]);
    assert_eq!(search.json()["speed"], "paused", "{}", text(&search));
}

#[test]
fn a_speed_that_is_none_of_the_four_is_refused() {
    let cli = library();
    let server = Server::start(&cli);
    let anna = server.setup("anna", "Anna", PASSWORD);
    for body in [
        r#"{"speed": "warp"}"#,
        r#"{"speed": 1}"#,
        r#"{"on": true, "speed": "Low"}"#,
        r#"{"on": "yes"}"#,
        r#"{"external": null}"#,
        r#"{"on": true, "later": 1}"#,
        "{}",
        "[]",
    ] {
        let reply = server.post(SETTINGS, body, &[("Cookie", &anna)]);
        assert_eq!(reply.status, 400, "{body}: {}", text(&reply));
    }
    assert_eq!(get_ok(&server, &anna)["asked"], false);
    for speed in ["paused", "low", "normal", "full"] {
        assert_eq!(post_ok(&server, SETTINGS, json!({ "speed": speed }), &anna)["speed"], speed);
    }
}

#[cfg(unix)]
#[test]
fn the_settings_cannot_be_changed_while_the_server_is_look_only() {
    let cli = library();
    let config = cli.data().join("config.toml");
    // Where the originals are stays.
    let kept = std::fs::read_to_string(&config).unwrap_or_default();
    let kept = kept.find("[originals]").map_or("", |at| &kept[at..]).to_owned();
    let socket = cli.dir.path().join("op.sock");
    let configure = |look_only: bool| {
        let text = format!("[operator]\nsocket = {socket:?}\nlook_only = {look_only}\n{kept}");
        std::fs::write(&config, text).unwrap();
    };
    configure(false);
    let server = Server::start(&cli);
    let anna = server.setup("anna", "Anna", PASSWORD);
    post_ok(&server, SETTINGS, json!({ "on": true }), &anna);
    configure(true);
    cli.run(&["operator", "reload", "--json"]).ok();
    let file = settings_file(&cli);
    let reply = server.post(SETTINGS, r#"{"on": false}"#, &[("Cookie", &anna)]);
    assert_eq!(
        (reply.status, reply.header("fotela-code")),
        (503, Some("look_only")),
        "{}",
        text(&reply)
    );
    assert_eq!(settings_file(&cli), file);
    assert_eq!(get_ok(&server, &anna)["on"], true);
}

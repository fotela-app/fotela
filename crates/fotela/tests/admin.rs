//! The administrator's account routes of `fotela serve`, against the real binary.

use crate::common;
use common::*;
use std::ffi::OsStr;

const PASSWORD: &str = "correct horse";
const MEMBER_PASSWORD: &str = "battery staple";
const OP_ID: &str = "01JDXM00000000000000000000";
const OPS: &str = "/api/v1/libraries/family/ops";

/// Short password hashes, so that a test does not wait for them.
const TUNED: &str = "batch_files=4,durable=0,segment_max_records=3,password_memory_kib=64,password_passes=1";

fn start(cli: &Cli) -> Server {
    Server::start_plain_args(cli, &[], &[("FOTELA_DEBUG_TUNING", OsStr::new(TUNED))]).0
}

/// A data directory with imported pictures, a running server, and the cookie of the administrator `anna`.
fn started() -> (Cli, Server, String) {
    let cli = Cli::new();
    cli.import().ok();
    let server = start(&cli);
    let cookie = server.setup("anna", "Anna", PASSWORD);
    (cli, server, cookie)
}

/// Like `started`, with a second library `trips` made before the server starts.
fn started_with_trips() -> (Cli, Server, String) {
    let cli = Cli::new();
    cli.import().ok();
    cli.run(&["library", "create", "trips"]).ok();
    let server = start(&cli);
    let cookie = server.setup("anna", "Anna", PASSWORD);
    (cli, server, cookie)
}

fn as_admin(server: &Server, cookie: &str, path: &str, body: &serde_json::Value) -> Reply {
    server.post(path, &body.to_string(), &[("Cookie", cookie)])
}

/// Create the member `login`; returns its account id.
#[track_caller]
fn create_member(server: &Server, cookie: &str, login: &str) -> String {
    let body = serde_json::json!({ "login": login, "name": "Ben", "role": "member", "password": MEMBER_PASSWORD });
    let reply = as_admin(server, cookie, "/api/v1/accounts", &body);
    assert_eq!(reply.status, 201, "{}", String::from_utf8_lossy(&reply.body));
    reply.json()["account"]["account_id"].as_str().unwrap().to_owned()
}

#[track_caller]
fn change(server: &Server, cookie: &str, id: &str, body: serde_json::Value) -> Reply {
    as_admin(server, cookie, &format!("/api/v1/accounts/{id}"), &body)
}

fn with(cookie: &str) -> [(&str, &str); 1] {
    [("Cookie", cookie)]
}

fn accounts_file(cli: &Cli) -> Vec<u8> {
    std::fs::read(cli.data().join("meta/system/accounts.json")).unwrap()
}

/// Every byte of the family library's journal, segment by segment.
fn journal_bytes(cli: &Cli) -> Vec<(String, Vec<u8>)> {
    let dir = cli.data().join("meta/family/journal");
    let mut names: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
        .into_iter()
        .map(|n| {
            let bytes = std::fs::read(dir.join(&n)).unwrap();
            (n, bytes)
        })
        .collect()
}

fn favourite(server: &Server, cookie: &str, asset: &str, op_id: &str) -> Reply {
    let body = format!("{{\"op_id\":\"{op_id}\",\"op\":\"favorite.set\",\"args\":{{\"assets\":[\"{asset}\"],\"value\":true}}}}");
    server.post(OPS, &body, &with(cookie))
}

fn slugs(server: &Server, cookie: &str) -> Vec<String> {
    let reply = server.request("/api/v1/libraries", &with(cookie));
    assert_eq!(reply.status, 200);
    let mut slugs: Vec<String> = reply.json()["libraries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l["slug"].as_str().unwrap().to_owned())
        .collect();
    slugs.sort();
    slugs
}

#[track_caller]
fn is_wrong_login(reply: &Reply) {
    assert_eq!(reply.status, 401, "{}", String::from_utf8_lossy(&reply.body));
    assert_eq!(
        reply.json(),
        serde_json::json!({ "error": "wrong login name or password", "code": "wrong_login" })
    );
}

#[test]
fn an_administrator_lists_accounts_and_the_list_has_no_hash() {
    let (_cli, server, cookie) = started();
    create_member(&server, &cookie, "ben");
    let reply = server.request("/api/v1/accounts", &with(&cookie));
    assert_eq!(reply.status, 200);
    assert_eq!(reply.header("cache-control"), Some("no-store"));
    let text = String::from_utf8(reply.body.clone()).unwrap();
    assert!(!text.contains("argon2") && !text.contains("password"), "{text}");
    let accounts = reply.json()["accounts"].as_array().unwrap().clone();
    let logins: Vec<&str> = accounts.iter().map(|a| a["login"].as_str().unwrap()).collect();
    assert_eq!(logins, ["anna", "ben"]);
    assert_eq!(accounts[0]["role"], "administrator");
    assert_eq!(accounts[1]["role"], "member");
    assert_eq!(accounts[1]["disabled"], false);
    assert_eq!(accounts[1]["grants"], serde_json::json!([]));
}

#[test]
fn an_administrator_creates_a_member_who_can_log_in_and_sees_no_library() {
    let (_cli, server, cookie) = started();
    let body = serde_json::json!({ "login": "ben", "name": "Ben", "role": "member", "password": MEMBER_PASSWORD });
    let reply = as_admin(&server, &cookie, "/api/v1/accounts", &body);
    assert_eq!(reply.status, 201, "{}", String::from_utf8_lossy(&reply.body));
    assert_eq!(reply.header("cache-control"), Some("no-store"));
    let text = String::from_utf8(reply.body.clone()).unwrap();
    assert!(!text.contains("argon2") && !text.contains(MEMBER_PASSWORD), "{text}");
    let account = &reply.json()["account"];
    assert_eq!(account["login"], "ben");
    assert_eq!(account["name"], "Ben");
    assert_eq!(account["role"], "member");
    let member = server.login("ben", MEMBER_PASSWORD);
    let libraries = server.request("/api/v1/libraries", &with(&member));
    assert_eq!(libraries.status, 200);
    assert_eq!(libraries.json(), serde_json::json!({ "libraries": [] }));
}

#[test]
fn a_member_is_refused_the_account_routes_with_403() {
    let (_cli, server, cookie) = started();
    let id = create_member(&server, &cookie, "ben");
    let member = server.login("ben", MEMBER_PASSWORD);
    assert_eq!(server.request("/api/v1/accounts", &with(&member)).status, 403);
    let body = serde_json::json!({ "login": "cy", "name": "Cy", "role": "member", "password": MEMBER_PASSWORD });
    assert_eq!(as_admin(&server, &member, "/api/v1/accounts", &body).status, 403);
    let reply = change(&server, &member, &id, serde_json::json!({ "role": "administrator" }));
    assert_eq!(reply.status, 403);
    let listed = server.request("/api/v1/accounts", &with(&cookie)).json();
    assert_eq!(listed["accounts"].as_array().unwrap().len(), 2);
    assert_eq!(listed["accounts"][1]["role"], "member");
}

#[test]
fn without_a_session_the_account_routes_are_401() {
    let (_cli, server, cookie) = started();
    let id = create_member(&server, &cookie, "ben");
    assert_eq!(server.get("/api/v1/accounts").status, 401);
    let body = serde_json::json!({ "login": "cy", "name": "Cy", "role": "member", "password": MEMBER_PASSWORD });
    assert_eq!(server.post("/api/v1/accounts", &body.to_string(), &[]).status, 401);
    assert_eq!(
        server
            .post(&format!("/api/v1/accounts/{id}"), "{\"disabled\":true}", &[])
            .status,
        401
    );
}

#[test]
fn a_login_name_already_taken_is_409() {
    let (cli, server, cookie) = started();
    create_member(&server, &cookie, "ben");
    let before = accounts_file(&cli);
    for login in ["ben", "BEN", "anna"] {
        let body = serde_json::json!({ "login": login, "name": "Again", "role": "member", "password": MEMBER_PASSWORD });
        let reply = as_admin(&server, &cookie, "/api/v1/accounts", &body);
        assert_eq!(reply.status, 409, "{login}: {}", String::from_utf8_lossy(&reply.body));
        assert_eq!(
            reply.json(),
            serde_json::json!({ "error": "that login name is taken", "code": "login_taken" })
        );
    }
    assert_eq!(accounts_file(&cli), before);
}

#[test]
fn a_grant_lets_a_member_see_that_library_and_no_other() {
    let (_cli, server, cookie) = started_with_trips();
    let id = create_member(&server, &cookie, "ben");
    let member = server.login("ben", MEMBER_PASSWORD);
    let grants = serde_json::json!({ "grants": [{ "library": "family", "level": "reader" }] });
    let reply = change(&server, &cookie, &id, grants);
    assert_eq!(reply.status, 200, "{}", String::from_utf8_lossy(&reply.body));
    assert_eq!(
        reply.json()["account"]["grants"],
        serde_json::json!([{ "library": "family", "level": "reader" }])
    );
    assert_eq!(slugs(&server, &member), ["family"]);
    assert_eq!(
        server.request("/api/v1/libraries/family/timeline", &with(&member)).status,
        200
    );
    assert_eq!(server.request("/api/v1/libraries/trips/timeline", &with(&member)).status, 404);
}

#[test]
fn a_reader_cannot_record_an_operation_and_a_writer_can() {
    let (cli, server, cookie) = started();
    let id = create_member(&server, &cookie, "ben");
    let member = server.login("ben", MEMBER_PASSWORD);
    let asset = cli.assets()[0].0.clone();
    let reader = serde_json::json!({ "grants": [{ "library": "family", "level": "reader" }] });
    assert_eq!(change(&server, &cookie, &id, reader).status, 200);
    let before = journal_bytes(&cli);
    let refused = favourite(&server, &member, &asset, OP_ID);
    assert_eq!(refused.status, 403, "{}", String::from_utf8_lossy(&refused.body));
    assert_eq!(journal_bytes(&cli), before);
    let writer = serde_json::json!({ "grants": [{ "library": "family", "level": "writer" }] });
    assert_eq!(change(&server, &cookie, &id, writer).status, 200);
    let allowed = favourite(&server, &member, &asset, OP_ID);
    assert_eq!(allowed.status, 200, "{}", String::from_utf8_lossy(&allowed.body));
    assert_ne!(journal_bytes(&cli), before);
}

#[test]
fn replacing_grants_with_an_empty_list_takes_every_library_away() {
    let (_cli, server, cookie) = started_with_trips();
    let id = create_member(&server, &cookie, "ben");
    let member = server.login("ben", MEMBER_PASSWORD);
    let both = serde_json::json!({ "grants": [
        { "library": "family", "level": "owner" }, { "library": "trips", "level": "reader" } ] });
    assert_eq!(change(&server, &cookie, &id, both).status, 200);
    assert_eq!(slugs(&server, &member), ["family", "trips"]);
    let reply = change(&server, &cookie, &id, serde_json::json!({ "grants": [] }));
    assert_eq!(reply.status, 200);
    assert_eq!(reply.json()["account"]["grants"], serde_json::json!([]));
    assert!(slugs(&server, &member).is_empty());
    assert_eq!(
        server.request("/api/v1/libraries/family/timeline", &with(&member)).status,
        404
    );
}

#[test]
fn a_grant_on_a_library_that_does_not_exist_is_400_and_changes_nothing() {
    let (cli, server, cookie) = started();
    let id = create_member(&server, &cookie, "ben");
    let before = accounts_file(&cli);
    let body = serde_json::json!({ "name": "Renamed", "grants": [{ "library": "nowhere", "level": "reader" }] });
    let reply = change(&server, &cookie, &id, body);
    assert_eq!(reply.status, 400, "{}", String::from_utf8_lossy(&reply.body));
    assert_eq!(
        reply.json(),
        serde_json::json!({ "error": "no library \"nowhere\"", "code": "bad_request" })
    );
    assert_eq!(accounts_file(&cli), before);
    let listed = server.request("/api/v1/accounts", &with(&cookie)).json();
    assert_eq!(listed["accounts"][1]["name"], "Ben");
}

#[test]
fn disabling_an_account_ends_its_sessions_and_it_cannot_log_in() {
    let (_cli, server, cookie) = started();
    let id = create_member(&server, &cookie, "ben");
    let member = server.login("ben", MEMBER_PASSWORD);
    assert_eq!(server.request("/api/v1/libraries", &with(&member)).status, 200);
    let reply = change(&server, &cookie, &id, serde_json::json!({ "disabled": true }));
    assert_eq!(reply.status, 200);
    assert_eq!(reply.json()["account"]["disabled"], true);
    assert_eq!(server.request("/api/v1/libraries", &with(&member)).status, 401);
    let body = serde_json::json!({ "login": "ben", "password": MEMBER_PASSWORD }).to_string();
    is_wrong_login(&server.post("/api/v1/session", &body, &[]));
    let wrong = serde_json::json!({ "login": "ben", "password": "not the password" }).to_string();
    is_wrong_login(&server.post("/api/v1/session", &wrong, &[]));
}

#[test]
fn resetting_a_password_ends_that_accounts_sessions() {
    let (_cli, server, cookie) = started();
    let id = create_member(&server, &cookie, "ben");
    let member = server.login("ben", MEMBER_PASSWORD);
    let other = server.login("ben", MEMBER_PASSWORD);
    let reply = change(
        &server,
        &cookie,
        &id,
        serde_json::json!({ "password": "a new password", "current": PASSWORD }),
    );
    assert_eq!(reply.status, 200, "{}", String::from_utf8_lossy(&reply.body));
    let text = String::from_utf8(reply.body.clone()).unwrap();
    assert!(!text.contains("a new password") && !text.contains("argon2"), "{text}");
    assert_eq!(server.request("/api/v1/libraries", &with(&member)).status, 401);
    assert_eq!(server.request("/api/v1/libraries", &with(&other)).status, 401);
    let old = serde_json::json!({ "login": "ben", "password": MEMBER_PASSWORD }).to_string();
    is_wrong_login(&server.post("/api/v1/session", &old, &[]));
    let fresh = server.login("ben", "a new password");
    assert_eq!(server.request("/api/v1/libraries", &with(&fresh)).status, 200);
    // The administrator's own session is not touched.
    assert_eq!(server.request("/api/v1/accounts", &with(&cookie)).status, 200);
}

#[test]
fn renaming_an_account_keeps_its_sessions() {
    let (_cli, server, cookie) = started();
    let id = create_member(&server, &cookie, "ben");
    let member = server.login("ben", MEMBER_PASSWORD);
    let reply = change(&server, &cookie, &id, serde_json::json!({ "name": "Benjamin" }));
    assert_eq!(reply.status, 200);
    assert_eq!(reply.json()["account"]["name"], "Benjamin");
    assert_eq!(server.request("/api/v1/libraries", &with(&member)).status, 200);
    let session = server.request("/api/v1/session", &with(&member)).json();
    assert_eq!(session["account"]["name"], "Benjamin");
}

#[test]
fn the_last_administrator_cannot_be_disabled_or_made_a_member() {
    let (cli, server, cookie) = started();
    let id = {
        let listed = server.request("/api/v1/accounts", &with(&cookie)).json();
        listed["accounts"][0]["account_id"].as_str().unwrap().to_owned()
    };
    let before = accounts_file(&cli);
    for body in [
        serde_json::json!({ "disabled": true }),
        serde_json::json!({ "role": "member" }),
    ] {
        let reply = change(&server, &cookie, &id, body.clone());
        assert_eq!(reply.status, 409, "{body}: {}", String::from_utf8_lossy(&reply.body));
        assert_eq!(accounts_file(&cli), before, "{body}");
    }
    assert_eq!(server.request("/api/v1/accounts", &with(&cookie)).status, 200);
}

#[test]
fn a_member_made_administrator_can_use_the_account_routes_at_once() {
    let (_cli, server, cookie) = started();
    let id = create_member(&server, &cookie, "ben");
    let member = server.login("ben", MEMBER_PASSWORD);
    assert_eq!(server.request("/api/v1/accounts", &with(&member)).status, 403);
    let body = serde_json::json!({ "role": "administrator", "current": PASSWORD });
    let reply = change(&server, &cookie, &id, body);
    assert_eq!(reply.status, 200);
    assert_eq!(server.request("/api/v1/accounts", &with(&member)).status, 200);
}

#[test]
fn an_account_id_that_is_not_one_is_404() {
    let (cli, server, cookie) = started();
    let before = accounts_file(&cli);
    for id in ["nonsense", "01JDXM00000000000000000000"] {
        let reply = change(&server, &cookie, id, serde_json::json!({ "name": "Nobody" }));
        assert_eq!(reply.status, 404, "{id}");
    }
    let reply = change(&server, &cookie, "nonsense", serde_json::json!({}));
    assert_eq!(reply.status, 404);
    assert_eq!(
        reply.json(),
        serde_json::json!({ "error": "no such account", "code": "not_found" })
    );
    assert_eq!(accounts_file(&cli), before);
}

#[test]
fn a_body_that_is_not_what_the_route_expects_is_400_and_changes_nothing() {
    let (cli, server, cookie) = started();
    let id = create_member(&server, &cookie, "ben");
    let before = accounts_file(&cli);
    let bodies = [
        "{\"name\":\"X\",\"extra\":1}",
        "{\"disabled\":\"yes\"}",
        "{\"role\":\"owner\"}",
        "{\"name\":7}",
        "{\"password\":7}",
        "{\"grants\":[{\"library\":\"family\",\"level\":\"god\"}]}",
        "{\"grants\":[{\"library\":\"family\"}]}",
        "{\"grants\":[{\"library\":\"family\",\"level\":\"reader\",\"x\":1}]}",
        "{\"grants\":\"family\"}",
        "[]",
        "not json",
    ];
    for body in bodies {
        let reply = server.post(&format!("/api/v1/accounts/{id}"), body, &with(&cookie));
        assert_eq!(reply.status, 400, "{body}: {}", String::from_utf8_lossy(&reply.body));
        assert_eq!(accounts_file(&cli), before, "{body}");
    }
    let creating = [
        "{\"login\":\"cy\",\"name\":\"Cy\",\"role\":\"member\"}",
        "{\"login\":\"cy\",\"name\":\"Cy\",\"role\":\"owner\",\"password\":\"long enough\"}",
        "{\"login\":\"cy\",\"name\":\"Cy\",\"role\":\"member\",\"password\":\"long enough\",\"extra\":1}",
        "{\"login\":\"cy\",\"name\":\"Cy\",\"role\":\"member\",\"password\":\"short\"}",
        "not json",
    ];
    for body in creating {
        let reply = server.post("/api/v1/accounts", body, &with(&cookie));
        assert_eq!(reply.status, 400, "{body}: {}", String::from_utf8_lossy(&reply.body));
        assert_eq!(accounts_file(&cli), before, "{body}");
    }
}

#[test]
fn a_change_survives_a_restart() {
    let (cli, server, cookie) = started();
    let id = create_member(&server, &cookie, "ben");
    let grants = serde_json::json!({ "grants": [{ "library": "family", "level": "writer" }], "name": "Benjamin" });
    assert_eq!(change(&server, &cookie, &id, grants).status, 200);
    drop(server);
    let server = start(&cli);
    let member = server.login("ben", MEMBER_PASSWORD);
    assert_eq!(slugs(&server, &member), ["family"]);
    let session = server.request("/api/v1/session", &with(&member)).json();
    assert_eq!(session["account"]["name"], "Benjamin");
}

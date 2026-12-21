//! Logging a device in with the password, listing and revoking devices, against the real binary.

use crate::common;
use common::*;
use serde_json::{Value, json};
use std::ffi::OsStr;

const ANNA: &str = "anna's long password";
const BEN: &str = "ben's long password";
const ERROR_TEXT: &str = "wrong login name or password";
const GHOST: &str = "01JDXK3M8Q4T7W2N5R9B6C0FHZ";
const JSON: (&str, &str) = ("Content-Type", "application/json");

/// Three failures lock a pair for ten minutes; nothing is delayed before that.
const LOCKING: &str = "password_memory_kib=64,password_passes=1,login_lock_after=3,login_delay_after=100,login_lock_ms=600000";

/// A data directory with the administrator `anna` and the member `ben`.
fn people() -> Cli {
    let cli = Cli::new();
    create_account(&cli, "anna", ANNA, true);
    create_account(&cli, "ben", BEN, false);
    cli
}

fn create_account(cli: &Cli, login: &str, password: &str, admin: bool) {
    let mut args = vec!["account", "create", login];
    if admin {
        args.push("--admin");
    }
    cli.run_with_input(&args, &format!("{password}\n")).ok();
}

/// The account id of `login`; asks the command line, so no server may run.
fn id_of(cli: &Cli, login: &str) -> String {
    let listed = cli.run(&["account", "list", "--json"]).ok().json();
    listed["accounts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["login"] == login)
        .unwrap()["account_id"]
        .as_str()
        .unwrap()
        .to_owned()
}

fn text(reply: &Reply) -> String {
    String::from_utf8_lossy(&reply.body).into_owned()
}

fn without_date(reply: &Reply) -> Vec<(String, String)> {
    let mut headers: Vec<(String, String)> = reply.headers.iter().filter(|(n, _)| n != "date").cloned().collect();
    headers.sort();
    headers
}

/// A device login as an app sends it, answered whatever the status.
fn log_in_device(server: &Server, login: &str, password: &str, name: &str) -> Reply {
    let body = json!({ "login": login, "password": password, "name": name }).to_string();
    server.bare("POST", "/api/v1/devices", &[], Some(&body))
}

/// A page login with the password; the same pair as `log_in_device` for the throttle.
fn log_in_page(server: &Server, login: &str, password: &str) -> Reply {
    let body = json!({ "login": login, "password": password }).to_string();
    server.post("/api/v1/session", &body, &[])
}

fn bearer(token: &str) -> String {
    format!("Bearer {token}")
}

/// A request with a token and nothing else: it must say it sends JSON, as a change does.
fn by_token(server: &Server, method: &str, path: &str, token: &str) -> Reply {
    let authorization = bearer(token);
    server.bare(method, path, &[("Authorization", authorization.as_str()), JSON], None)
}

fn by_cookie(server: &Server, method: &str, path: &str, cookie: &str) -> Reply {
    if method == "GET" {
        server.request(path, &[("Cookie", cookie)])
    } else {
        server.change(method, path, "", &[("Cookie", cookie)])
    }
}

fn devices_of(reply: &Reply) -> Vec<Value> {
    assert_eq!(reply.status, 200, "{}", text(reply));
    reply.json()["devices"].as_array().unwrap().clone()
}

fn ids_of(reply: &Reply) -> Vec<String> {
    devices_of(reply)
        .iter()
        .map(|d| d["device_id"].as_str().unwrap().to_owned())
        .collect()
}

#[track_caller]
fn is_wrong_login(reply: &Reply, what: &str) {
    assert_eq!(reply.status, 401, "{what}: {}", text(reply));
    assert_eq!(reply.json(), json!({ "error": ERROR_TEXT, "code": "wrong_login" }), "{what}");
    assert!(reply.header("set-cookie").is_none(), "{what}");
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty() && haystack.windows(needle.len()).any(|w| w == needle)
}

#[test]
fn a_device_logs_in_with_the_password_and_its_token_is_the_account() {
    let cli = people();
    let server = Server::start(&cli);
    let reply = log_in_device(&server, "anna", ANNA, "  Anna's phone  ");
    assert_eq!(reply.status, 201, "{}", text(&reply));
    assert_eq!(reply.header("cache-control"), Some("no-store"));
    let said = reply.json();
    let token = said["token"].as_str().unwrap();
    assert!(token.starts_with("fd1_") && token.len() == 4 + 64, "{token}");
    assert_eq!(said["account"]["login"], "anna");
    assert_eq!(said["account"]["role"], "administrator");
    assert!(said["account"].get("password").is_none());
    let id = said["device_id"].as_str().unwrap();

    // The token is the account: the administrator's route answers, and the session says who.
    assert_eq!(by_token(&server, "GET", "/api/v1/accounts", token).status, 200);
    let who = by_token(&server, "GET", "/api/v1/session", token).json();
    assert_eq!(who["account"]["login"], "anna");
    // Without it nobody gets in.
    assert_eq!(server.get("/api/v1/libraries").status, 401);
    // The name is kept trimmed, and the list says whose it is.
    let listed = devices_of(&by_token(&server, "GET", "/api/v1/devices", token));
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0]["device_id"], id);
    assert_eq!(listed[0]["name"], "Anna's phone");
}

#[test]
fn the_token_still_works_after_the_server_restarts() {
    let cli = people();
    let (token, id) = {
        let server = Server::start(&cli);
        let (token, id) = server.device_login("anna", ANNA, "phone");
        assert_eq!(by_token(&server, "GET", "/api/v1/libraries", &token).status, 200);
        (token, id)
    };
    let server = Server::start(&cli);
    assert_eq!(by_token(&server, "GET", "/api/v1/libraries", &token).status, 200);
    assert_eq!(ids_of(&by_token(&server, "GET", "/api/v1/devices", &token)), vec![id]);
    assert_eq!(server.get("/api/v1/libraries").status, 401);
}

#[test]
fn a_wrong_password_an_unknown_login_and_a_disabled_account_get_the_same_401_and_no_device() {
    let cli = people();
    let ben = id_of(&cli, "ben");
    let server = Server::start(&cli);
    let anna = server.login("anna", ANNA);
    let disabled = server.post(
        &format!("/api/v1/accounts/{ben}"),
        "{\"disabled\":true}",
        &[("Cookie", &anna)],
    );
    assert_eq!(disabled.status, 200, "{}", text(&disabled));

    let wrong = log_in_device(&server, "anna", "not her password", "phone");
    let unknown = log_in_device(&server, "nobody", "not a password", "phone");
    let off = log_in_device(&server, "ben", BEN, "phone");
    is_wrong_login(&wrong, "a wrong password");
    is_wrong_login(&unknown, "an unknown login");
    is_wrong_login(&off, "the right password of a disabled account");
    assert_eq!(unknown.body, wrong.body);
    assert_eq!(off.body, wrong.body);
    assert_eq!(without_date(&unknown), without_date(&wrong));
    assert_eq!(without_date(&off), without_date(&wrong));
    assert_eq!(
        devices_of(&by_cookie(&server, "GET", "/api/v1/devices", &anna)),
        Vec::<Value>::new()
    );
    drop(server);
    assert!(!cli.run(&["account", "list"]).ok().stdout.is_empty());
}

#[test]
fn the_device_route_and_the_login_route_share_one_count_of_failures() {
    let cli = people();
    let (server, _) = Server::start_plain_args(&cli, &[], &[("FOTELA_DEBUG_TUNING", OsStr::new(LOCKING))]);
    is_wrong_login(&log_in_page(&server, "anna", "wrong one"), "page, first");
    is_wrong_login(&log_in_page(&server, "anna", "wrong two"), "page, second");
    is_wrong_login(&log_in_device(&server, "anna", "wrong three", "phone"), "device, third");
    // The pair is locked now, for the right password too, on either route.
    let on_page = log_in_page(&server, "anna", ANNA);
    assert_eq!(on_page.status, 429, "{}", text(&on_page));
    assert!(on_page.header("retry-after").is_some());
    let on_devices = log_in_device(&server, "anna", ANNA, "phone");
    assert_eq!(on_devices.status, 429, "{}", text(&on_devices));
    assert!(on_devices.header("retry-after").is_some());
}

#[test]
fn a_page_on_another_site_cannot_use_the_device_route() {
    let cli = people();
    let server = Server::start(&cli);
    let body = json!({ "login": "anna", "password": ANNA, "name": "phone" }).to_string();
    let foreign = server.bare("POST", "/api/v1/devices", &[("Origin", "https://evil.example")], Some(&body));
    assert_eq!(foreign.status, 403, "{}", text(&foreign));
    let own = format!("http://{}", server.addr);
    let page = server.bare(
        "POST",
        "/api/v1/devices",
        &[("Origin", own.as_str()), ("X-Fotela-Request", "1")],
        Some(&body),
    );
    assert_eq!(page.status, 201, "{}", text(&page));
    // No device was made for the foreign page.
    let token = page.json()["token"].as_str().unwrap().to_owned();
    assert_eq!(devices_of(&by_token(&server, "GET", "/api/v1/devices", &token)).len(), 1);
}

#[test]
fn the_device_route_wants_json() {
    let cli = people();
    let server = Server::start(&cli);
    let body = json!({ "login": "anna", "password": ANNA, "name": "phone" }).to_string();
    let reply = server.bare("POST", "/api/v1/devices", &[("Content-Type", "text/plain")], Some(&body));
    assert_eq!(reply.status, 415, "{}", text(&reply));
    let none = server.bare("POST", "/api/v1/devices", &[("Content-Length", "0")], None);
    assert_eq!(none.status, 415, "{}", text(&none));
}

#[test]
fn a_bad_device_name_is_refused_without_counting_as_a_wrong_password() {
    let cli = people();
    let (server, _) = Server::start_plain_args(&cli, &[], &[("FOTELA_DEBUG_TUNING", OsStr::new(LOCKING))]);
    let long = "x".repeat(300);
    for name in ["", "   ", long.as_str()] {
        // With the right password and with a wrong one: the name is looked at first.
        for password in [ANNA, "not her password"] {
            let reply = log_in_device(&server, "anna", password, name);
            assert_eq!(reply.status, 400, "{name:?}: {}", text(&reply));
        }
    }
    // Six refusals did not lock the pair, which three wrong passwords would have.
    let (token, _) = server.device_login("anna", ANNA, "phone");
    assert_eq!(by_token(&server, "GET", "/api/v1/libraries", &token).status, 200);
}

#[test]
fn logging_in_a_device_sets_no_cookie() {
    let cli = people();
    let server = Server::start(&cli);
    let reply = log_in_device(&server, "anna", ANNA, "phone");
    assert_eq!(reply.status, 201, "{}", text(&reply));
    assert!(reply.header("set-cookie").is_none(), "{:?}", reply.headers);
}

#[test]
fn without_any_account_there_is_nothing_to_log_in_to() {
    let cli = Cli::new();
    let server = Server::start(&cli);
    let reply = log_in_device(&server, "anna", ANNA, "phone");
    assert_eq!(reply.status, 409, "{}", text(&reply));
    assert_eq!(
        reply.json(),
        json!({ "error": "there is no account to log in to", "code": "no_account" })
    );
}

#[test]
fn the_51st_device_is_refused_and_the_50_keep_working() {
    let cli = people();
    let server = Server::start(&cli);
    let tokens: Vec<String> = (0..50)
        .map(|n| server.device_login("anna", ANNA, &format!("phone {n}")).0)
        .collect();
    let reply = log_in_device(&server, "anna", ANNA, "one too many");
    assert_eq!(reply.status, 409, "{}", text(&reply));
    // Told apart from "no account on the server", the other 409 of this route.
    assert_eq!(reply.json()["code"], "too_many_devices");
    assert!(!contains(&reply.body, b"fd1_"));
    for token in &tokens {
        assert_eq!(by_token(&server, "GET", "/api/v1/libraries", token).status, 200);
    }
    // Another account has its own fifty.
    assert_eq!(log_in_device(&server, "ben", BEN, "phone").status, 201);
}

#[test]
fn a_person_lists_their_own_devices_and_never_anothers() {
    let cli = people();
    let server = Server::start(&cli);
    let (anna_one, anna_one_id) = server.device_login("anna", ANNA, "Anna's phone");
    let (_, anna_two_id) = server.device_login("anna", ANNA, "Anna's tablet");
    let (ben_one, ben_one_id) = server.device_login("ben", BEN, "Ben's phone");
    let anna_cookie = server.login("anna", ANNA);
    let ben_cookie = server.login("ben", BEN);

    let by_anna = [
        by_cookie(&server, "GET", "/api/v1/devices", &anna_cookie),
        by_token(&server, "GET", "/api/v1/devices", &anna_one),
    ];
    for reply in &by_anna {
        assert_eq!(reply.header("cache-control"), Some("no-store"));
        assert_eq!(ids_of(reply), vec![anna_one_id.clone(), anna_two_id.clone()]);
        let first = &devices_of(reply)[0];
        assert_eq!(first["name"], "Anna's phone");
        assert!(first["created"].as_str().unwrap().ends_with('Z'));
        assert!(first.get("token").is_none());
        assert!(!contains(&reply.body, b"blake3:"), "{}", text(reply));
    }
    let by_ben = [
        by_cookie(&server, "GET", "/api/v1/devices", &ben_cookie),
        by_token(&server, "GET", "/api/v1/devices", &ben_one),
    ];
    for reply in &by_ben {
        assert_eq!(ids_of(reply), vec![ben_one_id.clone()]);
        assert!(!contains(&reply.body, b"blake3:"), "{}", text(reply));
        assert!(!contains(&reply.body, anna_one_id.as_bytes()));
    }
    // Nobody who is not logged in sees any.
    assert_eq!(server.get("/api/v1/devices").status, 401);
}

#[test]
fn a_revoked_device_gets_401_and_the_others_and_the_session_go_on() {
    let cli = people();
    let server = Server::start(&cli);
    let (first, first_id) = server.device_login("anna", ANNA, "phone");
    let (second, second_id) = server.device_login("anna", ANNA, "tablet");
    let cookie = server.login("anna", ANNA);

    let revoked = by_cookie(&server, "DELETE", &format!("/api/v1/devices/{first_id}"), &cookie);
    assert_eq!(revoked.status, 204, "{}", text(&revoked));
    assert_eq!(revoked.header("cache-control"), Some("no-store"));
    assert_eq!(by_token(&server, "GET", "/api/v1/libraries", &first).status, 401);
    assert_eq!(by_token(&server, "GET", "/api/v1/libraries", &second).status, 200);
    assert_eq!(by_cookie(&server, "GET", "/api/v1/libraries", &cookie).status, 200);
    assert_eq!(
        ids_of(&by_cookie(&server, "GET", "/api/v1/devices", &cookie)),
        vec![second_id]
    );
    // Revoking it again is revoking nothing.
    assert_eq!(
        by_cookie(&server, "DELETE", &format!("/api/v1/devices/{first_id}"), &cookie).status,
        404
    );
}

#[test]
fn a_device_revokes_itself_with_its_own_token() {
    let cli = people();
    let server = Server::start(&cli);
    let (token, id) = server.device_login("anna", ANNA, "phone");
    let (other, _) = server.device_login("anna", ANNA, "tablet");
    let done = by_token(&server, "DELETE", &format!("/api/v1/devices/{id}"), &token);
    assert_eq!(done.status, 204, "{}", text(&done));
    assert_eq!(by_token(&server, "GET", "/api/v1/devices", &token).status, 401);
    assert_eq!(by_token(&server, "GET", "/api/v1/devices", &other).status, 200);
}

#[test]
fn revoking_someone_elses_device_looks_like_revoking_nothing() {
    let cli = people();
    let server = Server::start(&cli);
    let (_, anna_id) = server.device_login("anna", ANNA, "phone");
    let (ben, ben_id) = server.device_login("ben", BEN, "phone");
    let anna_cookie = server.login("anna", ANNA);
    let ben_cookie = server.login("ben", BEN);

    let nothing = by_cookie(&server, "DELETE", &format!("/api/v1/devices/{}", "0".repeat(26)), &ben_cookie);
    assert_eq!(nothing.status, 404, "{}", text(&nothing));
    let not_an_id = by_cookie(&server, "DELETE", "/api/v1/devices/not-an-id", &ben_cookie);
    let anothers = by_cookie(&server, "DELETE", &format!("/api/v1/devices/{anna_id}"), &ben_cookie);
    let reverse = by_cookie(&server, "DELETE", &format!("/api/v1/devices/{ben_id}"), &anna_cookie);
    for reply in [&not_an_id, &anothers, &reverse] {
        assert_eq!(reply.status, nothing.status);
        assert_eq!(reply.body, nothing.body);
    }
    // Nothing was revoked.
    assert_eq!(by_token(&server, "GET", "/api/v1/libraries", &ben).status, 200);
    assert_eq!(
        ids_of(&by_cookie(&server, "GET", "/api/v1/devices", &anna_cookie)),
        vec![anna_id]
    );
}

#[test]
fn changing_the_password_ends_every_device_of_that_account_and_no_one_elses() {
    let cli = people();
    let server = Server::start(&cli);
    let (one, _) = server.device_login("anna", ANNA, "phone");
    let (two, _) = server.device_login("anna", ANNA, "tablet");
    let (ben, _) = server.device_login("ben", BEN, "phone");
    let cookie = server.login("anna", ANNA);

    let new = "anna's brand new password";
    let body = json!({ "current": ANNA, "new": new }).to_string();
    let changed = server.post("/api/v1/account/password", &body, &[("Cookie", &cookie)]);
    assert_eq!(changed.status, 204, "{}", text(&changed));
    for token in [&one, &two] {
        assert_eq!(by_token(&server, "GET", "/api/v1/libraries", token).status, 401);
    }
    assert_eq!(by_token(&server, "GET", "/api/v1/libraries", &ben).status, 200);
    // The old password gets no device, the new one does.
    is_wrong_login(&log_in_device(&server, "anna", ANNA, "phone"), "the old password");
    let (fresh, _) = server.device_login("anna", new, "phone");
    assert_eq!(by_token(&server, "GET", "/api/v1/libraries", &fresh).status, 200);
}

/// A password change as a phone sends it: its token, and a body.
fn password_by_token(server: &Server, token: &str, body: &Value) -> Reply {
    let authorization = bearer(token);
    let body = body.to_string();
    server.bare(
        "POST",
        "/api/v1/account/password",
        &[("Authorization", authorization.as_str()), JSON],
        Some(&body),
    )
}

#[test]
fn a_phone_sets_a_new_password_without_the_old_one_and_stays_signed_in() {
    let cli = people();
    let server = Server::start(&cli);
    let (phone, _) = server.device_login("anna", ANNA, "phone");

    let new = "anna's password from the phone";
    let changed = password_by_token(&server, &phone, &json!({ "new": new }));
    assert_eq!(changed.status, 204, "{}", text(&changed));
    assert_eq!(log_in_page(&server, "anna", ANNA).status, 401);
    assert_eq!(log_in_page(&server, "anna", new).status, 200);
    let session = by_token(&server, "GET", "/api/v1/session", &phone);
    assert_eq!(session.status, 200, "{}", text(&session));
    assert!(text(&session).contains("anna"), "{}", text(&session));
}

#[test]
fn the_other_devices_and_sessions_end_when_a_phone_sets_the_password() {
    let cli = people();
    let server = Server::start(&cli);
    let (phone, _) = server.device_login("anna", ANNA, "phone");
    let (tablet, _) = server.device_login("anna", ANNA, "tablet");
    let cookie = server.login("anna", ANNA);
    assert_eq!(by_cookie(&server, "GET", "/api/v1/libraries", &cookie).status, 200);

    let changed = password_by_token(&server, &phone, &json!({ "new": "anna's password from the phone" }));
    assert_eq!(changed.status, 204, "{}", text(&changed));
    assert_eq!(by_token(&server, "GET", "/api/v1/libraries", &tablet).status, 401);
    assert_eq!(by_cookie(&server, "GET", "/api/v1/libraries", &cookie).status, 401);
    assert_eq!(by_token(&server, "GET", "/api/v1/session", &phone).status, 200);
}

#[test]
fn a_browser_without_the_old_password_is_refused() {
    let cli = people();
    let server = Server::start(&cli);
    let cookie = server.login("anna", ANNA);

    let body = json!({ "new": "anna's password from a browser" }).to_string();
    let refused = server.post("/api/v1/account/password", &body, &[("Cookie", &cookie)]);
    assert_eq!(refused.status, 400, "{}", text(&refused));
    assert!(
        text(&refused).contains("the current password is needed"),
        "{}",
        text(&refused)
    );
    assert_eq!(log_in_page(&server, "anna", ANNA).status, 200);
}

#[test]
fn a_phone_that_sends_the_old_password_too_keeps_its_token() {
    let cli = people();
    let server = Server::start(&cli);
    let (phone, _) = server.device_login("anna", ANNA, "phone");
    let (tablet, _) = server.device_login("anna", ANNA, "tablet");

    let new = "anna's password with the old one";
    let changed = password_by_token(&server, &phone, &json!({ "current": ANNA, "new": new }));
    assert_eq!(changed.status, 204, "{}", text(&changed));
    assert_eq!(by_token(&server, "GET", "/api/v1/session", &phone).status, 200);
    assert_eq!(by_token(&server, "GET", "/api/v1/libraries", &tablet).status, 401);
    assert_eq!(log_in_page(&server, "anna", new).status, 200);
}

#[test]
fn an_administrators_reset_and_a_disable_end_the_devices() {
    let cli = people();
    let ben = id_of(&cli, "ben");
    let server = Server::start(&cli);
    let anna = server.login("anna", ANNA);
    let (before, _) = server.device_login("ben", BEN, "phone");
    let path = format!("/api/v1/accounts/{ben}");

    let reset = "ben's reset password";
    let done = server.post(
        &path,
        &json!({ "password": reset, "current": ANNA }).to_string(),
        &[("Cookie", &anna)],
    );
    assert_eq!(done.status, 200, "{}", text(&done));
    assert_eq!(by_token(&server, "GET", "/api/v1/libraries", &before).status, 401);

    let (after, _) = server.device_login("ben", reset, "phone");
    assert_eq!(by_token(&server, "GET", "/api/v1/libraries", &after).status, 200);
    let off = server.post(&path, "{\"disabled\":true}", &[("Cookie", &anna)]);
    assert_eq!(off.status, 200, "{}", text(&off));
    assert_eq!(by_token(&server, "GET", "/api/v1/libraries", &after).status, 401);

    let on = server.post(&path, "{\"disabled\":false}", &[("Cookie", &anna)]);
    assert_eq!(on.status, 200, "{}", text(&on));
    for old in [&before, &after] {
        assert_eq!(by_token(&server, "GET", "/api/v1/libraries", old).status, 401);
    }
    let (again, _) = server.device_login("ben", reset, "phone");
    assert_eq!(by_token(&server, "GET", "/api/v1/libraries", &again).status, 200);
}

#[test]
fn a_token_is_marked_used_only_after_it_was_used() {
    let cli = people();
    let server = Server::start(&cli);
    let (token, _) = server.device_login("anna", ANNA, "phone");
    let cookie = server.login("anna", ANNA);
    let before = devices_of(&by_cookie(&server, "GET", "/api/v1/devices", &cookie));
    assert!(before[0]["last_used"].is_null(), "{before:?}");
    assert_eq!(by_token(&server, "GET", "/api/v1/libraries", &token).status, 200);
    let after = devices_of(&by_cookie(&server, "GET", "/api/v1/devices", &cookie));
    assert!(after[0]["last_used"].as_str().is_some_and(|t| t.ends_with('Z')), "{after:?}");
}

#[test]
fn no_token_is_in_the_data_directory_or_in_what_the_server_printed() {
    let cli = people();
    let (server, captured) = Server::start_captured(&cli, &[], &[]);
    let mut secrets: Vec<String> = vec![ANNA.into(), BEN.into()];
    let (kept, _) = server.device_login("anna", ANNA, "phone");
    let (revoked, revoked_id) = server.device_login("anna", ANNA, "tablet");
    let (bens, _) = server.device_login("ben", BEN, "phone");
    secrets.extend([kept.clone(), revoked.clone(), bens]);
    assert_eq!(by_token(&server, "GET", "/api/v1/libraries", &kept).status, 200);
    assert_eq!(by_token(&server, "GET", "/api/v1/libraries", &revoked).status, 200);
    assert_eq!(by_token(&server, "GET", "/api/v1/devices", &kept).status, 200);
    assert_eq!(
        by_token(&server, "DELETE", &format!("/api/v1/devices/{revoked_id}"), &kept).status,
        204
    );
    assert_eq!(by_token(&server, "GET", "/api/v1/libraries", &revoked).status, 401);
    // A wrong token and a wrong password are not printed either.
    secrets.push("wrong-QX7-distinctive-guess".into());
    is_wrong_login(
        &log_in_device(&server, "anna", "wrong-QX7-distinctive-guess", "phone"),
        "a wrong password",
    );

    drop(server);
    let output = captured.finish();
    for secret in &secrets {
        assert!(
            !contains(&output, secret.as_bytes()),
            "the server's output holds one of the secrets"
        );
    }
    for rel in cli.files("") {
        let bytes = std::fs::read(cli.data().join(&rel)).unwrap();
        for secret in &secrets {
            assert!(!contains(&bytes, secret.as_bytes()), "{rel} holds one of the secrets");
        }
    }
    let accounts = std::fs::read(cli.data().join("meta/system/accounts.json")).unwrap();
    assert!(contains(&accounts, b"blake3:"));
}

fn devices_path(account: &str) -> String {
    format!("/api/v1/accounts/{account}/devices")
}

fn revoke_path(account: &str, device: &str) -> String {
    format!("/api/v1/accounts/{account}/devices/{device}/remove")
}

#[test]
fn an_administrator_lists_and_revokes_another_accounts_device() {
    let cli = people();
    let ben_id = id_of(&cli, "ben");
    let server = Server::start(&cli);
    let (token, device_id) = server.device_login("ben", BEN, "Ben's phone");
    let anna = server.login("anna", ANNA);

    let listed = by_cookie(&server, "GET", &devices_path(&ben_id), &anna);
    assert_eq!(listed.header("cache-control"), Some("no-store"));
    assert_eq!(ids_of(&listed), vec![device_id.clone()]);
    assert_eq!(devices_of(&listed)[0]["name"], "Ben's phone");
    assert!(!contains(&listed.body, b"blake3:"), "{}", text(&listed));
    assert_eq!(by_token(&server, "GET", "/api/v1/devices", &token).status, 200);

    let revoked = server.post(&revoke_path(&ben_id, &device_id), "{}", &[("Cookie", anna.as_str())]);
    assert_eq!(revoked.status, 204, "{}", text(&revoked));
    assert_eq!(by_token(&server, "GET", "/api/v1/devices", &token).status, 401);
    assert!(devices_of(&by_cookie(&server, "GET", &devices_path(&ben_id), &anna)).is_empty());
}

#[test]
fn a_member_cannot_list_or_revoke_another_accounts_devices() {
    let cli = people();
    let anna_id = id_of(&cli, "anna");
    let server = Server::start(&cli);
    let (token, device_id) = server.device_login("anna", ANNA, "Anna's phone");
    let ben = server.login("ben", BEN);

    let listed = by_cookie(&server, "GET", &devices_path(&anna_id), &ben);
    assert_eq!(listed.status, 403, "{}", text(&listed));
    let revoked = server.post(&revoke_path(&anna_id, &device_id), "{}", &[("Cookie", ben.as_str())]);
    assert_eq!(revoked.status, 403, "{}", text(&revoked));
    assert_eq!(by_token(&server, "GET", "/api/v1/devices", &token).status, 200);
}

#[test]
fn a_device_of_another_account_or_an_unknown_account_is_404() {
    let cli = people();
    let (anna_id, ben_id) = (id_of(&cli, "anna"), id_of(&cli, "ben"));
    let server = Server::start(&cli);
    let (token, device_id) = server.device_login("ben", BEN, "Ben's phone");
    let anna = server.login("anna", ANNA);
    let cookie = [("Cookie", anna.as_str())];

    let wrong_owner = server.post(&revoke_path(&anna_id, &device_id), "{}", &cookie);
    assert_eq!(wrong_owner.status, 404, "{}", text(&wrong_owner));
    assert_eq!(by_token(&server, "GET", "/api/v1/devices", &token).status, 200);

    assert_eq!(by_cookie(&server, "GET", &devices_path(GHOST), &anna).status, 404);
    assert_eq!(by_cookie(&server, "GET", &devices_path("not-an-id"), &anna).status, 404);
    assert_eq!(server.post(&revoke_path(GHOST, &device_id), "{}", &cookie).status, 404);
    assert_eq!(server.post(&revoke_path(&ben_id, "not-an-id"), "{}", &cookie).status, 404);
    assert_eq!(server.post(&revoke_path(&ben_id, GHOST), "{}", &cookie).status, 404);
}

//! What the `invitations` specification promises (OpenSpec change `family-and-friends`), asked
//! of the real binary from the outside: invitations, joining with one, and reset links.

use crate::common;
use common::*;
use fotela_protocol::Timestamp;
use serde_json::{Value, json};
use std::ffi::OsStr;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const ANNA: &str = "anna's long password";
const BEN: &str = "ben's long password";
const EVE: &str = "eve's long password";
const NEW: &str = "a brand new password";
/// An id no invitation has.
const RELATION_BAD: &str = "\"relation\" is not {\"kind\": a kind of relation, \"of\": a member id}";
const GHOST: &str = "01JDXK3M8Q4T7W2N5R9B6C0FHZ";

/// Cheap hashes, and wrong links never slowed: the tests that send many need their 404s.
const QUIET: &str = "batch_files=4,durable=0,segment_max_records=3,password_memory_kib=64,password_passes=1,\
                     login_delay_after=1000,login_lock_after=1000";

/// As `QUIET`, with invitations tidied every 300 ms.
const TIDY: &str = "batch_files=4,durable=0,segment_max_records=3,password_memory_kib=64,password_passes=1,\
                    login_delay_after=1000,login_lock_after=1000,upload_sweep_every_ms=300";

/// Three wrong links lock an address for ten minutes; nothing is delayed before that.
const LOCKING: &str = "batch_files=4,durable=0,segment_max_records=3,password_memory_kib=64,password_passes=1,\
                       login_lock_after=3,login_delay_after=100,login_lock_ms=600000";

/// A data directory with the libraries `family` and `trips` and the administrator `anna`.
fn library() -> Cli {
    let cli = Cli::new();
    cli.run(&["library", "create", "trips"]).ok();
    cli.run_with_input(&["account", "create", "anna", "--admin"], &format!("{ANNA}\n"))
        .ok();
    cli
}

/// Serve `cli` with `tuning` and `args` after `--listen 127.0.0.1:0`; anna's cookie.
fn served(cli: &Cli, tuning: &str, args: &[&str]) -> (Server, String) {
    let mut all = vec!["--listen", "127.0.0.1:0"];
    all.extend_from_slice(args);
    let server = Server::start_listening(cli, &all, &[("FOTELA_DEBUG_TUNING", OsStr::new(tuning))]);
    let anna = server.login("anna", ANNA);
    (server, anna)
}

fn with(cookie: &str) -> Vec<(&str, &str)> {
    vec![("Cookie", cookie)]
}

fn text(reply: &Reply) -> String {
    String::from_utf8_lossy(&reply.body).into_owned()
}

/// `seconds` from now, as the documents write a time.
fn from_now(seconds: i64) -> String {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() as i64;
    Timestamp::from_unix_seconds(now + seconds).to_string()
}

fn links_file(cli: &Cli) -> Vec<u8> {
    std::fs::read(cli.data().join("meta/system/links.json")).unwrap_or_default()
}

fn accounts_file(cli: &Cli) -> Vec<u8> {
    std::fs::read(cli.data().join("meta/system/accounts.json")).unwrap()
}

fn holds(haystack: &[u8], needle: &str) -> bool {
    haystack.windows(needle.len()).any(|w| w == needle.as_bytes())
}

/// Make an invitation with `body`; its id and token. Panics unless the answer is 201.
#[track_caller]
fn invite(server: &Server, cookie: &str, body: Value) -> (String, String) {
    let reply = server.post("/api/v1/invitations", &body.to_string(), &with(cookie));
    assert_eq!(reply.status, 201, "making an invitation: {}", text(&reply));
    let said = reply.json();
    (
        said["invitation"]["link_id"].as_str().unwrap().to_owned(),
        said["token"].as_str().unwrap().to_owned(),
    )
}

/// An invitation for a member who reads `family` and gets no library of their own.
fn reader_invitation() -> Value {
    json!({
        "name": "Ben",
        "role": "member",
        "grants": [{ "library": "family", "level": "reader" }],
        "own_library": false,
    })
}

fn read_invitation(server: &Server, cookie: &str, id: &str) -> Reply {
    server.request(&format!("/api/v1/invitations/{id}"), &with(cookie))
}

fn join(server: &Server, token: &str, login: &str, password: &str) -> Reply {
    let body = json!({ "token": token, "login": login, "name": "Ben K", "password": password });
    server.post("/api/join", &body.to_string(), &[])
}

fn look(server: &Server, token: &str) -> Reply {
    server.post("/api/join/look", &json!({ "token": token }).to_string(), &[])
}

/// Every account as the administrator lists them.
fn accounts(server: &Server, cookie: &str) -> Vec<Value> {
    let listed = server.request("/api/v1/accounts", &with(cookie));
    assert_eq!(listed.status, 200, "{}", text(&listed));
    listed.json()["accounts"].as_array().unwrap().clone()
}

fn account_named(server: &Server, cookie: &str, login: &str) -> Value {
    accounts(server, cookie)
        .into_iter()
        .find(|a| a["login"] == login)
        .unwrap_or_else(|| panic!("no account {login}"))
}

/// Make a member through the administrator's route; its id.
fn member(server: &Server, cookie: &str, login: &str, password: &str) -> String {
    let body = json!({ "login": login, "name": login, "role": "member", "password": password });
    let made = server.post("/api/v1/accounts", &body.to_string(), &with(cookie));
    assert_eq!(made.status, 201, "making {login}: {}", text(&made));
    made.json()["account"]["account_id"].as_str().unwrap().to_owned()
}

/// What `set-cookie` sets, as `name=value`.
fn cookie_of(reply: &Reply) -> String {
    let set = reply.header("set-cookie").expect("a set-cookie");
    set.split(';').next().unwrap().to_owned()
}

/// A reply without its `date` header, to compare two whole answers.
fn whole(reply: &Reply) -> (u16, Vec<(String, String)>, Vec<u8>) {
    let headers = reply.headers.iter().filter(|(n, _)| n != "date").cloned().collect();
    (reply.status, headers, reply.body.clone())
}

fn log_in(server: &Server, login: &str, password: &str) -> u16 {
    let body = json!({ "login": login, "password": password }).to_string();
    server.post("/api/v1/session", &body, &[]).status
}

// ---- An administrator invites a person by a link that works once ------------------------------

#[test]
fn an_invitation_is_made_and_read_again_with_the_same_token() {
    let cli = library();
    let (server, anna) = served(&cli, QUIET, &[]);
    let reply = server.post("/api/v1/invitations", &reader_invitation().to_string(), &with(&anna));
    assert_eq!(reply.status, 201, "{}", text(&reply));
    assert_eq!(reply.header("cache-control"), Some("no-store"));
    let made = reply.json();
    let token = made["token"].as_str().unwrap().to_owned();
    assert_eq!(token.len(), 68, "{token}");
    assert!(token.starts_with("fi1_"), "{token}");
    assert!(token[4..].bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)));
    let invitation = &made["invitation"];
    assert_eq!(invitation["name"], "Ben");
    assert_eq!(invitation["role"], "member");
    assert_eq!(invitation["state"], "live");
    assert_eq!(invitation["own_library"], false);
    assert_eq!(invitation["grants"], json!([{ "library": "family", "level": "reader" }]));
    // Seven days unless another end is given.
    let created = Timestamp::parse(invitation["created"].as_str().unwrap()).unwrap();
    let ends = Timestamp::parse(invitation["ends"].as_str().unwrap()).unwrap();
    assert_eq!(ends.unix_seconds() - created.unix_seconds(), 7 * 86_400);

    let id = invitation["link_id"].as_str().unwrap();
    let again = read_invitation(&server, &anna, id);
    assert_eq!(again.status, 200, "{}", text(&again));
    assert_eq!(again.header("cache-control"), Some("no-store"));
    assert_eq!(again.json(), json!({ "invitation": invitation, "token": token }));
    let unknown = read_invitation(&server, &anna, GHOST);
    assert_eq!(unknown.status, 404, "{}", text(&unknown));
}

#[test]
fn an_invitation_with_a_malformed_relation_or_unknown_or_malformed_groups_is_refused_400_and_nothing_is_written() {
    let cli = library();
    let (server, anna) = served(&cli, QUIET, &[]);
    let before = links_file(&cli);
    let ghost = json!([GHOST]);
    for (key, value, error) in [
        ("relation", json!("child"), RELATION_BAD),
        ("groups", ghost, "there is no such group"),
        ("groups", json!("cousins"), "\"groups\" is not a list of group ids"),
        ("groups", json!(["not an id"]), "\"groups\" is not a list of group ids"),
    ] {
        let mut body = reader_invitation();
        body[key] = value;
        let reply = server.post("/api/v1/invitations", &body.to_string(), &with(&anna));
        assert_eq!(reply.status, 400, "{key}: {}", text(&reply));
        assert_eq!(reply.json()["error"], error);
    }
    assert_eq!(links_file(&cli), before);
}

#[test]
fn after_it_was_used_ended_or_taken_back_no_token_is_answered_and_the_server_forgets_it() {
    let cli = library();
    let (server, anna) = served(&cli, TIDY, &[]);
    let (used, used_token) = invite(&server, &anna, reader_invitation());
    let (withdrawn, withdrawn_token) = invite(&server, &anna, reader_invitation());
    let mut ending = reader_invitation();
    ending["ends"] = from_now(2).into();
    let (ended, ended_token) = invite(&server, &anna, ending);
    for token in [&used_token, &withdrawn_token, &ended_token] {
        assert!(holds(&links_file(&cli), token), "kept while it is live");
    }

    assert_eq!(join(&server, &used_token, "ben", BEN).status, 201);
    let removed = server.post(&format!("/api/v1/invitations/{withdrawn}/remove"), "{}", &with(&anna));
    assert_eq!(removed.status, 200, "{}", text(&removed));
    assert_eq!(removed.json()["invitation"]["state"], "withdrawn");
    std::thread::sleep(Duration::from_millis(3100));

    for (id, state) in [(&used, "used"), (&withdrawn, "withdrawn"), (&ended, "ended")] {
        let reply = read_invitation(&server, &anna, id);
        assert_eq!(reply.status, 200, "{state}: {}", text(&reply));
        let said = reply.json();
        assert_eq!(said["invitation"]["state"], state);
        assert!(said.get("token").is_none(), "{state}: {said}");
    }
    // An ended invitation's token is erased by the tidying, which comes every 300 ms here.
    let began = Instant::now();
    while holds(&links_file(&cli), &ended_token) && began.elapsed() < Duration::from_secs(10) {
        std::thread::sleep(Duration::from_millis(100));
    }
    let file = links_file(&cli);
    for (token, state) in [
        (&used_token, "used"),
        (&withdrawn_token, "withdrawn"),
        (&ended_token, "ended"),
    ] {
        assert!(!holds(&file, token), "{state}: the token is still in links.json");
    }
}

#[test]
fn a_member_is_refused_making_listing_reading_and_taking_back_an_invitation_and_nothing_is_written() {
    let cli = library();
    let (server, anna) = served(&cli, QUIET, &[]);
    let (id, _) = invite(&server, &anna, reader_invitation());
    let eve_id = member(&server, &anna, "eve", EVE);
    let eve = server.login("eve", EVE);
    let before = links_file(&cli);
    let asked = [
        server.post("/api/v1/invitations", &reader_invitation().to_string(), &with(&eve)),
        server.request("/api/v1/invitations", &with(&eve)),
        read_invitation(&server, &eve, &id),
        server.post(&format!("/api/v1/invitations/{id}/remove"), "{}", &with(&eve)),
        server.post(&format!("/api/v1/accounts/{eve_id}/reset"), "{}", &with(&eve)),
    ];
    for reply in asked {
        assert_eq!(reply.status, 403, "{}", text(&reply));
        assert_eq!(reply.json()["code"], "not_allowed");
    }
    assert_eq!(links_file(&cli), before);
    let still = read_invitation(&server, &anna, &id).json();
    assert_eq!(still["invitation"]["state"], "live");
}

#[test]
fn listing_invitations_shows_each_name_end_and_state_and_no_token() {
    let cli = library();
    let (server, anna) = served(&cli, QUIET, &[]);
    let (first, first_token) = invite(&server, &anna, reader_invitation());
    let mut second = reader_invitation();
    second["name"] = "Cleo".into();
    let (_, second_token) = invite(&server, &anna, second);
    assert_eq!(join(&server, &first_token, "ben", BEN).status, 201);

    let reply = server.request("/api/v1/invitations", &with(&anna));
    assert_eq!(reply.status, 200, "{}", text(&reply));
    assert_eq!(reply.header("cache-control"), Some("no-store"));
    for token in [&first_token, &second_token] {
        assert!(!holds(&reply.body, token), "a token is listed");
    }
    let said = reply.json();
    let listed = said["invitations"].as_array().unwrap();
    assert_eq!(listed.len(), 2);
    for invitation in listed {
        assert!(invitation["ends"].is_string(), "{invitation}");
        assert!(invitation.get("token").is_none(), "{invitation}");
    }
    let shown: Vec<(&str, &str)> = listed
        .iter()
        .map(|i| (i["name"].as_str().unwrap(), i["state"].as_str().unwrap()))
        .collect();
    assert_eq!(shown, [("Cleo", "live"), ("Ben", "used")]);
    assert_eq!(listed[1]["link_id"], first.as_str());
}

// ---- The invited person chooses their own login and password ----------------------------------

#[test]
fn joining_makes_an_account_with_exactly_the_invitation_s_role_and_grants_that_logs_in() {
    let cli = library();
    let (server, anna) = served(&cli, QUIET, &[]);
    let account_ends = from_now(30 * 86_400);
    let mut body = reader_invitation();
    body["grants"] = json!([
        { "library": "family", "level": "reader" },
        { "library": "trips", "level": "writer" },
    ]);
    body["account_ends"] = account_ends.clone().into();
    let (id, token) = invite(&server, &anna, body);

    let reply = join(&server, &token, "ben", BEN);
    assert_eq!(reply.status, 201, "{}", text(&reply));
    assert_eq!(reply.header("cache-control"), Some("no-store"));
    let said = reply.json();
    assert_eq!(said["account"]["login"], "ben");
    assert_eq!(said["account"]["name"], "Ben K");
    assert_eq!(said["account"]["role"], "member");
    // Logged in by the answer.
    let cookie = cookie_of(&reply);
    let session = server.request("/api/v1/session", &with(&cookie)).json();
    assert_eq!(session["account"]["login"], "ben", "{session}");

    let ben = account_named(&server, &anna, "ben");
    assert_eq!(ben["role"], "member");
    assert_eq!(ben["disabled"], false);
    assert_eq!(ben["ends"], account_ends.as_str());
    let mut grants = ben["grants"].as_array().unwrap().clone();
    grants.sort_by_key(|g| g["library"].as_str().unwrap().to_owned());
    assert_eq!(
        grants,
        [
            json!({ "library": "family", "level": "reader" }),
            json!({ "library": "trips", "level": "writer" })
        ]
    );
    assert_eq!(log_in(&server, "ben", BEN), 200);
    assert_eq!(read_invitation(&server, &anna, &id).json()["invitation"]["state"], "used");
}

#[test]
fn a_library_of_one_s_own_is_owned_by_the_new_account_and_no_other_member_has_a_grant() {
    let cli = library();
    let (server, anna) = served(&cli, QUIET, &[]);
    member(&server, &anna, "eve", EVE);
    let (_, token) = invite(&server, &anna, json!({ "name": "Ben", "role": "member" }));
    let reply = join(&server, &token, "ben.k", BEN);
    assert_eq!(reply.status, 201, "{}", text(&reply));

    let ben = account_named(&server, &anna, "ben.k");
    assert_eq!(ben["grants"], json!([{ "library": "ben-k", "level": "owner" }]));
    for account in accounts(&server, &anna).iter().filter(|a| a["login"] != "ben.k") {
        let grants = account["grants"].as_array().unwrap();
        assert!(!grants.iter().any(|g| g["library"] == "ben-k"), "{account}");
    }
    let cookie = cookie_of(&reply);
    let libraries = server.request("/api/v1/libraries", &with(&cookie));
    assert_eq!(libraries.status, 200, "{}", text(&libraries));
    let timeline = server.request("/api/v1/libraries/ben-k/timeline", &with(&cookie));
    assert_eq!(timeline.status, 200, "{}", text(&timeline));
    let eve = server.login("eve", EVE);
    let hidden = server.request("/api/v1/libraries/ben-k/timeline", &with(&eve));
    assert_eq!(hidden.status, 404, "{}", text(&hidden));
}

#[test]
fn a_taken_login_is_409_no_account_is_made_and_the_invitation_still_works() {
    let cli = library();
    let (server, anna) = served(&cli, QUIET, &[]);
    let (id, token) = invite(&server, &anna, reader_invitation());
    let before = accounts_file(&cli);
    let reply = join(&server, &token, "anna", BEN);
    assert_eq!(reply.status, 409, "{}", text(&reply));
    // Told apart from the other 409s of joining (no address free for the library, an account not usable).
    assert_eq!(reply.json()["code"], "login_taken", "{}", text(&reply));
    assert_eq!(accounts_file(&cli), before);
    assert_eq!(read_invitation(&server, &anna, &id).json()["invitation"]["state"], "live");
    assert_eq!(join(&server, &token, "ben", BEN).status, 201);
}

#[test]
fn a_password_that_is_too_short_is_400_no_account_is_made_and_the_invitation_still_works() {
    let cli = library();
    let (server, anna) = served(&cli, QUIET, &[]);
    let (id, token) = invite(&server, &anna, reader_invitation());
    let before = accounts_file(&cli);
    let reply = join(&server, &token, "ben", "short");
    assert_eq!(reply.status, 400, "{}", text(&reply));
    assert_eq!(accounts_file(&cli), before);
    assert_eq!(read_invitation(&server, &anna, &id).json()["invitation"]["state"], "live");
    assert_eq!(join(&server, &token, "ben", BEN).status, 201);
}

// ---- A link can be looked at before it is used ------------------------------------------------

#[test]
fn looking_at_an_invitation_answers_its_name_alone_and_leaves_it_unused() {
    let cli = library();
    let (server, anna) = served(&cli, QUIET, &[]);
    let (id, token) = invite(&server, &anna, reader_invitation());
    let before = links_file(&cli);
    let reply = look(&server, &token);
    assert_eq!(reply.status, 200, "{}", text(&reply));
    assert_eq!(reply.header("cache-control"), Some("no-store"));
    assert_eq!(reply.json(), json!({ "name": "Ben" }));
    assert_eq!(links_file(&cli), before);
    let read = read_invitation(&server, &anna, &id).json();
    assert_eq!(read["invitation"]["state"], "live");
    assert_eq!(read["token"], token.as_str());
    assert_eq!(join(&server, &token, "ben", BEN).status, 201);
}

#[test]
fn a_dead_link_is_answered_404_the_same_whether_used_ended_taken_back_or_unknown() {
    let cli = library();
    let (server, anna) = served(&cli, QUIET, &[]);
    let (_, used) = invite(&server, &anna, reader_invitation());
    assert_eq!(join(&server, &used, "ben", BEN).status, 201);
    let (withdrawn_id, withdrawn) = invite(&server, &anna, reader_invitation());
    let removed = server.post(&format!("/api/v1/invitations/{withdrawn_id}/remove"), "{}", &with(&anna));
    assert_eq!(removed.status, 200, "{}", text(&removed));
    let mut ending = reader_invitation();
    ending["ends"] = from_now(2).into();
    let (_, ended) = invite(&server, &anna, ending);
    std::thread::sleep(Duration::from_millis(3100));
    let unknown = format!("fi1_{}", "0".repeat(64));
    let malformed = "not a token".to_owned();

    let before = accounts_file(&cli);
    let cases = [
        ("used", used),
        ("ended", ended),
        ("taken back", withdrawn),
        ("unknown", unknown),
        ("not a token", malformed),
    ];
    let mut looked = Vec::new();
    let mut joined = Vec::new();
    for (what, token) in &cases {
        let reply = look(&server, token);
        assert_eq!(reply.status, 404, "{what}: {}", text(&reply));
        assert_eq!(
            reply.json(),
            json!({ "error": "this link does not work", "code": "not_found" }),
            "{what}"
        );
        looked.push(whole(&reply));
        let reply = join(&server, token, "cleo", BEN);
        assert_eq!(reply.status, 404, "{what}: {}", text(&reply));
        joined.push(whole(&reply));
    }
    for (n, (what, _)) in cases.iter().enumerate() {
        assert_eq!(looked[n], looked[0], "looking, {what}");
        assert_eq!(joined[n], joined[0], "joining, {what}");
    }
    assert_eq!(looked[0], joined[0]);
    assert_eq!(accounts_file(&cli), before);

    // A reset link that was used, one for an account disabled since, one that never existed and
    // one that is not a token are answered the same, whether looked at or used.
    let ben = account_named(&server, &anna, "ben")["account_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let eve = member(&server, &anna, "eve", EVE);
    let used_reset = reset_link(&server, &anna, &ben);
    assert_eq!(reset(&server, &used_reset, NEW).status, 204);
    let disabled_reset = reset_link(&server, &anna, &eve);
    let disabled = server.post(&format!("/api/v1/accounts/{eve}"), r#"{"disabled": true}"#, &with(&anna));
    assert_eq!(disabled.status, 200, "{}", text(&disabled));
    let resets = [
        ("used", used_reset),
        ("for a disabled account", disabled_reset),
        ("unknown", format!("fr1_{}", "0".repeat(64))),
        ("not a token", "not a token".to_owned()),
    ];
    for (what, token) in &resets {
        let looked = server.post("/api/reset/look", &json!({ "token": token }).to_string(), &[]);
        assert_eq!(whole(&looked), joined[0], "looking at a reset link, {what}");
        let used = reset(&server, token, "yet another password");
        assert_eq!(whole(&used), joined[0], "using a reset link, {what}");
    }
}

// ---- An invitation cannot be used twice, late, or after it was taken back ---------------------

#[test]
fn joining_twice_with_one_invitation_is_404_and_makes_no_second_account() {
    let cli = library();
    let (server, anna) = served(&cli, QUIET, &[]);
    let (_, token) = invite(&server, &anna, reader_invitation());
    assert_eq!(join(&server, &token, "ben", BEN).status, 201);
    let before = accounts_file(&cli);
    let reply = join(&server, &token, "cleo", BEN);
    assert_eq!(reply.status, 404, "{}", text(&reply));
    assert_eq!(accounts_file(&cli), before);
    assert_eq!(accounts(&server, &anna).len(), 2);
}

#[test]
fn an_unused_invitation_still_works_after_the_index_is_deleted_and_rebuilt() {
    let cli = library();
    let (mut first, anna) = served(&cli, QUIET, &[]);
    let (_, token) = invite(&first, &anna, reader_invitation());
    first.child.kill().unwrap();
    first.child.wait().unwrap();
    drop(first);
    for name in ["index.db", "index.db-wal", "index.db-shm"] {
        let _ = std::fs::remove_file(cli.data().join("db").join(name));
    }
    assert!(!cli.data().join("db/index.db").exists());

    let (second, _) = served(&cli, QUIET, &[]);
    let looked = look(&second, &token);
    assert_eq!(looked.status, 200, "{}", text(&looked));
    assert_eq!(join(&second, &token, "ben", BEN).status, 201);
    assert_eq!(log_in(&second, "ben", BEN), 200);
}

#[test]
fn an_invitation_taken_back_is_404() {
    let cli = library();
    let (server, anna) = served(&cli, QUIET, &[]);
    let (id, token) = invite(&server, &anna, reader_invitation());
    let removed = server.post(&format!("/api/v1/invitations/{id}/remove"), "{}", &with(&anna));
    assert_eq!(removed.status, 200, "{}", text(&removed));
    assert_eq!(look(&server, &token).status, 404);
    assert_eq!(join(&server, &token, "ben", BEN).status, 404);
    let again = server.post(&format!("/api/v1/invitations/{id}/remove"), "{}", &with(&anna));
    assert_eq!(again.status, 404, "{}", text(&again));
}

// ---- A forgotten password is replaced through a reset link ------------------------------------

/// The body that makes a reset link: anna's own password.
fn own_password() -> String {
    json!({ "current": ANNA }).to_string()
}

/// Make a reset link for `id` as anna; its token. Panics unless the answer is 201.
#[track_caller]
fn reset_link(server: &Server, cookie: &str, id: &str) -> String {
    let reply = server.post(&format!("/api/v1/accounts/{id}/reset"), &own_password(), &with(cookie));
    assert_eq!(reply.status, 201, "making a reset link: {}", text(&reply));
    assert_eq!(reply.header("cache-control"), Some("no-store"));
    let said = reply.json();
    let ends = Timestamp::parse(said["ends"].as_str().unwrap()).unwrap();
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() as i64;
    assert!((ends.unix_seconds() - now - 86_400).abs() < 60, "{said}");
    let token = said["token"].as_str().unwrap().to_owned();
    assert!(token.starts_with("fr1_") && token.len() == 68, "{token}");
    token
}

fn reset(server: &Server, token: &str, password: &str) -> Reply {
    let body = json!({ "token": token, "password": password });
    server.post("/api/reset", &body.to_string(), &[])
}

#[test]
fn resetting_sets_the_password_and_refuses_the_old_one_an_earlier_session_and_a_device_token() {
    let cli = library();
    let (server, anna) = served(&cli, QUIET, &[]);
    let id = member(&server, &anna, "ben", BEN);
    let session = server.login("ben", BEN);
    let (device, _) = server.device_login("ben", BEN, "phone");
    let token = reset_link(&server, &anna, &id);
    assert!(
        !holds(&links_file(&cli), &token),
        "a reset link's token is kept only as a hash"
    );

    let looked = server.post("/api/reset/look", &json!({ "token": token }).to_string(), &[]);
    assert_eq!(looked.status, 204, "{}", text(&looked));
    let reply = reset(&server, &token, NEW);
    assert_eq!(reply.status, 204, "{}", text(&reply));
    assert_eq!(log_in(&server, "ben", BEN), 401);
    assert_eq!(log_in(&server, "ben", NEW), 200);
    assert_eq!(server.request("/api/v1/libraries", &with(&session)).status, 401);
    let bearer = format!("Bearer {device}");
    let by_device = server.bare("GET", "/api/v1/libraries", &[("Authorization", bearer.as_str())], None);
    assert_eq!(by_device.status, 401, "{}", text(&by_device));
    // It works once.
    assert_eq!(reset(&server, &token, "yet another password").status, 404);
    assert_eq!(log_in(&server, "ben", NEW), 200);
}

#[test]
fn a_reset_link_that_is_not_used_leaves_the_old_password_working() {
    let cli = library();
    let (server, anna) = served(&cli, QUIET, &[]);
    let id = member(&server, &anna, "ben", BEN);
    let session = server.login("ben", BEN);
    reset_link(&server, &anna, &id);
    assert_eq!(log_in(&server, "ben", BEN), 200);
    assert_eq!(server.request("/api/v1/libraries", &with(&session)).status, 200);
}

#[test]
fn a_reset_link_for_a_disabled_ended_or_removed_account_is_refused_and_none_is_made() {
    let cli = library();
    let (server, anna) = served(&cli, QUIET, &[]);
    let ben = member(&server, &anna, "ben", BEN);
    let eve = member(&server, &anna, "eve", EVE);
    let cleo = member(&server, &anna, "cleo", NEW);
    let disabled = server.post(&format!("/api/v1/accounts/{ben}"), r#"{"disabled": true}"#, &with(&anna));
    assert_eq!(disabled.status, 200, "{}", text(&disabled));
    let past = json!({ "ends": from_now(-60) }).to_string();
    let ended = server.post(&format!("/api/v1/accounts/{cleo}"), &past, &with(&anna));
    assert_eq!(ended.status, 200, "{}", text(&ended));
    let removed = server.post(&format!("/api/v1/accounts/{eve}/remove"), "{}", &with(&anna));
    assert_eq!(removed.status, 200, "{}", text(&removed));
    let before = links_file(&cli);
    for id in [&ben, &cleo, &eve] {
        let reply = server.post(&format!("/api/v1/accounts/{id}/reset"), &own_password(), &with(&anna));
        assert_eq!(reply.status, 409, "{}", text(&reply));
        assert!(reply.json().get("token").is_none());
    }
    let unknown = server.post(&format!("/api/v1/accounts/{GHOST}/reset"), &own_password(), &with(&anna));
    assert_eq!(unknown.status, 404, "{}", text(&unknown));
    assert_eq!(links_file(&cli), before);
}

// ---- Both ask for the administrator's own password --------------------------------------------

#[test]
fn inviting_an_administrator_and_making_a_reset_link_need_the_administrators_own_password() {
    let cli = library();
    let (server, anna) = served(&cli, QUIET, &[]);
    let ben = member(&server, &anna, "ben", BEN);
    let (device, _) = server.device_login("anna", ANNA, "phone");
    let bearer = format!("Bearer {device}");
    let actions = [
        (
            "/api/v1/invitations".to_owned(),
            json!({ "name": "Cleo", "role": "administrator" }),
        ),
        (format!("/api/v1/accounts/{ben}/reset"), json!({})),
    ];
    for door in ["a session", "a device token"] {
        for (path, body) in &actions {
            let send = |current: Option<Value>| {
                let mut body = body.clone();
                if let Some(current) = current {
                    body["current"] = current;
                }
                if door == "a session" {
                    server.post(path, &body.to_string(), &with(&anna))
                } else {
                    let headers = [("Authorization", bearer.as_str())];
                    server.bare("POST", path, &headers, Some(&body.to_string()))
                }
            };
            let before = links_file(&cli);
            for (current, status, code) in [
                (None, 400, "current_needed"),
                (Some(json!(7)), 400, "bad_request"),
                (Some(json!("not it")), 403, "wrong_current"),
                (Some(json!(BEN)), 403, "wrong_current"),
            ] {
                let refused = send(current.clone());
                assert_eq!(refused.status, status, "{path}, {door}, {current:?}: {}", text(&refused));
                assert_eq!(refused.json()["code"], code, "{path}, {door}, {current:?}");
                assert!(refused.json().get("token").is_none(), "{path}, {door}");
            }
            assert_eq!(links_file(&cli), before, "{path}, {door}: something was written");
            let made = send(Some(json!(ANNA)));
            assert_eq!(made.status, 201, "{path}, {door}: {}", text(&made));
            assert!(made.json()["token"].is_string());
            assert!(!holds(&made.body, ANNA), "{path}, {door}: the answer holds the password");
        }
    }
    assert!(!holds(&links_file(&cli), ANNA));
}

#[test]
fn an_administrators_invitation_is_read_again_without_its_token_which_still_works() {
    let cli = library();
    let (server, anna) = served(&cli, QUIET, &[]);
    let asked = json!({ "name": "Cleo", "role": "administrator", "own_library": false, "current": ANNA });
    let (id, token) = invite(&server, &anna, asked);
    let again = read_invitation(&server, &anna, &id);
    assert_eq!(again.status, 200, "{}", text(&again));
    let said = again.json();
    assert_eq!(said["invitation"]["state"], "live");
    assert_eq!(said["invitation"]["role"], "administrator");
    assert!(said.get("token").is_none() && !holds(&again.body, &token), "{said}");
    let listed = server.request("/api/v1/invitations", &with(&anna));
    assert!(!holds(&listed.body, &token), "{}", text(&listed));
    // The link shown when it was made joins.
    assert_eq!(join(&server, &token, "cleo", BEN).status, 201);
    assert_eq!(account_named(&server, &anna, "cleo")["role"], "administrator");
}

#[test]
fn inviting_a_member_asks_for_no_password_and_does_not_look_at_one() {
    let cli = library();
    let (server, anna) = served(&cli, QUIET, &[]);
    invite(&server, &anna, reader_invitation());
    let mut body = reader_invitation();
    body["current"] = json!("not it");
    invite(&server, &anna, body.clone());
    body["current"] = json!(7);
    let odd = server.post("/api/v1/invitations", &body.to_string(), &with(&anna));
    assert_eq!(odd.status, 400, "{}", text(&odd));
}

// ---- Guessing a link is slowed like guessing a password ---------------------------------------

#[test]
fn many_wrong_links_from_one_address_are_answered_429_while_a_right_link_from_another_address_works() {
    let cli = library();
    let (server, anna) = served(&cli, LOCKING, &["--trust-proxy", "127.0.0.1"]);
    let (_, token) = invite(&server, &anna, reader_invitation());
    let from = |forwarded: &'static str| [("X-Forwarded-For", forwarded)];
    let wrong = [
        format!("fi1_{}", "1".repeat(64)),
        "guess".to_owned(),
        format!("fr1_{}", "2".repeat(64)),
    ];
    let paths = ["/api/join/look", "/api/join/look", "/api/reset/look"];
    for (path, guess) in paths.iter().zip(&wrong) {
        let reply = server.post(path, &json!({ "token": guess }).to_string(), &from("10.0.0.1"));
        assert_eq!(reply.status, 404, "{path}: {}", text(&reply));
    }
    let body = json!({ "token": token }).to_string();
    let slowed = server.post("/api/join/look", &body, &from("10.0.0.1"));
    assert_eq!(slowed.status, 429, "{}", text(&slowed));
    assert!(slowed.header("retry-after").is_some());
    let joining = json!({ "token": token, "login": "ben", "name": "Ben", "password": BEN }).to_string();
    assert_eq!(server.post("/api/join", &joining, &from("10.0.0.1")).status, 429);

    let looked = server.post("/api/join/look", &body, &from("10.0.0.2"));
    assert_eq!(looked.status, 200, "{}", text(&looked));
    let joined = server.post("/api/join", &joining, &from("10.0.0.2"));
    assert_eq!(joined.status, 201, "{}", text(&joined));
}

// ---- From a phone, and a damaged document -----------------------------------------------------

#[test]
fn an_administrator_s_device_token_makes_an_invitation() {
    let cli = library();
    let (server, _) = served(&cli, QUIET, &[]);
    let (device, _) = server.device_login("anna", ANNA, "phone");
    let bearer = format!("Bearer {device}");
    let body = reader_invitation().to_string();
    let reply = server.bare(
        "POST",
        "/api/v1/invitations",
        &[("Authorization", bearer.as_str())],
        Some(&body),
    );
    assert_eq!(reply.status, 201, "{}", text(&reply));
    let token = reply.json()["token"].as_str().unwrap().to_owned();
    assert_eq!(join(&server, &token, "ben", BEN).status, 201);
}

#[test]
fn the_server_refuses_to_start_on_a_damaged_links_document_and_leaves_it_as_it_was() {
    let cli = library();
    let path = cli.data().join("meta/system/links.json");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let damaged = b"{\"v\": 1, \"links\": [ not json".to_vec();
    std::fs::write(&path, &damaged).unwrap();
    let mut child = cli.spawn(&["serve", "--port", "0", "--json"]);
    let began = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        if began.elapsed() > Duration::from_secs(30) {
            let _ = child.kill();
            panic!("the server started on a damaged links.json");
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    let output = child.wait_with_output().unwrap();
    let said = String::from_utf8_lossy(&output.stderr);
    // A problem found in the data, as for a damaged account document.
    assert_eq!(status.code(), Some(1), "{said}");
    assert!(said.contains("meta/system/links.json"), "{said}");
    assert!(
        String::from_utf8_lossy(&output.stdout).trim().is_empty(),
        "it announced itself"
    );
    assert_eq!(std::fs::read(&path).unwrap(), damaged);
}

#[test]
fn an_invitation_with_groups_makes_a_joiner_who_reads_a_library_granted_to_one_of_them() {
    let cli = library();
    // There is no route for groups yet: make one, and grant it `trips`, before serving.
    let group = {
        let inst = fotela_core::Instance::open(&cli.data(), fotela_core::Env::default()).unwrap();
        let group = inst.group_create("Cousins".into(), Vec::new()).unwrap().unwrap().1;
        inst.library_share(
            "trips",
            fotela_core::sharing::Grantee::Group(group.clone()),
            Some(fotela_protocol::Level::Reader),
        )
        .unwrap()
        .unwrap();
        group.to_string()
    };
    let (server, anna) = served(&cli, QUIET, &[]);
    let mut body = reader_invitation();
    body["grants"] = json!([]);
    body["groups"] = json!([group]);
    let reply = server.post("/api/v1/invitations", &body.to_string(), &with(&anna));
    assert_eq!(reply.status, 201, "{}", text(&reply));
    let said = reply.json();
    assert_eq!(
        said["invitation"]["groups"],
        json!([{ "group_id": group, "name": "Cousins" }])
    );
    let token = said["token"].as_str().unwrap().to_owned();
    let id = said["invitation"]["link_id"].as_str().unwrap().to_owned();
    assert_eq!(
        read_invitation(&server, &anna, &id).json()["invitation"]["groups"],
        json!([{ "group_id": group, "name": "Cousins" }])
    );

    let joined = join(&server, &token, "ben", BEN);
    assert_eq!(joined.status, 201, "{}", text(&joined));
    // No grant of his own: `trips` is his through the group, written with his account.
    assert_eq!(account_named(&server, &anna, "ben")["grants"], json!([]));
    let doc = fotela_protocol::AccountsDoc::parse(&accounts_file(&cli)).unwrap();
    let ben = doc.accounts.iter().find(|a| a.login == "ben").unwrap();
    assert_eq!(doc.groups[0].members, std::slice::from_ref(&ben.account_id));
    let granted = fotela_core::sharing::effective_grants(&doc, ben);
    assert_eq!(granted.len(), 1);
    assert_eq!(granted[0].level, fotela_protocol::Level::Reader);
    // And the server lets him read it, and only it.
    let cookie = cookie_of(&joined);
    let trips = server.request("/api/v1/libraries/trips/timeline", &with(&cookie));
    assert_eq!(trips.status, 200, "{}", text(&trips));
    let family = server.request("/api/v1/libraries/family/timeline", &with(&cookie));
    assert_eq!(family.status, 404, "{}", text(&family));
}

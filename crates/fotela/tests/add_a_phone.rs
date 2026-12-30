//! What the `add-a-phone` specification promises of the server (OpenSpec change `add-a-phone`),
//! asked of the real binary: a person signed in on the page gets a one-time code, and the phone
//! that reads it is logged in as that account with nothing typed.

use crate::common;
use common::*;
use fotela_protocol::Timestamp;
use serde_json::{Value, json};
use std::ffi::OsStr;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const ANNA: &str = "anna's long password";
const BEA: &str = "bea's long password";
const HOME: &str = "https://photos.example";
/// Listening on this computer behind a proxy: what a page at a loopback address and a phone both reach.
const BEHIND_A_PROXY: [&str; 4] = ["--listen", "127.0.0.1:0", "--origin", HOME];

/// Cheap hashes, and nothing slowed: the tests that send many need their answers.
const QUIET: &str = "password_memory_kib=64,password_passes=1,login_delay_after=1000,login_lock_after=1000";
/// Cheap hashes and the default throttle.
const CHEAP: &str = "password_memory_kib=64,password_passes=1";

fn text(reply: &Reply) -> String {
    String::from_utf8_lossy(&reply.body).into_owned()
}

/// A data directory with the administrator `anna` and the member `bea`.
fn people() -> Cli {
    let cli = Cli::new();
    cli.run_with_input(&["account", "create", "anna", "--admin"], &format!("{ANNA}\n"))
        .ok();
    cli.run_with_input(&["account", "create", "bea"], &format!("{BEA}\n")).ok();
    cli
}

fn serve_at(cli: &Cli, args: &[&str], tuning: &str) -> Server {
    Server::start_listening(cli, args, &[("FOTELA_DEBUG_TUNING", OsStr::new(tuning))])
}

fn serve(cli: &Cli, tuning: &str) -> Server {
    serve_at(cli, &BEHIND_A_PROXY, tuning)
}

fn ask_for_a_code(server: &Server, headers: &[(&str, &str)]) -> Reply {
    let reply = server.post("/api/v1/devices/code", "{}", headers);
    assert_eq!(reply.header("cache-control"), Some("no-store"), "{}", text(&reply));
    reply
}

/// The answer that makes a code, asked from the page with the session `cookie`.
fn made(server: &Server, cookie: &str) -> Value {
    let reply = ask_for_a_code(server, &[("Cookie", cookie)]);
    assert_eq!(reply.status, 201, "{}", text(&reply));
    reply.json()
}

fn code_for(server: &Server, cookie: &str) -> String {
    made(server, cookie)["code"].as_str().unwrap().to_owned()
}

fn cancel(server: &Server, cookie: &str) -> Reply {
    server.post("/api/v1/devices/code/cancel", "{}", &[("Cookie", cookie)])
}

/// The phone sends the code it read: no `Origin`, no cookie, no token.
fn trade(server: &Server, code: &str, name: &str) -> Reply {
    let body = json!({ "code": code, "name": name }).to_string();
    server.bare("POST", "/api/v1/devices", &[], Some(&body))
}

/// A phone that logged in with a code of the account whose session is `cookie`: its token.
fn phone_by_code(server: &Server, cookie: &str, name: &str) -> String {
    let reply = trade(server, &code_for(server, cookie), name);
    assert_eq!(reply.status, 201, "{}", text(&reply));
    reply.json()["token"].as_str().unwrap().to_owned()
}

fn by_token(server: &Server, path: &str, token: &str) -> Reply {
    let bearer = format!("Bearer {token}");
    server.bare("GET", path, &[("Authorization", &bearer)], None)
}

fn set_password(server: &Server, token: &str, body: &Value) -> Reply {
    let bearer = format!("Bearer {token}");
    let body = body.to_string();
    server.bare("POST", "/api/v1/account/password", &[("Authorization", &bearer)], Some(&body))
}

/// The devices of the account whose session is `cookie`.
fn devices(server: &Server, cookie: &str) -> Vec<Value> {
    let reply = server.request("/api/v1/devices", &[("Cookie", cookie)]);
    assert_eq!(reply.status, 200, "{}", text(&reply));
    reply.json()["devices"].as_array().unwrap().clone()
}

/// The one answer of every code that does not work.
#[track_caller]
fn is_dead(reply: &Reply) {
    assert_eq!(reply.status, 404, "{}", text(reply));
    assert_eq!(
        reply.json(),
        json!({ "error": "this code does not work", "code": "not_found" })
    );
}

/// Change bea's account as the administrator `anna`.
fn change_bea(server: &Server, anna: &str, change: &Value) {
    let listed = server.request("/api/v1/accounts", &[("Cookie", anna)]).json();
    let accounts = listed["accounts"].as_array().unwrap();
    let bea = accounts.iter().find(|a| a["login"] == "bea").unwrap();
    let path = format!("/api/v1/accounts/{}", bea["account_id"].as_str().unwrap());
    let reply = server.post(&path, &change.to_string(), &[("Cookie", anna)]);
    assert_eq!(reply.status, 200, "{}", text(&reply));
}

fn unix_now() -> i64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    i64::try_from(since.as_secs()).unwrap()
}

fn holds(haystack: &[u8], needle: &str) -> bool {
    haystack.windows(needle.len()).any(|w| w == needle.as_bytes())
}

#[test]
fn a_code_comes_with_an_address_and_an_end_five_minutes_away() {
    let cli = people();
    let server = serve(&cli, QUIET);
    let bea = server.login("bea", BEA);
    let before = unix_now();
    let made = made(&server, &bea);
    let after = unix_now();
    let code = made["code"].as_str().unwrap();
    assert!(code.starts_with("pc1_") && code.len() == 4 + 64, "{code}");
    assert_eq!(made["origin"], HOME);
    let ends = Timestamp::parse(made["ends"].as_str().unwrap()).unwrap().unix_seconds();
    assert!(
        (before + 299..=after + 300).contains(&ends),
        "{ends} is not five minutes after {before}"
    );
    assert_eq!(made.as_object().unwrap().len(), 3, "{made}");
}

#[test]
fn a_phone_logs_in_with_a_code_and_no_password() {
    let cli = people();
    let server = serve(&cli, QUIET);
    let bea = server.login("bea", BEA);
    let reply = trade(&server, &code_for(&server, &bea), "  Bea's phone ");
    assert_eq!(reply.status, 201, "{}", text(&reply));
    assert_eq!(reply.header("cache-control"), Some("no-store"));
    assert!(reply.header("set-cookie").is_none(), "{:?}", reply.headers);
    let said = reply.json();
    assert_eq!(said["account"]["login"], "bea");
    let token = said["token"].as_str().unwrap();
    assert_eq!(by_token(&server, "/api/v1/session", token).json()["account"]["login"], "bea");

    let listed = devices(&server, &bea);
    assert_eq!(listed.len(), 1, "{listed:?}");
    assert_eq!(listed[0]["device_id"], said["device_id"]);
    assert_eq!(listed[0]["name"], "Bea's phone");
    assert_eq!(listed[0]["by"], "code");
    // The phone is revoked like any other, on the page.
    let revoke = format!("/api/v1/devices/{}", said["device_id"].as_str().unwrap());
    assert_eq!(server.change("DELETE", &revoke, "", &[("Cookie", &bea)]).status, 204);
    assert_eq!(by_token(&server, "/api/v1/libraries", token).status, 401);
}

#[test]
fn a_device_that_logged_in_with_the_password_is_not_listed_as_added_by_a_code() {
    let cli = people();
    let server = serve(&cli, QUIET);
    server.device_login("bea", BEA, "Bea's phone");
    let listed = devices(&server, &server.login("bea", BEA));
    assert!(listed[0].get("by").is_none(), "{listed:?}");
}

#[test]
fn a_phone_added_by_a_code_can_make_a_code_for_the_next_one() {
    let cli = people();
    let server = serve(&cli, QUIET);
    let bea = server.login("bea", BEA);
    let bearer = format!("Bearer {}", phone_by_code(&server, &bea, "first"));
    let reply = server.bare("POST", "/api/v1/devices/code", &[("Authorization", &bearer)], Some("{}"));
    assert_eq!(reply.status, 201, "{}", text(&reply));
    assert_eq!(reply.json()["origin"], HOME, "an app has no address of its own");
    assert_eq!(trade(&server, reply.json()["code"].as_str().unwrap(), "second").status, 201);
    let by: Vec<Value> = devices(&server, &bea).iter().map(|d| d["by"].clone()).collect();
    assert_eq!(by, ["code", "code"]);
}

#[test]
fn nobody_gets_a_code_without_a_session() {
    let cli = people();
    {
        let server = serve(&cli, QUIET);
        assert_eq!(ask_for_a_code(&server, &[]).status, 401);
        assert_eq!(server.post("/api/v1/devices/code/cancel", "{}", &[]).status, 401);
    }
    // Nobody is asked to log in here, and there is no account to log a phone in to.
    let nobody_logs_in = Server::start_args(&cli, &["--no-login"]);
    let no_account = Cli::new();
    let no_account = Server::start(&no_account);
    for server in [&nobody_logs_in, &no_account] {
        let reply = ask_for_a_code(server, &[]);
        assert_eq!(reply.status, 400, "{}", text(&reply));
        assert_eq!(server.post("/api/v1/devices/code/cancel", "{}", &[]).status, 204);
    }
}

#[test]
fn two_phones_with_one_code_get_one_token() {
    let cli = people();
    let server = serve(&cli, QUIET);
    let bea = server.login("bea", BEA);
    for round in 1..=10 {
        let code = code_for(&server, &bea);
        let together = std::sync::Barrier::new(2);
        let replies: Vec<Reply> = std::thread::scope(|scope| {
            let phones = ["one", "two"].map(|name| {
                let (server, code, together) = (&server, &code, &together);
                scope.spawn(move || {
                    together.wait();
                    trade(server, code, name)
                })
            });
            phones.into_iter().map(|p| p.join().unwrap()).collect()
        });
        let (got, not): (Vec<&Reply>, Vec<&Reply>) = replies.iter().partition(|r| r.status == 201);
        assert_eq!((got.len(), not.len()), (1, 1), "round {round}");
        is_dead(not[0]);
        assert_eq!(devices(&server, &bea).len(), round);
    }
}

#[test]
fn a_second_code_ends_the_first() {
    let cli = people();
    let server = serve(&cli, QUIET);
    let (anna, bea) = (server.login("anna", ANNA), server.login("bea", BEA));
    let first = code_for(&server, &bea);
    let annas = code_for(&server, &anna);
    let second = code_for(&server, &bea);
    is_dead(&trade(&server, &first, "phone"));
    assert_eq!(trade(&server, &second, "phone").json()["account"]["login"], "bea");
    assert_eq!(trade(&server, &annas, "phone").json()["account"]["login"], "anna");
}

#[test]
fn cancelling_ends_ones_own_code_and_is_the_same_answer_without_one() {
    let cli = people();
    let server = serve(&cli, QUIET);
    let (anna, bea) = (server.login("anna", ANNA), server.login("bea", BEA));
    let code = code_for(&server, &bea);
    assert_eq!(cancel(&server, &anna).status, 204);
    assert_eq!(trade(&server, &code, "phone").status, 201, "cancelled by someone else");
    let code = code_for(&server, &bea);
    for _ in 0..2 {
        assert_eq!(cancel(&server, &bea).status, 204);
        is_dead(&trade(&server, &code, "phone"));
    }
}

#[test]
fn a_code_ends_after_its_life() {
    let cli = people();
    let server = serve(&cli, &format!("{QUIET},sign_in_life_ms=500"));
    let bea = server.login("bea", BEA);
    let code = code_for(&server, &bea);
    std::thread::sleep(Duration::from_millis(1000));
    is_dead(&trade(&server, &code, "phone"));
    assert!(devices(&server, &bea).is_empty());
}

#[test]
fn a_restart_forgets_every_code() {
    let cli = people();
    let code = {
        let server = serve(&cli, QUIET);
        code_for(&server, &server.login("bea", BEA))
    };
    is_dead(&trade(&serve(&cli, QUIET), &code, "phone"));
}

#[test]
fn a_password_change_voids_a_code() {
    let cli = people();
    let server = serve(&cli, QUIET);
    let (anna, bea) = (server.login("anna", ANNA), server.login("bea", BEA));
    let by_bea = code_for(&server, &bea);
    let new = "bea's second password";
    let body = json!({ "current": BEA, "new": new }).to_string();
    let changed = server.post("/api/v1/account/password", &body, &[("Cookie", &bea)]);
    assert_eq!(changed.status, 204, "{}", text(&changed));
    is_dead(&trade(&server, &by_bea, "phone"));

    let before_the_reset = code_for(&server, &bea);
    change_bea(
        &server,
        &anna,
        &json!({ "password": "bea's third password", "current": ANNA }),
    );
    is_dead(&trade(&server, &before_the_reset, "phone"));
    let bea = server.login("bea", "bea's third password");
    assert!(devices(&server, &bea).is_empty());
}

#[test]
fn disabling_the_account_voids_a_code_also_once_it_is_enabled_again() {
    let cli = people();
    let server = serve(&cli, QUIET);
    let (anna, bea) = (server.login("anna", ANNA), server.login("bea", BEA));
    let while_disabled = code_for(&server, &bea);
    change_bea(&server, &anna, &json!({ "disabled": true }));
    is_dead(&trade(&server, &while_disabled, "phone"));
    change_bea(&server, &anna, &json!({ "disabled": false }));

    let bea = server.login("bea", BEA);
    let from_before = code_for(&server, &bea);
    change_bea(&server, &anna, &json!({ "disabled": true }));
    change_bea(&server, &anna, &json!({ "disabled": false }));
    is_dead(&trade(&server, &from_before, "phone"));
    assert!(devices(&server, &server.login("bea", BEA)).is_empty());
}

#[test]
fn a_code_that_is_unknown_or_no_code_at_all_is_the_same_404() {
    let cli = people();
    let server = serve(&cli, QUIET);
    for code in [&format!("pc1_{}", "0".repeat(64)), "nonsense", ""] {
        is_dead(&trade(&server, code, "phone"));
    }
}

#[test]
fn a_bad_name_or_a_mixed_body_is_refused_and_does_not_use_the_code_up() {
    let cli = people();
    let server = serve(&cli, QUIET);
    let bea = server.login("bea", BEA);
    let code = code_for(&server, &bea);
    let long = "x".repeat(300);
    for body in [
        json!({ "code": code, "name": "  " }),
        json!({ "code": code, "name": long }),
        json!({ "code": code }),
        json!({ "code": code, "name": 7 }),
        json!({ "code": [code], "name": "phone" }),
        json!({ "code": null, "name": "phone", "login": "bea", "password": BEA }),
        json!({ "code": code, "name": "phone", "login": "bea" }),
        json!({ "code": code, "name": "phone", "login": "bea", "password": BEA }),
        json!({ "name": "phone" }),
    ] {
        let reply = server.bare("POST", "/api/v1/devices", &[], Some(&body.to_string()));
        assert_eq!(reply.status, 400, "{body}: {}", text(&reply));
    }
    assert!(devices(&server, &bea).is_empty());
    assert_eq!(trade(&server, &code, "phone").status, 201);
}

#[test]
fn unknown_codes_from_one_address_are_slowed_and_the_password_login_there_is_not() {
    let cli = people();
    let server = serve(&cli, CHEAP);
    let mut dead = 0;
    let slowed = loop {
        let reply = trade(&server, "pc1_guess", "phone");
        if reply.status == 429 {
            break reply;
        }
        is_dead(&reply);
        dead += 1;
        assert!(dead <= 20, "no unknown code was slowed");
    };
    assert!(dead >= 5, "{dead}");
    assert!(slowed.header("retry-after").is_some());
    server.device_login("bea", BEA, "Bea's phone");
}

#[test]
fn a_phone_added_by_a_code_needs_the_old_password_to_set_a_new_one() {
    let cli = people();
    let new = "bea's password from the phone";
    let (phone, other, bea) = {
        let server = serve(&cli, QUIET);
        let bea = server.login("bea", BEA);
        let phone = phone_by_code(&server, &bea, "by a code");
        let (other, _) = server.device_login("bea", BEA, "by the password");
        (phone, other, bea)
    };
    // The server started again: how the phone was added is in the account document.
    let server = serve(&cli, QUIET);
    let refused = set_password(&server, &phone, &json!({ "new": new }));
    assert_eq!(refused.status, 400, "{}", text(&refused));
    assert_eq!(refused.json()["code"], "current_needed");
    let wrong = set_password(&server, &phone, &json!({ "current": "not it", "new": new }));
    assert_eq!(wrong.status, 403, "{}", text(&wrong));
    assert_eq!(wrong.json()["code"], "wrong_current");
    // Nothing changed: the old password logs in, every device and session stays.
    let again = server.login("bea", BEA);
    for token in [&phone, &other] {
        assert_eq!(by_token(&server, "/api/v1/devices", token).status, 200);
    }
    assert_eq!(devices(&server, &again).len(), 2);

    let changed = set_password(&server, &phone, &json!({ "current": BEA, "new": new }));
    assert_eq!(changed.status, 204, "{}", text(&changed));
    server.login("bea", new);
    assert_eq!(
        by_token(&server, "/api/v1/devices", &phone).status,
        200,
        "the phone stays logged in"
    );
    assert_eq!(by_token(&server, "/api/v1/devices", &other).status, 401);
    for cookie in [&bea, &again] {
        assert_eq!(server.request("/api/v1/devices", &[("Cookie", cookie)]).status, 401);
    }
    // It is still a phone a code added.
    let second = set_password(&server, &phone, &json!({ "new": "bea's password once more" }));
    assert_eq!(second.status, 400, "{}", text(&second));
}

#[test]
fn a_phone_a_code_added_to_an_administrators_account_cannot_take_the_server_without_the_password() {
    let cli = people();
    let server = serve(&cli, QUIET);
    let anna = server.login("anna", ANNA);
    let phone = phone_by_code(&server, &anna, "by a code");
    let bearer = format!("Bearer {phone}");
    let listed = by_token(&server, "/api/v1/accounts", &phone).json();
    let id = |login: &str| {
        let accounts = listed["accounts"].as_array().unwrap();
        let found = accounts.iter().find(|a| a["login"] == login).unwrap();
        found["account_id"].as_str().unwrap().to_owned()
    };
    let (own, beas) = (id("anna"), id("bea"));
    let meta = cli.data().join("meta/system");
    let written = || ["accounts.json", "links.json"].map(|name| std::fs::read(meta.join(name)).ok());
    let before = written();
    for (path, body) in [
        (
            format!("/api/v1/accounts/{own}"),
            json!({ "password": "anna's, from the phone" }),
        ),
        (
            format!("/api/v1/accounts/{beas}"),
            json!({ "password": "bea's, from the phone" }),
        ),
        (format!("/api/v1/accounts/{beas}"), json!({ "role": "administrator" })),
        (format!("/api/v1/accounts/{own}/reset"), json!({})),
        (
            "/api/v1/invitations".to_owned(),
            json!({ "name": "Mallory", "role": "administrator" }),
        ),
        (
            "/api/v1/accounts".to_owned(),
            json!({ "login": "mallory", "name": "Mallory", "role": "administrator", "password": "mallory's own" }),
        ),
    ] {
        let refused = server.bare("POST", &path, &[("Authorization", &bearer)], Some(&body.to_string()));
        assert_eq!(refused.status, 400, "{path} {body}: {}", text(&refused));
        assert_eq!(refused.json()["code"], "current_needed", "{path} {body}");
    }
    assert_eq!(written(), before);
    server.login("anna", ANNA);
}

#[test]
fn a_phone_added_in_a_way_this_version_does_not_know_needs_the_old_password_too() {
    let cli = people();
    let phone = {
        let server = serve(&cli, QUIET);
        phone_by_code(&server, &server.login("bea", BEA), "phone")
    };
    let file = cli.data().join("meta/system/accounts.json");
    let written = std::fs::read_to_string(&file).unwrap();
    let newer = written.replace("\"by\": \"code\"", "\"by\": \"passkey\"");
    assert_ne!(newer, written);
    std::fs::write(&file, &newer).unwrap();
    let server = serve(&cli, QUIET);
    let refused = set_password(&server, &phone, &json!({ "new": "bea's password from the phone" }));
    assert_eq!(
        (refused.status, refused.json()["code"].as_str()),
        (400, Some("current_needed"))
    );
    // A rewrite keeps the word.
    server.device_login("bea", BEA, "another");
    let rewritten = std::fs::read_to_string(&file).unwrap();
    assert!(
        rewritten.contains("another") && rewritten.contains("\"by\": \"passkey\""),
        "{rewritten}"
    );
}

#[test]
fn a_code_made_at_a_loopback_address_names_one_a_phone_can_reach() {
    let cli = people();
    let args = [
        "--listen",
        "127.0.0.1:0",
        "--origin",
        "http://nas.local:8470",
        "--origin",
        HOME,
    ];
    let server = serve_at(&cli, &args, QUIET);
    let port = server.addr.rsplit(':').next().unwrap().to_owned();
    let anna = server.login("anna", ANNA);
    for (page, named) in [
        (format!("http://127.0.0.1:{port}"), HOME),
        (format!("http://localhost:{port}"), HOME),
        // A page a phone can reach names itself, https or not.
        ("http://nas.local:8470".to_owned(), "http://nas.local:8470"),
        (HOME.to_owned(), HOME),
    ] {
        let reply = ask_for_a_code(&server, &[("Cookie", &anna), ("Origin", &page)]);
        assert_eq!(reply.status, 201, "{page}: {}", text(&reply));
        assert_eq!(reply.json()["origin"], named, "{page}");
    }
    // The guard does not look at the `Origin` of a token, so an unknown one is not passed on.
    let bearer = format!("Bearer {}", server.device_login("anna", ANNA, "phone").0);
    let headers = [("Authorization", bearer.as_str()), ("Origin", "https://evil.example")];
    let reply = server.bare("POST", "/api/v1/devices/code", &headers, Some("{}"));
    assert_eq!(reply.json()["origin"], HOME, "{}", text(&reply));
}

#[test]
fn a_server_only_this_computer_reaches_makes_no_code() {
    let cli = people();
    let share = ["--share-listen", "127.0.0.1:0", "--share-origin", "https://share.example"];
    let mut args = vec!["--listen", "127.0.0.1:0"];
    for with_a_share_address in [false, true] {
        if with_a_share_address {
            // Guests reach that one, and a phone is no guest.
            args.extend(share);
        }
        let server = serve_at(&cli, &args, QUIET);
        let bea = server.login("bea", BEA);
        let reply = ask_for_a_code(&server, &[("Cookie", &bea)]);
        assert_eq!(reply.status, 409, "{}", text(&reply));
        let said = reply.json();
        assert_eq!(said["code"], "no_address");
        assert_eq!(said.as_object().unwrap().len(), 2, "{said}");
    }
}

#[test]
fn an_address_given_to_the_server_while_it_runs_is_the_one_a_code_names() {
    let cli = people();
    // A free port: another process could take it before the server does, which is not expected here.
    let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
    cli.run(&["listen", "set", "--port", &free.port().to_string()]).ok();
    let server = serve_at(&cli, &[], QUIET);
    let anna = server.login("anna", ANNA);
    assert_eq!(ask_for_a_code(&server, &[("Cookie", &anna)]).json()["code"], "no_address");
    let setting = json!({ "listen": server.addr, "origins": [HOME], "trust_proxy": [], "password": ANNA });
    let moved = server.post("/api/admin/listen", &setting.to_string(), &[("Cookie", &anna)]);
    assert_eq!(moved.status, 200, "{}", text(&moved));
    let kept = server.post("/api/admin/listen/confirm", "{}", &[("Cookie", &anna)]);
    assert_eq!(kept.status, 204, "{}", text(&kept));
    assert_eq!(made(&server, &anna)["origin"], HOME);
}

#[test]
fn another_sites_page_cannot_use_a_code() {
    let cli = people();
    let server = serve(&cli, QUIET);
    let bea = server.login("bea", BEA);
    let evil = ("Origin", "https://evil.example");
    let code = code_for(&server, &bea);
    let body = json!({ "code": code, "name": "phone" }).to_string();
    let foreign = server.bare("POST", "/api/v1/devices", &[evil], Some(&body));
    assert_eq!(foreign.status, 403, "{}", text(&foreign));
    // What a page may send across sites without asking first is not JSON.
    let form = server.bare("POST", "/api/v1/devices", &[("Content-Type", "text/plain")], Some(&body));
    assert_eq!(form.status, 415, "{}", text(&form));
    // Nor can it make a code, or end one, with the session of whoever looks at it.
    for path in ["/api/v1/devices/code", "/api/v1/devices/code/cancel"] {
        assert_eq!(server.post(path, "{}", &[("Cookie", &bea), evil]).status, 403, "{path}");
    }
    assert!(devices(&server, &bea).is_empty());
    assert_eq!(trade(&server, &code, "phone").status, 201, "the code was still there");
}

#[test]
fn no_code_is_in_the_data_directory_the_output_or_another_answer() {
    let cli = people();
    let tuning = format!("{QUIET},sign_in_life_ms=1500");
    let (server, captured) =
        Server::start_captured_listening(&cli, &BEHIND_A_PROXY, &[("FOTELA_DEBUG_TUNING", OsStr::new(&tuning))]);
    let bea = server.login("bea", BEA);
    let mut answers: Vec<Reply> = Vec::new();
    // Without its prefix, so that a code written without it is found too.
    let mut codes: Vec<String> = Vec::new();
    let mut tokens: Vec<String> = Vec::new();
    for end in ["used", "cancelled", "refused", "replaced", "left to end"] {
        let code = code_for(&server, &bea);
        codes.push(code["pc1_".len()..].to_owned());
        match end {
            "used" => {
                let reply = trade(&server, &code, "phone");
                assert_eq!(reply.status, 201, "{}", text(&reply));
                tokens.push(reply.json()["token"].as_str().unwrap().to_owned());
                answers.push(reply);
            }
            "cancelled" => answers.push(cancel(&server, &bea)),
            "refused" => answers.push(trade(&server, &code, " ")),
            "replaced" => {
                let second = code_for(&server, &bea);
                codes.push(second["pc1_".len()..].to_owned());
            }
            _ => std::thread::sleep(Duration::from_millis(1600)),
        }
        if end != "refused" {
            let reply = trade(&server, &code, "phone");
            is_dead(&reply);
            answers.push(reply);
        }
        answers.push(server.request("/api/v1/devices", &[("Cookie", &bea)]));
    }
    for answer in &answers {
        for code in &codes {
            assert!(!holds(&answer.body, code), "an answer's body holds a code");
            assert!(
                answer.headers.iter().all(|(_, value)| !value.contains(code)),
                "a header holds a code"
            );
        }
    }
    drop(server);
    let output = captured.finish();
    assert!(holds(&output, "serving at"), "the server's output was not captured");
    let mut files = vec![("the server's output".to_owned(), output)];
    for rel in cli.files("") {
        let bytes = std::fs::read(cli.data().join(&rel)).unwrap();
        files.push((rel, bytes));
    }
    assert!(
        files
            .iter()
            .any(|(rel, bytes)| rel.ends_with("accounts.json") && holds(bytes, "\"by\": \"code\"")),
        "the phone is not in the files looked through"
    );
    for (name, bytes) in &files {
        for secret in codes.iter().chain(&tokens) {
            assert!(!holds(bytes, secret), "{name} holds a code or a token");
        }
    }
}

/// The phone never knew the password. What it may do is what its person may on the page: no password is
/// asked for these three, and what deletes files still wants one.
#[test]
fn an_administrators_phone_adds_folders_and_moves_photos_in_but_has_no_files_deleted_without_the_password() {
    let cli = people();
    let folder = |name: &str| {
        let dir = cli.dir.path().join(name);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    };
    let server = serve(&cli, QUIET);
    let ask = |token: &str, path: &str, body: &Value| {
        let bearer = format!("Bearer {token}");
        let body = body.to_string();
        server.bare("POST", path, &[("Authorization", &bearer)], Some(&body))
    };
    let library = json!({ "slug": "films", "external_root": folder("films") });
    let watched = json!({ "dir": folder("camera"), "library": "family", "delete_after_import": false });
    let export = json!({ "source": "takeout", "folder": folder("export"), "library": "family", "apply": false });
    let deleting = json!({ "dir": folder("card"), "library": "family", "delete_after_import": true });
    let bea = phone_by_code(&server, &server.login("bea", BEA), "bea's");
    let anna = phone_by_code(&server, &server.login("anna", ANNA), "anna's");
    for (path, body, status) in [
        ("/api/admin/watch", &deleting, 400),
        ("/api/admin/libraries", &library, 201),
        ("/api/admin/watch", &watched, 201),
        ("/api/admin/migrate", &export, 202),
    ] {
        assert_eq!(ask(&bea, path, body).status, 403, "a member's phone: {path}");
        let reply = ask(&anna, path, body);
        assert_eq!(reply.status, status, "{path}: {}", text(&reply));
    }
}

//! What the `phone-sign-in` specification promises of the sign-in routes (OpenSpec change
//! `phone-sign-in`), asked of the real binary: a browser starts a request and waits, a phone
//! that is signed in looks the code up and approves it by picking the browser's number.

use crate::common;
use common::*;
use fotela_protocol::Timestamp;
use serde_json::{Value, json};
use std::ffi::OsStr;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const ANNA: &str = "anna's long password";
const BEA: &str = "bea's long password";

/// Cheap hashes, and nothing slowed: the tests that send many need their answers.
const QUIET: &str = "batch_files=4,durable=0,segment_max_records=3,password_memory_kib=64,password_passes=1,\
                     login_delay_after=1000,login_lock_after=1000";
/// Cheap hashes and the default throttle.
const CHEAP: &str = "batch_files=4,durable=0,segment_max_records=3,password_memory_kib=64,password_passes=1";
const DEAD: &str = "this sign-in does not work";

/// One answer kept to look through: its headers and its body.
type Kept = (Vec<(String, String)>, Vec<u8>);

fn text(reply: &Reply) -> String {
    String::from_utf8_lossy(&reply.body).into_owned()
}

/// Every answer of the sign-in routes, whatever its status, is not to be kept by a cache.
#[track_caller]
fn no_store(reply: Reply) -> Reply {
    assert_eq!(
        reply.header("cache-control"),
        Some("no-store"),
        "{}: {}",
        reply.status,
        text(&reply)
    );
    reply
}

/// A data directory with the administrator `anna` and the member `bea`.
fn people() -> Cli {
    let cli = Cli::new();
    cli.run_with_input(&["account", "create", "anna", "--admin"], &format!("{ANNA}\n"))
        .ok();
    cli.run_with_input(&["account", "create", "bea"], &format!("{BEA}\n")).ok();
    cli
}

fn serve(cli: &Cli, tuning: &str) -> Server {
    Server::start_plain(cli, &[("FOTELA_DEBUG_TUNING", OsStr::new(tuning))]).0
}

/// Bea's phone: a device token as the `Authorization` header's value.
fn phone(server: &Server) -> String {
    format!("Bearer {}", server.device_login("bea", BEA, "Bea's phone").0)
}

fn auth(phone: &str) -> Vec<(&str, &str)> {
    vec![("Authorization", phone)]
}

fn unix_now() -> i64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    i64::try_from(since.as_secs()).unwrap()
}

/// A started request: 201, no cookie, and an end five minutes (the default life) away.
fn start(server: &Server) -> Value {
    let reply = no_store(server.post("/api/v1/sign-in", "{}", &[("User-Agent", "Firefox on a test")]));
    assert_eq!(reply.status, 201, "{}", text(&reply));
    assert!(reply.header("set-cookie").is_none(), "a start sets no cookie");
    reply.json()
}

fn wait(server: &Server, secret: &str) -> Reply {
    no_store(server.post("/api/v1/sign-in/wait", &json!({ "secret": secret }).to_string(), &[]))
}

fn cancel(server: &Server, secret: &str) -> Reply {
    no_store(server.post("/api/v1/sign-in/cancel", &json!({ "secret": secret }).to_string(), &[]))
}

fn look(server: &Server, phone: &str, code: &str) -> Reply {
    no_store(server.post("/api/v1/sign-in/look", &json!({ "code": code }).to_string(), &auth(phone)))
}

fn answer(server: &Server, phone: &str, code: &str, number: Option<u64>) -> Reply {
    let body = match number {
        Some(n) => json!({ "code": code, "answer": "yes", "number": n }),
        None => json!({ "code": code, "answer": "no" }),
    };
    no_store(server.post("/api/v1/sign-in/approve", &body.to_string(), &auth(phone)))
}

/// Bea's account id, as the administrator `anna` (whose cookie is given) sees it.
fn bea_id(server: &Server, anna: &str) -> String {
    let listed = server.request("/api/v1/accounts", &[("Cookie", anna)]);
    listed.json()["accounts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["login"] == "bea")
        .unwrap()["account_id"]
        .as_str()
        .unwrap()
        .to_owned()
}

#[test]
fn a_started_request_has_a_code_a_number_a_secret_and_an_end_five_minutes_away() {
    let cli = people();
    let server = serve(&cli, QUIET);
    let before = unix_now();
    let started = start(&server);
    let after = unix_now();
    let code = started["code"].as_str().unwrap();
    assert!(code.starts_with("si1_") && code.len() == 4 + 64, "{code}");
    assert_eq!(started["secret"].as_str().unwrap().len(), 64);
    assert!((10..=99).contains(&started["number"].as_u64().unwrap()));
    let ends = Timestamp::parse(started["ends"].as_str().unwrap()).unwrap().unix_seconds();
    assert!(
        (before + 299..=after + 300).contains(&ends),
        "{ends} is not five minutes after {before}"
    );
}

#[test]
fn a_phone_approves_and_the_waiting_browser_gets_a_session_at_once() {
    let cli = people();
    let server = serve(&cli, QUIET);
    let phone = phone(&server);
    let started = start(&server);
    let secret = started["secret"].as_str().unwrap().to_owned();
    let code = started["code"].as_str().unwrap().to_owned();

    let (reply, approved_at) = std::thread::scope(|scope| {
        let waiting = scope.spawn(|| wait(&server, &secret));
        std::thread::sleep(Duration::from_millis(300));
        let asking = look(&server, &phone, &code);
        assert_eq!(asking.status, 200, "{}", text(&asking));
        let approved_at = Instant::now();
        let approved = answer(&server, &phone, &code, started["number"].as_u64());
        assert_eq!(approved.status, 204, "{}", text(&approved));
        (waiting.join().unwrap(), approved_at)
    });
    assert_eq!(reply.status, 200, "{}", text(&reply));
    // The wait is held for 25 s when nothing wakes it.
    assert!(approved_at.elapsed() < Duration::from_secs(1));
    assert_eq!(reply.json()["account"]["login"], "bea");
    let cookie = reply
        .header("set-cookie")
        .expect("a cookie")
        .split(';')
        .next()
        .unwrap()
        .to_owned();
    let who = server.request("/api/v1/session", &[("Cookie", &cookie)]);
    assert_eq!(who.status, 200);
    assert_eq!(who.json()["account"]["login"], "bea");
    // The session is given once, and the code is used.
    let again = wait(&server, &secret);
    assert_eq!(again.status, 404);
    assert!(again.header("set-cookie").is_none());
    let approved_again = answer(&server, &phone, &code, started["number"].as_u64());
    assert_eq!(approved_again.status, 404, "{}", text(&approved_again));
}

#[test]
fn a_waiting_browser_is_told_nothing_has_happened_yet() {
    let cli = people();
    let server = serve(&cli, &format!("{QUIET},sign_in_wait_ms=300"));
    let started = start(&server);
    let at = Instant::now();
    let reply = wait(&server, started["secret"].as_str().unwrap());
    assert_eq!(reply.status, 202, "{}", text(&reply));
    assert_eq!(reply.json(), json!({ "state": "waiting" }));
    assert!(at.elapsed() >= Duration::from_millis(250));
}

#[test]
fn the_code_alone_gives_no_session() {
    let cli = people();
    let server = serve(&cli, QUIET);
    let phone = phone(&server);
    let started = start(&server);
    let code = started["code"].as_str().unwrap();
    assert_eq!(answer(&server, &phone, code, started["number"].as_u64()).status, 204);
    for asked in [code, &code["si1_".len()..]] {
        let reply = wait(&server, asked);
        assert_eq!(reply.status, 404);
        assert!(reply.header("set-cookie").is_none());
    }
    // The approval is still there for the browser that holds the secret.
    assert_eq!(wait(&server, started["secret"].as_str().unwrap()).status, 200);
}

#[test]
fn a_refused_request_gives_no_session() {
    let cli = people();
    let server = serve(&cli, QUIET);
    let phone = phone(&server);
    let started = start(&server);
    let no = answer(&server, &phone, started["code"].as_str().unwrap(), None);
    assert_eq!(no.status, 204, "{}", text(&no));
    let reply = wait(&server, started["secret"].as_str().unwrap());
    assert_eq!(reply.status, 403);
    assert_eq!(reply.json()["code"], "refused");
    assert!(reply.header("set-cookie").is_none());
}

#[test]
fn a_wrong_number_ends_the_request_and_the_right_one_then_finds_none() {
    let cli = people();
    let server = serve(&cli, QUIET);
    let phone = phone(&server);
    let started = start(&server);
    let code = started["code"].as_str().unwrap();
    let right = started["number"].as_u64().unwrap();
    let wrong = if right == 10 { 11 } else { 10 };
    let reply = answer(&server, &phone, code, Some(wrong));
    assert_eq!(reply.status, 403);
    assert_eq!(reply.json()["code"], "wrong_number");
    let again = answer(&server, &phone, code, Some(right));
    assert_eq!(again.status, 404);
    assert_eq!(text(&again), text(&look(&server, &phone, code)));
    let waited = wait(&server, started["secret"].as_str().unwrap());
    assert_eq!(waited.status, 403);
    assert_eq!(waited.json()["code"], "refused");
    assert!(waited.header("set-cookie").is_none());
}

#[test]
fn the_phone_is_offered_three_numbers_one_of_them_the_browsers() {
    let cli = people();
    let server = serve(&cli, QUIET);
    let phone = phone(&server);
    for _ in 0..5 {
        let started = start(&server);
        let asking = look(&server, &phone, started["code"].as_str().unwrap());
        assert_eq!(asking.status, 200);
        let said = asking.json();
        let choices: Vec<u64> = said["choices"]
            .as_array()
            .unwrap()
            .iter()
            .map(|n| n.as_u64().unwrap())
            .collect();
        assert_eq!(choices.len(), 3);
        assert!(choices.contains(&started["number"].as_u64().unwrap()));
        assert!(choices.iter().all(|n| (10..=99).contains(n)));
        assert!(choices[0] != choices[1] && choices[1] != choices[2] && choices[0] != choices[2]);
        assert_eq!(said["browser"], "Firefox on a test");
        assert_eq!(said["address"], "127.0.0.1");
        assert!(said["started"].as_str().unwrap().ends_with('Z'));
    }
}

#[test]
fn looking_up_a_code_leaves_the_browser_waiting() {
    let cli = people();
    let server = serve(&cli, &format!("{QUIET},sign_in_wait_ms=200"));
    let phone = phone(&server);
    let started = start(&server);
    let code = started["code"].as_str().unwrap();
    let secret = started["secret"].as_str().unwrap();
    for _ in 0..2 {
        assert_eq!(look(&server, &phone, code).status, 200);
        let waited = wait(&server, secret);
        assert_eq!(waited.status, 202, "{}", text(&waited));
        assert!(waited.header("set-cookie").is_none());
    }
    // The approval says nothing back: only `start` and `look` carry the number.
    let approved = answer(&server, &phone, code, started["number"].as_u64());
    assert_eq!(approved.status, 204);
    assert!(approved.body.is_empty());
}

#[test]
fn the_code_does_not_hold_the_number() {
    // Two given digits turn up somewhere in 64 random hex characters about one time in five, so
    // one code may hold its number by chance; forty codes that all hold theirs do not.
    let cli = people();
    let server = serve(&cli, QUIET);
    let rounds = 40;
    let (mut decimal, mut hexadecimal) = (0, 0);
    for _ in 0..rounds {
        let started = start(&server);
        let code = started["code"].as_str().unwrap();
        let number = started["number"].as_u64().unwrap();
        decimal += usize::from(code["si1_".len()..].contains(&number.to_string()));
        hexadecimal += usize::from(code["si1_".len()..].contains(&format!("{number:02x}")));
    }
    assert!(decimal < 30, "{decimal} of {rounds} codes hold their number");
    assert!(
        hexadecimal < 30,
        "{hexadecimal} of {rounds} codes hold their number in hexadecimal"
    );
}

#[test]
fn a_request_ends_after_its_life() {
    let cli = people();
    let server = serve(&cli, &format!("{QUIET},sign_in_life_ms=800"));
    let phone = phone(&server);
    let started = start(&server);
    let code = started["code"].as_str().unwrap();
    assert_eq!(look(&server, &phone, code).status, 200);
    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!(look(&server, &phone, code).status, 404);
    let waited = wait(&server, started["secret"].as_str().unwrap());
    assert_eq!(waited.status, 404);
    assert!(waited.header("set-cookie").is_none());
    assert_eq!(answer(&server, &phone, code, started["number"].as_u64()).status, 404);
}

#[test]
fn an_unknown_used_or_ended_code_is_the_same_404() {
    let cli = people();
    let server = serve(&cli, &format!("{QUIET},sign_in_life_ms=800"));
    let phone = phone(&server);
    let ended = start(&server);
    let used = start(&server);
    let used_code = used["code"].as_str().unwrap();
    assert_eq!(answer(&server, &phone, used_code, used["number"].as_u64()).status, 204);
    std::thread::sleep(Duration::from_millis(1500));
    let unknown = format!("si1_{}", "0".repeat(64));
    let replies: Vec<Reply> = [ended["code"].as_str().unwrap(), used_code, &unknown, "nonsense"]
        .into_iter()
        .map(|code| look(&server, &phone, code))
        .collect();
    for reply in &replies {
        assert_eq!(reply.status, 404);
        assert_eq!(text(reply), text(&replies[0]));
        assert!(text(reply).contains(DEAD));
    }
    let approving = answer(&server, &phone, &unknown, Some(10));
    assert_eq!((approving.status, text(&approving)), (404, text(&replies[0])));
    let refusing = answer(&server, &phone, &unknown, None);
    assert_eq!((refusing.status, text(&refusing)), (404, text(&replies[0])));
    let waiting = wait(&server, &"0".repeat(64));
    assert_eq!((waiting.status, text(&waiting)), (404, text(&replies[0])));
}

#[test]
fn starting_too_many_requests_from_one_address_is_slowed() {
    let cli = people();
    let server = serve(&cli, CHEAP);
    let mut ok = 0;
    let slowed = loop {
        let reply = no_store(server.post("/api/v1/sign-in", "{}", &[]));
        if reply.status == 429 {
            break reply;
        }
        assert_eq!(reply.status, 201);
        ok += 1;
        assert!(ok <= 20, "no start was slowed");
    };
    assert!(ok >= 5, "{ok}");
    assert!(slowed.header("retry-after").is_some());
}

#[test]
fn starts_slowed_from_one_address_slow_neither_the_last_browser_nor_a_phone_at_that_address() {
    // Browser and phone both come from 127.0.0.1 here, as from a home's one public address.
    let cli = people();
    let server = serve(&cli, CHEAP);
    let phone = phone(&server);
    let mut last = Value::Null;
    loop {
        let reply = no_store(server.post("/api/v1/sign-in", "{}", &[]));
        if reply.status == 429 {
            break;
        }
        assert_eq!(reply.status, 201);
        last = serde_json::from_slice(&reply.body).unwrap();
    }
    let code = last["code"].as_str().unwrap();
    assert_eq!(look(&server, &phone, code).status, 200);
    assert_eq!(answer(&server, &phone, code, last["number"].as_u64()).status, 204);
    let taken = wait(&server, last["secret"].as_str().unwrap());
    assert_eq!(taken.status, 200, "{}", text(&taken));
}

#[test]
fn unknown_codes_and_secrets_from_one_address_are_slowed() {
    let cli = people();
    let server = serve(&cli, CHEAP);
    let phone = phone(&server);
    let unknown = format!("si1_{}", "0".repeat(64));
    let mut dead = 0;
    let slowed = loop {
        let reply = if dead % 2 == 0 {
            look(&server, &phone, &unknown)
        } else {
            wait(&server, &"0".repeat(64))
        };
        if reply.status == 429 {
            break reply;
        }
        assert_eq!(reply.status, 404, "{}", text(&reply));
        dead += 1;
        assert!(dead <= 20, "no unknown code or secret was slowed");
    };
    assert!(dead >= 5, "{dead}");
    assert!(slowed.header("retry-after").is_some());
}

#[test]
fn a_session_given_forgives_the_starts_of_its_address() {
    // From the 5th failure on, the next one waits: four starts, then a session, then five more
    // starts are all let through only if the session wiped the first four out.
    let cli = people();
    let server = serve(&cli, CHEAP);
    let phone = phone(&server);
    let mut last = Value::Null;
    for _ in 0..4 {
        last = start(&server);
    }
    let code = last["code"].as_str().unwrap();
    assert_eq!(answer(&server, &phone, code, last["number"].as_u64()).status, 204);
    assert_eq!(wait(&server, last["secret"].as_str().unwrap()).status, 200);
    for n in 0..5 {
        let reply = no_store(server.post("/api/v1/sign-in", "{}", &[]));
        assert_eq!(reply.status, 201, "start {n} after the session: {}", text(&reply));
    }
}

#[test]
fn a_disabled_account_cannot_approve() {
    let cli = people();
    let server = serve(&cli, &format!("{QUIET},sign_in_wait_ms=300"));
    let phone = phone(&server);
    let anna = server.login("anna", ANNA);
    let bea = bea_id(&server, &anna);
    let started = start(&server);
    assert_eq!(look(&server, &phone, started["code"].as_str().unwrap()).status, 200);
    let disabled = server.post(
        &format!("/api/v1/accounts/{bea}"),
        r#"{"disabled": true}"#,
        &[("Cookie", &anna)],
    );
    assert_eq!(disabled.status, 200, "{}", text(&disabled));
    let code = started["code"].as_str().unwrap();
    assert_eq!(look(&server, &phone, code).status, 401);
    assert_eq!(answer(&server, &phone, code, started["number"].as_u64()).status, 401);
    let waited = wait(&server, started["secret"].as_str().unwrap());
    assert_eq!(waited.status, 202, "{}", text(&waited));
    assert!(waited.header("set-cookie").is_none());
}

#[test]
fn a_browser_approved_by_an_account_disabled_since_gets_no_session() {
    let cli = people();
    let server = serve(&cli, QUIET);
    let phone = phone(&server);
    let anna = server.login("anna", ANNA);
    let bea = bea_id(&server, &anna);
    let started = start(&server);
    let code = started["code"].as_str().unwrap();
    assert_eq!(answer(&server, &phone, code, started["number"].as_u64()).status, 204);
    let disabled = server.post(
        &format!("/api/v1/accounts/{bea}"),
        r#"{"disabled": true}"#,
        &[("Cookie", &anna)],
    );
    assert_eq!(disabled.status, 200, "{}", text(&disabled));
    let secret = started["secret"].as_str().unwrap();
    for asked in ["first", "again"] {
        let waited = wait(&server, secret);
        assert_eq!(waited.status, 404, "{asked}: {}", text(&waited));
        assert!(text(&waited).contains(DEAD), "{asked}");
        assert!(waited.header("set-cookie").is_none(), "{asked}");
    }
}

#[test]
fn a_browser_approved_before_a_password_reset_gets_no_session() {
    let cli = people();
    let server = serve(&cli, QUIET);
    let phone = phone(&server);
    let anna = server.login("anna", ANNA);
    let bea = bea_id(&server, &anna);
    let started = start(&server);
    let code = started["code"].as_str().unwrap();
    assert_eq!(answer(&server, &phone, code, started["number"].as_u64()).status, 204);
    // The reset that shuts out whoever was let in by mistake comes before the browser collects.
    let reset = server.post(
        &format!("/api/v1/accounts/{bea}"),
        &json!({ "password": "bea's password after the reset", "current": ANNA }).to_string(),
        &[("Cookie", &anna)],
    );
    assert_eq!(reset.status, 200, "{}", text(&reset));
    let waited = wait(&server, started["secret"].as_str().unwrap());
    assert_eq!(waited.status, 404, "{}", text(&waited));
    assert!(waited.header("set-cookie").is_none());
}

#[test]
fn only_the_secret_cancels_a_request() {
    let cli = people();
    let server = serve(&cli, QUIET);
    let phone = phone(&server);
    let started = start(&server);
    let code = started["code"].as_str().unwrap();
    let secret = started["secret"].as_str().unwrap();
    let zeros = "0".repeat(64);
    for not_the_secret in [code, &code["si1_".len()..], &zeros] {
        let reply = cancel(&server, not_the_secret);
        assert_eq!(reply.status, 204, "{}", text(&reply));
        assert_eq!(look(&server, &phone, code).status, 200, "cancelled by {not_the_secret}");
    }
    assert_eq!(cancel(&server, secret).status, 204);
    assert_eq!(look(&server, &phone, code).status, 404);
    assert_eq!(wait(&server, secret).status, 404);
}

#[test]
fn a_restart_forgets_every_request() {
    let cli = people();
    let mut server = serve(&cli, QUIET);
    let started = start(&server);
    server.child.kill().unwrap();
    server.child.wait().unwrap();
    let again = serve(&cli, QUIET);
    let phone = phone(&again);
    assert_eq!(look(&again, &phone, started["code"].as_str().unwrap()).status, 404);
    assert_eq!(wait(&again, started["secret"].as_str().unwrap()).status, 404);
}

#[test]
fn a_malformed_approval_is_a_bad_request() {
    let cli = people();
    let server = serve(&cli, QUIET);
    let phone = phone(&server);
    let code = start(&server)["code"].as_str().unwrap().to_owned();
    for body in [
        json!({ "code": code, "answer": "maybe" }),
        json!({ "code": code, "answer": "yes" }),
        json!({ "code": code, "answer": "yes", "number": "12" }),
        json!({ "code": code, "answer": "no", "number": 12 }),
        json!({ "code": code }),
    ] {
        let reply = server.post("/api/v1/sign-in/approve", &body.to_string(), &auth(&phone));
        assert_eq!(reply.status, 400, "{body}: {}", text(&reply));
    }
    assert_eq!(look(&server, &phone, &code).status, 200);
}

#[test]
fn no_code_or_secret_is_in_the_data_directory_or_any_output() {
    let cli = people();
    let tuning = format!("{QUIET},sign_in_wait_ms=200,sign_in_life_ms=2000");
    let (server, captured) = Server::start_captured(&cli, &[], &[("FOTELA_DEBUG_TUNING", OsStr::new(&tuning))]);
    let phone = phone(&server);
    // The 64 hex characters of each code (so a code logged without its prefix is found too) and
    // each secret; besides them, for the files and the output, the device token and the session.
    let mut secrets: Vec<String> = Vec::new();
    let mut tokens: Vec<String> = vec![phone["Bearer ".len()..].to_owned()];
    let mut answers: Vec<Kept> = Vec::new();
    let mut keep = |reply: Reply| {
        answers.push((reply.headers.clone(), reply.body.clone()));
        reply
    };
    for round in 0..5 {
        let started = start(&server);
        let code = started["code"].as_str().unwrap().to_owned();
        let secret = started["secret"].as_str().unwrap().to_owned();
        let number = started["number"].as_u64();
        secrets.push(code["si1_".len()..].to_owned());
        secrets.push(secret.clone());
        keep(look(&server, &phone, &code));
        match round {
            0 => assert_eq!(keep(answer(&server, &phone, &code, number)).status, 204),
            1 => assert_eq!(keep(answer(&server, &phone, &code, None)).status, 204),
            2 => {
                let wrong = number.map(|n| if n == 10 { 11 } else { 10 });
                assert_eq!(keep(answer(&server, &phone, &code, wrong)).status, 403);
            }
            // Left to end.
            4 => std::thread::sleep(Duration::from_millis(2100)),
            _ => {}
        }
        let waited = keep(wait(&server, &secret));
        let expected = [200, 403, 403, 202, 404][round];
        assert_eq!(waited.status, expected, "round {round}: {}", text(&waited));
        if round == 0 {
            let cookie = waited.header("set-cookie").expect("a cookie");
            let token = cookie.split(';').next().unwrap().split('=').nth(1).unwrap();
            tokens.push(token.to_owned());
        }
        keep(cancel(&server, &secret));
        keep(look(&server, &phone, &code));
    }
    for (headers, body) in &answers {
        for secret in &secrets {
            assert!(!holds(body, secret), "an answer's body holds {secret}");
            for (name, value) in headers {
                assert!(!value.contains(secret.as_str()), "the answer's {name} holds {secret}");
            }
        }
    }
    let mut server = server;
    server.child.kill().unwrap();
    server.child.wait().unwrap();
    let output = captured.finish();
    assert!(holds(&output, "serving at"), "the server's output was not captured");
    let names = list(&cli.data());
    assert!(
        names.iter().any(|rel| rel.ends_with("sessions.json")),
        "the session was not kept, so the files are not all there: {names:?}"
    );
    let mut files = vec![("the server's output".to_owned(), output)];
    for rel in names {
        if let Ok(bytes) = std::fs::read(cli.data().join(&rel)) {
            files.push((rel, bytes));
        }
    }
    for (name, bytes) in &files {
        for needle in secrets.iter().chain(&tokens) {
            assert!(!holds(bytes, needle), "{name} holds {needle}");
        }
    }
}

fn holds(haystack: &[u8], needle: &str) -> bool {
    haystack.windows(needle.len()).any(|w| w == needle.as_bytes())
}

//! Logging in and out of `fotela serve`, the first administrator, changing
//! one's own password, and how guessing is slowed.

use crate::common;
use common::*;
use std::ffi::OsStr;
use std::time::Duration;

const PASSWORD: &str = "correct horse";
const NEW_PASSWORD: &str = "battery staple";

/// Waits short enough for a test: three failures delay by 300 ms, six lock for 1.5 s.
const TUNED: &str = "batch_files=4,durable=0,segment_max_records=3,password_memory_kib=64,password_passes=1,\
                     login_delay_after=3,login_delay_max_ms=300,login_lock_after=6,login_lock_ms=1500";

fn create_account(cli: &Cli) {
    cli.run_with_input(&["account", "create", "anna", "--admin"], "correct horse\n")
        .ok();
}

/// The first delay is a whole second (`min(1000, login_delay_max_ms)`): what a
/// test that must land inside it can be given. The lock is far longer than any test.
const DELAYED: &str = "batch_files=4,durable=0,segment_max_records=3,password_memory_kib=64,password_passes=1,\
                       login_delay_after=3,login_delay_max_ms=60000,login_lock_after=6,login_lock_ms=600000";

/// Three failures lock the pair for ten minutes: no test can outlast it, so
/// whether an attempt is refused does not depend on how fast the machine is.
const LOCKING: &str = "batch_files=4,durable=0,segment_max_records=3,password_memory_kib=64,password_passes=1,\
                       login_delay_after=3,login_delay_max_ms=60000,login_lock_after=3,login_lock_ms=600000";

/// A data directory with the administrator `anna`, served with `tuning`.
fn served(tuning: &str) -> (Cli, Server) {
    let cli = Cli::new();
    create_account(&cli);
    let (server, _) = Server::start_plain_args(&cli, &[], &[("FOTELA_DEBUG_TUNING", OsStr::new(tuning))]);
    (cli, server)
}

/// A data directory with the administrator `anna`, served with the short waits.
fn tuned() -> (Cli, Server) {
    served(TUNED)
}

fn attempt(server: &Server, login: &str, password: &str) -> Reply {
    let body = serde_json::json!({ "login": login, "password": password }).to_string();
    server.post("/api/v1/session", &body, &[])
}

fn change_password(server: &Server, cookie: &str, current: &str, new: &str) -> Reply {
    let body = serde_json::json!({ "current": current, "new": new }).to_string();
    server.post("/api/v1/account/password", &body, &[("Cookie", cookie)])
}

fn log_out(server: &Server, cookie: &str) -> Reply {
    server.change("DELETE", "/api/v1/session", "{}", &[("Cookie", cookie)])
}

fn port(server: &Server) -> &str {
    server.addr.rsplit(':').next().unwrap()
}

#[track_caller]
fn is_wrong_login(reply: &Reply, what: &str) {
    assert_eq!(reply.status, 401, "{what}: {}", String::from_utf8_lossy(&reply.body));
    assert_eq!(
        reply.json(),
        serde_json::json!({ "error": "wrong login name or password", "code": "wrong_login" }),
        "{what}"
    );
}

#[track_caller]
fn is_told_to_wait(reply: &Reply, what: &str) {
    assert_eq!(reply.status, 429, "{what}: {}", String::from_utf8_lossy(&reply.body));
    assert_eq!(
        reply.json(),
        serde_json::json!({ "error": "too many attempts; try again later", "code": "too_many_attempts" }),
        "{what}"
    );
    let seconds: u64 = reply
        .header("retry-after")
        .unwrap_or_else(|| panic!("{what}: no retry-after"))
        .parse()
        .unwrap();
    assert!(seconds >= 1, "{what}: retry-after {seconds}");
    assert!(reply.header("set-cookie").is_none(), "{what}");
}

#[test]
fn the_session_route_says_setup_is_possible_while_there_is_no_account() {
    let cli = Cli::new();
    {
        let server = Server::start(&cli);
        let reply = server.get("/api/v1/session");
        assert_eq!(reply.status, 200);
        assert_eq!(reply.header("cache-control"), Some("no-store"));
        assert_eq!(reply.json(), serde_json::json!({ "setup": true, "no_login": false }));
    }
    create_account(&cli);
    let server = Server::start(&cli);
    assert_eq!(
        server.get("/api/v1/session").json(),
        serde_json::json!({ "setup": false, "no_login": false })
    );
}

#[test]
fn the_first_administrator_can_be_created_once_and_is_logged_in() {
    let cli = Cli::new();
    {
        let server = Server::start(&cli);
        let cookie = server.setup("Anna", "Anna Example", PASSWORD);
        assert_eq!(server.request("/api/v1/libraries", &[("Cookie", &cookie)]).status, 200);
        assert_eq!(server.get("/api/v1/libraries").status, 401);
        let session = server.request("/api/v1/session", &[("Cookie", &cookie)]).json();
        assert_eq!(session["setup"], false);
        let account = &session["account"];
        assert_eq!(account["login"], "anna");
        assert_eq!(account["name"], "Anna Example");
        assert_eq!(account["role"], "administrator");
        assert_eq!(account.as_object().unwrap().len(), 4, "{account}");

        let body = serde_json::json!({ "login": "bert", "name": "Bert", "password": PASSWORD }).to_string();
        for cookie in ["", cookie.as_str()] {
            let again = server.post("/api/setup", &body, &[("Cookie", cookie)]);
            assert_eq!(again.status, 409, "{}", String::from_utf8_lossy(&again.body));
            assert_eq!(
                again.json(),
                serde_json::json!({ "error": "an account already exists", "code": "conflict" })
            );
            assert!(again.header("set-cookie").is_none());
        }
    }
    let list = cli.run(&["account", "list", "--json"]).ok().json();
    let accounts = list["accounts"].as_array().unwrap();
    assert_eq!(accounts.len(), 1, "{list}");
    assert_eq!(accounts[0]["login"], "anna");
    assert_eq!(accounts[0]["role"], "administrator");
}

#[test]
fn the_right_password_opens_a_session_and_the_cookie_is_http_only_and_same_site_strict() {
    let cli = Cli::new();
    create_account(&cli);
    let server = Server::start(&cli);
    let reply = attempt(&server, "anna", PASSWORD);
    assert_eq!(reply.status, 200, "{}", String::from_utf8_lossy(&reply.body));
    assert_eq!(reply.header("cache-control"), Some("no-store"));
    assert_eq!(reply.json()["account"]["login"], "anna");
    let set = reply.header("set-cookie").unwrap();
    let mut parts = set.split("; ");
    let (name, token) = parts.next().unwrap().split_once('=').unwrap();
    assert_eq!(name, format!("fotela_session_{}", port(&server)), "{set}");
    assert!(name.ends_with(port(&server)), "{set}");
    assert_eq!(token.len(), 64, "{set}");
    assert!(token.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')), "{set}");
    let attributes: Vec<&str> = parts.collect();
    for wanted in ["HttpOnly", "SameSite=Strict", "Path=/"] {
        assert!(attributes.contains(&wanted), "{set}");
    }
    // Thirty days, the default idle time of a session.
    assert!(attributes.contains(&"Max-Age=2592000"), "{set}");
    assert!(!set.to_ascii_lowercase().contains("secure"), "{set}");
}

#[test]
fn a_wrong_password_and_an_unknown_login_get_the_same_answer() {
    let cli = Cli::new();
    create_account(&cli);
    let server = Server::start(&cli);
    let wrong = attempt(&server, "anna", "correct horsf");
    let unknown = attempt(&server, "nobody", "correct horse");
    is_wrong_login(&wrong, "a wrong password");
    is_wrong_login(&unknown, "an unknown login");
    assert_eq!(wrong.body, unknown.body);
    let without_date = |reply: &Reply| {
        let mut headers: Vec<(String, String)> = reply.headers.iter().filter(|(n, _)| n != "date").cloned().collect();
        headers.sort();
        headers
    };
    assert_eq!(without_date(&wrong), without_date(&unknown));
    assert!(wrong.header("set-cookie").is_none());
}

#[test]
fn the_login_name_is_not_case_sensitive() {
    let cli = Cli::new();
    create_account(&cli);
    let server = Server::start(&cli);
    for login in ["ANNA", "Anna", "anna"] {
        let cookie = server.login(login, PASSWORD);
        let session = server.request("/api/v1/session", &[("Cookie", &cookie)]).json();
        assert_eq!(session["account"]["login"], "anna", "{login}");
    }
}

#[test]
fn a_session_opens_what_was_401_without_it() {
    let cli = Cli::new();
    cli.import().ok();
    create_account(&cli);
    let server = Server::start(&cli);
    let paths = [
        "/api/v1/libraries",
        "/api/v1/libraries/family/timeline",
        "/api/watch",
        "/api/time-zones",
    ];
    for path in paths {
        assert_eq!(server.get(path).status, 401, "{path}");
    }
    let cookie = server.login("anna", PASSWORD);
    for path in paths {
        let reply = server.request(path, &[("Cookie", &cookie)]);
        assert_eq!(reply.status, 200, "{path}: {}", String::from_utf8_lossy(&reply.body));
    }
}

#[test]
fn logging_out_ends_the_session_and_clears_the_cookie() {
    let cli = Cli::new();
    create_account(&cli);
    let server = Server::start(&cli);
    let cookie = server.login("anna", PASSWORD);
    assert_eq!(server.request("/api/v1/libraries", &[("Cookie", &cookie)]).status, 200);
    let reply = log_out(&server, &cookie);
    assert_eq!(reply.status, 204, "{}", String::from_utf8_lossy(&reply.body));
    assert_eq!(reply.header("cache-control"), Some("no-store"));
    assert_eq!(
        reply.header("set-cookie"),
        Some(
            format!(
                "fotela_session_{}=; HttpOnly; SameSite=Strict; Path=/; Max-Age=0",
                port(&server)
            )
            .as_str()
        )
    );
    assert_eq!(server.request("/api/v1/libraries", &[("Cookie", &cookie)]).status, 401);
    assert_eq!(
        server.request("/api/v1/session", &[("Cookie", &cookie)]).json()["account"],
        serde_json::Value::Null
    );
}

#[test]
fn after_a_few_failures_the_next_attempt_must_wait() {
    // The two attempts after the 3rd failure must both be checked within the
    // one-second delay it starts. A machine too loaded for that gets a fresh
    // server and another try; one that never manages it fails the test.
    for _ in 0..3 {
        let (_cli, server) = served(DELAYED);
        for n in 1..=2 {
            is_wrong_login(&attempt(&server, "anna", "wrong password"), &format!("failure {n}"));
        }
        let start = std::time::Instant::now();
        let third = attempt(&server, "anna", "wrong password");
        let fourth = attempt(&server, "anna", "wrong password");
        let right = attempt(&server, "anna", PASSWORD);
        if start.elapsed() >= Duration::from_millis(1000) {
            continue;
        }
        is_wrong_login(&third, "failure 3");
        is_told_to_wait(&fourth, "the 4th attempt");
        is_told_to_wait(&right, "the right password");
        return;
    }
    panic!("three tries never made three attempts within one second; nothing was shown");
}

#[test]
fn after_the_lock_out_number_of_failures_the_right_password_is_refused_until_the_period_ends() {
    let (_cli, server) = tuned();
    for n in 1..=6 {
        // Past each delay (300 ms at most), so that every attempt is checked and counts.
        if n > 3 {
            std::thread::sleep(Duration::from_millis(400));
        }
        is_wrong_login(&attempt(&server, "anna", "wrong password"), &format!("failure {n}"));
    }
    std::thread::sleep(Duration::from_millis(400));
    is_told_to_wait(&attempt(&server, "anna", PASSWORD), "the right password, locked");
    std::thread::sleep(Duration::from_millis(1600));
    let reply = attempt(&server, "anna", PASSWORD);
    assert_eq!(reply.status, 200, "{}", String::from_utf8_lossy(&reply.body));
}

#[test]
fn a_success_clears_the_count() {
    // Three failures lock for ten minutes, so without the clearing the second
    // round's second failure is refused however slowly the test runs.
    let (_cli, server) = served(LOCKING);
    for round in 1..=2 {
        for n in 1..=2 {
            is_wrong_login(
                &attempt(&server, "anna", "wrong password"),
                &format!("round {round}, failure {n}"),
            );
        }
        let reply = attempt(&server, "anna", PASSWORD);
        assert_eq!(reply.status, 200, "round {round}: {}", String::from_utf8_lossy(&reply.body));
    }
}

#[test]
fn failures_for_one_login_name_do_not_slow_another() {
    let (_cli, server) = served(LOCKING);
    for n in 1..=3 {
        is_wrong_login(&attempt(&server, "nobody", "wrong password"), &format!("failure {n}"));
    }
    is_told_to_wait(&attempt(&server, "nobody", "wrong password"), "the guessed name");
    let reply = attempt(&server, "anna", PASSWORD);
    assert_eq!(reply.status, 200, "{}", String::from_utf8_lossy(&reply.body));
}

#[test]
fn a_person_can_change_their_password_and_their_other_sessions_end() {
    let cli = Cli::new();
    create_account(&cli);
    let server = Server::start(&cli);
    let asking = server.login("anna", PASSWORD);
    let other = server.login("anna", PASSWORD);
    let reply = change_password(&server, &asking, PASSWORD, NEW_PASSWORD);
    assert_eq!(reply.status, 204, "{}", String::from_utf8_lossy(&reply.body));
    assert_eq!(reply.header("cache-control"), Some("no-store"));
    assert_eq!(server.request("/api/v1/libraries", &[("Cookie", &asking)]).status, 200);
    assert_eq!(server.request("/api/v1/libraries", &[("Cookie", &other)]).status, 401);
    is_wrong_login(&attempt(&server, "anna", PASSWORD), "the old password");
    server.login("anna", NEW_PASSWORD);
}

#[test]
fn changing_a_password_needs_the_current_one() {
    let cli = Cli::new();
    create_account(&cli);
    let server = Server::start(&cli);
    let cookie = server.login("anna", PASSWORD);
    let reply = change_password(&server, &cookie, "not the password", NEW_PASSWORD);
    assert_eq!(reply.status, 403, "{}", String::from_utf8_lossy(&reply.body));
    assert_eq!(
        reply.json(),
        serde_json::json!({ "error": "the current password is wrong", "code": "wrong_current" })
    );
    assert_eq!(server.request("/api/v1/libraries", &[("Cookie", &cookie)]).status, 200);
    server.login("anna", PASSWORD);
    is_wrong_login(&attempt(&server, "anna", NEW_PASSWORD), "the password that was refused");
}

#[test]
fn the_right_current_password_clears_the_count_as_a_login_does() {
    // Three failures lock for ten minutes: without the clearing, the second
    // failure after the change would be refused.
    let (_cli, server) = served(LOCKING);
    let cookie = server.login("anna", PASSWORD);
    for n in 1..=2 {
        is_wrong_login(&attempt(&server, "anna", "wrong password"), &format!("failure {n}"));
    }
    let reply = change_password(&server, &cookie, PASSWORD, NEW_PASSWORD);
    assert_eq!(reply.status, 204, "{}", String::from_utf8_lossy(&reply.body));
    for n in 1..=2 {
        is_wrong_login(
            &attempt(&server, "anna", "wrong password"),
            &format!("failure {n} after the change"),
        );
    }
    server.login("anna", NEW_PASSWORD);
}

#[test]
fn a_new_password_that_is_too_short_is_refused() {
    let cli = Cli::new();
    create_account(&cli);
    let server = Server::start(&cli);
    let cookie = server.login("anna", PASSWORD);
    let reply = change_password(&server, &cookie, PASSWORD, "short");
    assert_eq!(reply.status, 400, "{}", String::from_utf8_lossy(&reply.body));
    assert_eq!(
        reply.json(),
        serde_json::json!({ "error": "a password is 8 to 256 bytes", "code": "bad_request" })
    );
    server.login("anna", PASSWORD);
}

#[test]
fn a_body_that_is_not_what_the_route_expects_is_400() {
    let cli = Cli::new();
    let server = Server::start(&cli);
    let bodies = |keys: [&str; 2]| {
        let [a, b] = keys;
        vec![
            "not json".to_owned(),
            format!("[\"{a}\",\"{b}\"]"),
            format!("{{\"{a}\":\"anna\",\"{b}\":\"{PASSWORD}\",\"extra\":\"x\"}}"),
            format!("{{\"{a}\":\"anna\",\"{b}\":5}}"),
            format!("{{\"{a}\":\"anna\"}}"),
        ]
    };
    #[track_caller]
    fn is_bad(reply: &Reply, what: &str) {
        assert_eq!(reply.status, 400, "{what}: {}", String::from_utf8_lossy(&reply.body));
        let error = reply.json()["error"].as_str().unwrap_or_default().to_owned();
        assert!(!error.is_empty(), "{what}");
        assert!(reply.header("set-cookie").is_none(), "{what}");
    }

    // While there is no account, so that the setup route reads its body.
    let mut setup = bodies(["login", "password"]);
    setup.extend([
        r#"{"login":"anna","name":"Anna","password":7}"#.to_owned(),
        format!("{{\"login\":\"anna\",\"name\":\"Anna\",\"password\":\"{PASSWORD}\",\"role\":\"member\"}}"),
    ]);
    for body in &setup {
        is_bad(&server.post("/api/setup", body, &[]), &format!("setup {body}"));
    }
    assert_eq!(server.get("/api/v1/session").json()["setup"], true);

    let cookie = server.setup("anna", "Anna", PASSWORD);
    for body in bodies(["login", "password"]) {
        is_bad(&server.post("/api/v1/session", &body, &[]), &format!("session {body}"));
    }
    for body in bodies(["current", "new"]) {
        let reply = server.post("/api/v1/account/password", &body, &[("Cookie", &cookie)]);
        is_bad(&reply, &format!("password {body}"));
    }
    // Nothing was changed or counted.
    server.login("anna", PASSWORD);
}

#[test]
fn a_login_from_another_sites_page_is_refused() {
    let cli = Cli::new();
    create_account(&cli);
    let server = Server::start(&cli);
    let body = serde_json::json!({ "login": "anna", "password": PASSWORD }).to_string();
    let reply = server.post("/api/v1/session", &body, &[("Origin", "http://evil.example")]);
    assert_eq!(reply.status, 403, "{}", String::from_utf8_lossy(&reply.body));
    assert!(reply.header("set-cookie").is_none());
}

#[test]
fn no_answer_carries_a_hash_or_the_password() {
    let cli = Cli::new();
    let server = Server::start(&cli);
    let mut replies = Vec::new();
    let setup = serde_json::json!({ "login": "anna", "name": "Anna", "password": PASSWORD }).to_string();
    replies.push(server.post("/api/setup", &setup, &[]));
    let first = replies[0].header("set-cookie").unwrap().split(';').next().unwrap().to_owned();
    replies.push(server.request("/api/v1/session", &[("Cookie", &first)]));
    replies.push(attempt(&server, "anna", "wrong password"));
    replies.push(attempt(&server, "anna", PASSWORD));
    let cookie = replies[3].header("set-cookie").unwrap().split(';').next().unwrap().to_owned();
    replies.push(change_password(&server, &cookie, "wrong password", NEW_PASSWORD));
    replies.push(change_password(&server, &cookie, PASSWORD, NEW_PASSWORD));
    replies.push(server.request("/api/v1/session", &[("Cookie", &cookie)]));
    replies.push(attempt(&server, "anna", NEW_PASSWORD));
    replies.push(log_out(&server, &cookie));
    let statuses: Vec<u16> = replies.iter().map(|r| r.status).collect();
    assert_eq!(statuses, [200, 200, 401, 200, 403, 204, 200, 200, 204]);
    for (i, reply) in replies.iter().enumerate() {
        let mut text = String::from_utf8_lossy(&reply.body).into_owned();
        for (name, value) in &reply.headers {
            text.push_str(&format!("\n{name}: {value}"));
        }
        for secret in [PASSWORD, NEW_PASSWORD, "$argon2"] {
            assert!(!text.contains(secret), "reply {i} carries {secret:?}: {text}");
        }
    }
}

#[test]
fn ten_logins_at_once_all_succeed() {
    let cli = Cli::new();
    create_account(&cli);
    let server = Server::start(&cli);
    let cookies: Vec<String> = std::thread::scope(|scope| {
        let threads: Vec<_> = (0..10).map(|_| scope.spawn(|| server.login("anna", PASSWORD))).collect();
        threads.into_iter().map(|t| t.join().unwrap()).collect()
    });
    let mut distinct = cookies.clone();
    distinct.sort();
    distinct.dedup();
    assert_eq!(distinct.len(), 10);
    for cookie in &cookies {
        assert_eq!(server.request("/api/v1/libraries", &[("Cookie", cookie)]).status, 200);
    }
}

// ---- Sessions kept across a restart ---------------------------------------------------------

/// The cookie `old` (made by another server) as `server` names it.
fn carried(server: &Server, old: &str) -> String {
    format!("fotela_session_{}={}", port(server), old.split_once('=').unwrap().1)
}

/// The account the session names, `null` when there is none.
fn who(server: &Server, cookie: &str) -> serde_json::Value {
    let reply = server.request("/api/v1/session", &[("Cookie", cookie)]);
    assert_eq!(reply.status, 200);
    reply.json()["account"].clone()
}

fn edit_account(cli: &Cli, index: usize, fields: serde_json::Value) {
    let path = cli.data().join("meta/system/accounts.json");
    let mut doc: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    for (key, value) in fields.as_object().unwrap() {
        doc["accounts"][index][key.as_str()] = value.clone();
    }
    let mut bytes = serde_json::to_vec_pretty(&doc).unwrap();
    bytes.push(b'\n');
    std::fs::write(path, bytes).unwrap();
}

#[test]
fn a_browser_stays_signed_in_across_a_restart() {
    let (cli, server) = tuned();
    let cookie = server.login("anna", PASSWORD);
    let before = who(&server, &cookie);
    assert_ne!(before, serde_json::Value::Null);
    drop(server);

    let (again, _) = Server::start_plain_args(&cli, &[], &[("FOTELA_DEBUG_TUNING", OsStr::new(TUNED))]);
    assert_eq!(who(&again, &carried(&again, &cookie)), before);
}

/// A second administrator, `bob`, whose session stands beside anna's: a restart that kept no
/// session at all would fail the tests that expect one of anna's to be gone.
fn add_bob(cli: &Cli) {
    cli.run_with_input(&["account", "create", "bob", "--admin"], "correct horse\n")
        .ok();
}

#[test]
fn logging_out_before_a_restart_stays_logged_out() {
    let (cli, server) = tuned();
    let cookie = server.login("anna", PASSWORD);
    let other = server.login("anna", PASSWORD);
    let before = who(&server, &other);
    assert_eq!(log_out(&server, &cookie).status, 204);
    drop(server);

    let (again, _) = Server::start_plain_args(&cli, &[], &[("FOTELA_DEBUG_TUNING", OsStr::new(TUNED))]);
    assert_eq!(who(&again, &carried(&again, &cookie)), serde_json::Value::Null);
    assert_eq!(who(&again, &carried(&again, &other)), before, "the other session");
}

#[test]
fn changing_ones_own_password_keeps_the_session_that_asked_across_a_restart() {
    let (cli, server) = tuned();
    let asking = server.login("anna", PASSWORD);
    let other = server.login("anna", PASSWORD);
    let before = who(&server, &asking);
    assert_eq!(change_password(&server, &asking, PASSWORD, NEW_PASSWORD).status, 204);
    drop(server);

    let (again, _) = Server::start_plain_args(&cli, &[], &[("FOTELA_DEBUG_TUNING", OsStr::new(TUNED))]);
    assert_eq!(who(&again, &carried(&again, &asking)), before);
    assert_eq!(who(&again, &carried(&again, &other)), serde_json::Value::Null);
}

#[test]
fn a_password_set_on_the_command_line_while_stopped_ends_the_old_sessions() {
    let cli = Cli::new();
    create_account(&cli);
    add_bob(&cli);
    let (server, _) = Server::start_plain_args(&cli, &[], &[("FOTELA_DEBUG_TUNING", OsStr::new(TUNED))]);
    let cookie = server.login("anna", PASSWORD);
    let bobs = server.login("bob", PASSWORD);
    let bob = who(&server, &bobs);
    drop(server);
    cli.run_with_input(&["account", "password", "anna"], "battery staple\n").ok();

    let (again, _) = Server::start_plain_args(&cli, &[], &[("FOTELA_DEBUG_TUNING", OsStr::new(TUNED))]);
    assert_eq!(who(&again, &carried(&again, &cookie)), serde_json::Value::Null);
    assert_eq!(who(&again, &carried(&again, &bobs)), bob, "bob's session");
    assert_eq!(attempt(&again, "anna", NEW_PASSWORD).status, 200);
}

#[test]
fn an_account_disabled_while_stopped_has_no_session_after_the_start() {
    let cli = Cli::new();
    create_account(&cli);
    add_bob(&cli);
    let (server, _) = Server::start_plain_args(&cli, &[], &[("FOTELA_DEBUG_TUNING", OsStr::new(TUNED))]);
    let cookie = server.login("anna", PASSWORD);
    let bobs = server.login("bob", PASSWORD);
    let bob = who(&server, &bobs);
    drop(server);
    edit_account(&cli, 0, serde_json::json!({ "disabled": true }));

    let (again, _) = Server::start_plain_args(&cli, &[], &[("FOTELA_DEBUG_TUNING", OsStr::new(TUNED))]);
    assert_eq!(who(&again, &carried(&again, &cookie)), serde_json::Value::Null);
    assert_eq!(who(&again, &carried(&again, &bobs)), bob, "bob's session");
}

#[test]
fn deleting_db_signs_everyone_out_and_nothing_else() {
    let (cli, server) = tuned();
    let cookie = server.login("anna", PASSWORD);
    let libraries = |server: &Server, cookie: &str| {
        let reply = server.request("/api/v1/libraries", &[("Cookie", cookie)]);
        assert_eq!(reply.status, 200);
        reply.json()
    };
    let before = libraries(&server, &cookie);
    drop(server);
    std::fs::remove_dir_all(cli.data().join("db")).unwrap();

    let (again, _) = Server::start_plain_args(&cli, &[], &[("FOTELA_DEBUG_TUNING", OsStr::new(TUNED))]);
    assert_eq!(who(&again, &carried(&again, &cookie)), serde_json::Value::Null);
    let fresh = again.login("anna", PASSWORD);
    assert_eq!(libraries(&again, &fresh), before);
}

#[test]
fn a_session_idle_too_long_is_gone_after_a_restart() {
    let tuning = format!("{TUNED},session_idle_ms=3000");
    let (cli, server) = served(&tuning);
    let cookie = server.login("anna", PASSWORD);
    std::thread::sleep(Duration::from_millis(3500));
    // Made just before the stop: still within its time after the start, which leaves the
    // restart three seconds.
    let recent = server.login("anna", PASSWORD);
    let before = who(&server, &recent);
    drop(server);

    let (again, _) = Server::start_plain_args(&cli, &[], &[("FOTELA_DEBUG_TUNING", OsStr::new(&tuning))]);
    assert_eq!(who(&again, &carried(&again, &cookie)), serde_json::Value::Null);
    assert_eq!(who(&again, &carried(&again, &recent)), before, "the recent session");
}

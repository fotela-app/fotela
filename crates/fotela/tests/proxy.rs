//! What the login throttle counts a request under behind a reverse proxy, and how many logins may wait to be checked.

use crate::common;
use common::*;
use std::ffi::OsStr;

const PASSWORD: &str = "correct horse";

/// Three wrong passwords lock a pair for ten minutes; nothing is delayed before that.
const LOCKING: &str = "password_memory_kib=64,password_passes=1,login_lock_after=3,login_delay_after=100,login_lock_ms=600000";

/// A data directory with the administrator `anna`, served with `args` after `--listen 127.0.0.1:0`.
fn served(args: &[&str]) -> (Cli, Server) {
    let cli = Cli::new();
    cli.run_with_input(&["account", "create", "anna", "--admin"], "correct horse\n")
        .ok();
    let mut all = vec!["--listen", "127.0.0.1:0"];
    all.extend_from_slice(args);
    let server = Server::start_listening(&cli, &all, &[("FOTELA_DEBUG_TUNING", OsStr::new(LOCKING))]);
    (cli, server)
}

/// A login with `password`, as if forwarded for `forwarded` (no header when empty).
fn attempt(server: &Server, password: &str, forwarded: &str) -> Reply {
    let body = serde_json::json!({ "login": "anna", "password": password }).to_string();
    server.post("/api/v1/session", &body, &[("X-Forwarded-For", forwarded)])
}

fn three_wrong(server: &Server, forwarded: &str) {
    for n in 0..3 {
        let reply = attempt(server, "wrong", forwarded);
        assert_eq!(reply.status, 401, "wrong password {n}");
    }
}

#[test]
fn behind_a_trusted_proxy_each_forwarded_address_is_counted_on_its_own() {
    let (_cli, server) = served(&["--trust-proxy", "127.0.0.1"]);
    three_wrong(&server, "10.0.0.1");
    assert_eq!(attempt(&server, "wrong", "10.0.0.1").status, 429);
    assert_eq!(attempt(&server, PASSWORD, "10.0.0.1").status, 429);
    assert_eq!(attempt(&server, PASSWORD, "10.0.0.2").status, 200);
}

#[test]
fn without_a_trusted_proxy_the_header_is_ignored() {
    let (_cli, server) = served(&[]);
    three_wrong(&server, "10.0.0.1");
    assert_eq!(attempt(&server, PASSWORD, "10.0.0.2").status, 429);
}

#[test]
fn only_the_last_forwarded_address_counts() {
    let (_cli, server) = served(&["--trust-proxy", "127.0.0.1"]);
    three_wrong(&server, "10.0.0.9");
    assert_eq!(attempt(&server, PASSWORD, "10.0.0.1, 10.0.0.9").status, 429);
    assert_eq!(attempt(&server, PASSWORD, "10.0.0.9, 10.0.0.1").status, 200);
}

#[test]
fn a_forwarded_address_that_is_not_one_falls_back_to_the_proxy() {
    let (_cli, server) = served(&["--trust-proxy", "127.0.0.1"]);
    assert_eq!(attempt(&server, "wrong", "banana").status, 401);
    assert_eq!(attempt(&server, "wrong", "").status, 401);
    assert_eq!(attempt(&server, "wrong", "banana").status, 401);
    // All three were counted against the proxy's own address.
    assert_eq!(attempt(&server, PASSWORD, "banana").status, 429);
    assert_eq!(attempt(&server, PASSWORD, "").status, 429);
    assert_eq!(attempt(&server, PASSWORD, "10.0.0.2").status, 200);
}

#[test]
fn logins_over_the_bound_are_told_to_come_back_and_are_not_counted() {
    let cli = Cli::new();
    cli.run_with_input(&["account", "create", "anna", "--admin"], "correct horse\n")
        .ok();
    // The hash cost is the real one here: with a cheap hash the two permits free up faster than
    // the requests arrive and nothing ever waits. The flood names a login that does not exist, so
    // each check is made against the server's own dummy hash, which has that cost (anna's hash,
    // made by the command above, is cheap and would not hold a permit long enough).
    let tuning = "password_memory_kib=19456,password_passes=2,login_queue=1,login_lock_after=1000,login_delay_after=1000";
    let server = Server::start_listening(
        &cli,
        &["--listen", "127.0.0.1:0"],
        &[("FOTELA_DEBUG_TUNING", OsStr::new(tuning))],
    );
    let barrier = std::sync::Barrier::new(16);
    let replies: Vec<Reply> = std::thread::scope(|scope| {
        let workers: Vec<_> = (0..16)
            .map(|_| {
                scope.spawn(|| {
                    let body = serde_json::json!({ "login": "nobody", "password": "wrong" }).to_string();
                    barrier.wait();
                    server.post("/api/v1/session", &body, &[])
                })
            })
            .collect();
        workers.into_iter().map(|w| w.join().unwrap()).collect()
    });
    for reply in &replies {
        assert!(reply.status == 401 || reply.status == 503, "status {}", reply.status);
    }
    let busy: Vec<&Reply> = replies.iter().filter(|r| r.status == 503).collect();
    assert!(!busy.is_empty(), "no login was told to come back");
    for reply in busy {
        assert_eq!(reply.header("retry-after"), Some("1"));
        assert_eq!(
            reply.json(),
            serde_json::json!({ "error": "too many logins are waiting; try again in a moment", "code": "busy" })
        );
    }
    // Nothing was locked: the refused ones were not counted.
    let body = serde_json::json!({ "login": "anna", "password": PASSWORD }).to_string();
    assert_eq!(server.post("/api/v1/session", &body, &[]).status, 200);
}

#[test]
fn changing_a_password_is_throttled_by_the_forwarded_address_too() {
    let (_cli, server) = served(&["--trust-proxy", "127.0.0.1"]);
    let login = serde_json::json!({ "login": "anna", "password": PASSWORD }).to_string();
    let reply = server.post("/api/v1/session", &login, &[("X-Forwarded-For", "10.0.0.5")]);
    assert_eq!(reply.status, 200);
    let cookie = reply.header("set-cookie").unwrap().split(';').next().unwrap().to_owned();
    let change = |current: &str, forwarded: &str| {
        let body = serde_json::json!({ "current": current, "new": "battery staple" }).to_string();
        server.post(
            "/api/v1/account/password",
            &body,
            &[("Cookie", cookie.as_str()), ("X-Forwarded-For", forwarded)],
        )
    };
    for n in 0..3 {
        assert_eq!(change("wrong", "10.0.0.1").status, 403, "wrong password {n}");
    }
    assert_eq!(change(PASSWORD, "10.0.0.1").status, 429);
    assert_eq!(change(PASSWORD, "10.0.0.2").status, 204);
}

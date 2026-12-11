//! `fotela serve --listen`: the names the server answers to, who may reach it,
//! and the cookie an https page is given.

use crate::common;
use common::*;
use std::ffi::OsStr;
use std::io::{BufRead, BufReader, Read};

const NO_ENV: &[(&str, &OsStr)] = &[];

fn create_account(cli: &Cli) {
    cli.run_with_input(&["account", "create", "anna", "--admin"], "correct horse\n")
        .ok();
}

/// A data directory with the administrator `anna`, served on every interface
/// and reached as `https://photos.example`.
fn named() -> (Cli, Server) {
    let cli = Cli::new();
    create_account(&cli);
    let server = Server::start_listening(&cli, &["--listen", "0.0.0.0:0", "--origin", "https://photos.example"], NO_ENV);
    (cli, server)
}

fn login_body() -> String {
    serde_json::json!({ "login": "anna", "password": "correct horse" }).to_string()
}

#[track_caller]
fn refused_with_code_2(run: &Run) {
    assert_eq!(run.code, 2, "stdout:\n{}\nstderr:\n{}", run.stdout, run.stderr);
}

#[test]
fn without_the_flag_the_server_answers_as_before() {
    let cli = Cli::new();
    let server = Server::start(&cli);
    let host = server.addr.clone();
    assert_eq!(server.request("/", &[("Host", &host)]).status, 200);
    let reply = server.request("/", &[("Host", "photos.example")]);
    assert_eq!(reply.status, 403);
    assert_eq!(reply.json()["error"], "this server only answers on localhost");
}

#[test]
fn a_named_origin_is_answered_by_its_host() {
    let (_cli, server) = named();
    assert_eq!(server.request("/", &[("Host", "photos.example")]).status, 200);
}

#[test]
fn a_name_that_was_not_given_is_refused() {
    let (_cli, server) = named();
    let reply = server.request("/", &[("Host", "evil.example")]);
    assert_eq!(reply.status, 403);
    assert_eq!(reply.json()["error"], "this server is not reached by that name");
}

#[test]
fn a_loopback_name_is_still_answered_while_listening_elsewhere() {
    let (_cli, server) = named();
    let port = server.addr.rsplit(':').next().unwrap().to_owned();
    for host in [
        format!("127.0.0.1:{port}"),
        format!("localhost:{port}"),
        format!("[::1]:{port}"),
    ] {
        assert_eq!(server.request("/", &[("Host", &host)]).status, 200, "{host}");
    }
}

#[test]
fn a_change_is_taken_from_a_named_origin_and_from_no_other() {
    let (_cli, server) = named();
    let body = login_body();
    let reply = server.post(
        "/api/v1/session",
        &body,
        &[("Host", "photos.example"), ("Origin", "https://photos.example")],
    );
    assert_eq!(reply.status, 200, "{}", String::from_utf8_lossy(&reply.body));
    let reply = server.post(
        "/api/v1/session",
        &body,
        &[("Host", "photos.example"), ("Origin", "https://evil.example")],
    );
    assert_eq!(reply.status, 403);
}

#[test]
fn listening_elsewhere_without_an_account_is_refused_exit_code_2() {
    let cli = Cli::new();
    let run = cli.run(&["serve", "--listen", "0.0.0.0:0", "--origin", "http://nas.local:8470"]);
    refused_with_code_2(&run);
    assert!(run.stderr.contains("fotela account create"), "{}", run.stderr);
}

#[test]
fn a_proxy_on_the_same_machine_counts_as_reachable_exit_code_2() {
    let cli = Cli::new();
    let args = ["serve", "--listen", "127.0.0.1:0", "--origin", "https://photos.example"];
    let run = cli.run(&args);
    refused_with_code_2(&run);
    assert!(run.stderr.contains("fotela account create"), "{}", run.stderr);
    create_account(&cli);
    let mut with_no_login = args.to_vec();
    with_no_login.push("--no-login");
    let run = cli.run(&with_no_login);
    refused_with_code_2(&run);
    assert!(run.stderr.contains("--no-login"), "{}", run.stderr);
}

#[test]
fn no_login_is_refused_when_other_devices_can_reach_the_server_exit_code_2() {
    let cli = Cli::new();
    create_account(&cli);
    let run = cli.run(&[
        "serve",
        "--listen",
        "0.0.0.0:0",
        "--origin",
        "http://nas.local:8470",
        "--no-login",
    ]);
    refused_with_code_2(&run);
    assert!(
        run.stderr.contains("cannot be used when other devices can reach the server"),
        "{}",
        run.stderr
    );
}

#[test]
fn listening_elsewhere_without_an_origin_is_refused_exit_code_2() {
    let cli = Cli::new();
    create_account(&cli);
    let run = cli.run(&["serve", "--listen", "0.0.0.0:0"]);
    refused_with_code_2(&run);
    assert!(run.stderr.contains("needs an origin (--origin)"), "{}", run.stderr);
}

#[test]
fn an_origin_without_listen_and_port_with_listen_are_usage_errors_exit_code_2() {
    let cli = Cli::new();
    refused_with_code_2(&cli.run(&["serve", "--origin", "https://photos.example"]));
    refused_with_code_2(&cli.run(&["serve", "--trust-proxy", "127.0.0.1"]));
    refused_with_code_2(&cli.run(&["serve", "--port", "0", "--listen", "127.0.0.1:0"]));
}

#[test]
fn an_origin_that_is_not_one_is_refused_exit_code_2() {
    let cli = Cli::new();
    create_account(&cli);
    let run = cli.run(&["serve", "--listen", "0.0.0.0:0", "--origin", "photos.example/path"]);
    refused_with_code_2(&run);
    assert!(run.stderr.contains("photos.example/path is not an origin"), "{}", run.stderr);
}

#[test]
fn a_loopback_listener_with_no_origin_needs_no_account() {
    let cli = Cli::new();
    let server = Server::start_listening(&cli, &["--listen", "127.0.0.1:0"], NO_ENV);
    assert_eq!(server.get("/").status, 200);
    let reply = server.request("/", &[("Host", "photos.example")]);
    assert_eq!(reply.status, 403);
    assert_eq!(reply.json()["error"], "this server only answers on localhost");
}

#[test]
fn the_cookie_is_secure_when_the_login_came_from_https_and_not_otherwise() {
    let (_cli, server) = named();
    let body = login_body();
    let https = [("Host", "photos.example"), ("Origin", "https://photos.example")];

    let reply = server.post("/api/v1/session", &body, &https);
    assert_eq!(reply.status, 200);
    let set = reply.header("set-cookie").unwrap().to_owned();
    assert!(set.ends_with("; Secure"), "{set}");
    let cookie = set.split(';').next().unwrap().to_owned();

    let reply = server.post("/api/v1/session", &body, &[]);
    assert_eq!(reply.status, 200);
    let plain = reply.header("set-cookie").unwrap().to_owned();
    assert!(!plain.contains("Secure"), "{plain}");
    let plain_cookie = plain.split(';').next().unwrap().to_owned();

    let mut out = vec![("Cookie", cookie.as_str())];
    out.extend_from_slice(&https);
    let reply = server.change("DELETE", "/api/v1/session", "", &out);
    assert_eq!(reply.status, 204);
    let cleared = reply.header("set-cookie").unwrap();
    assert!(cleared.ends_with("Max-Age=0; Secure"), "{cleared}");

    let reply = server.change("DELETE", "/api/v1/session", "", &[("Cookie", plain_cookie.as_str())]);
    assert_eq!(reply.status, 204);
    let cleared = reply.header("set-cookie").unwrap();
    assert!(cleared.ends_with("Max-Age=0"), "{cleared}");
}

#[test]
fn plain_http_on_another_name_is_said_at_start() {
    let cli = Cli::new();
    create_account(&cli);
    let mut child = cli.spawn_with(
        &[
            "serve",
            "--listen",
            "127.0.0.1:0",
            "--origin",
            "http://nas.local:8470",
            "--origin",
            "https://photos.example",
        ],
        NO_ENV,
    );
    let mut out = BufReader::new(child.stdout.take().unwrap());
    let mut lines = Vec::new();
    let mut serving = None;
    loop {
        let mut line = String::new();
        if out.read_line(&mut line).unwrap() == 0 {
            break;
        }
        let line = line.trim_end().to_owned();
        if line.starts_with("serving at ") {
            serving = Some(line);
            break;
        }
        lines.push(line);
    }
    let _ = child.kill();
    let _ = child.wait();
    let serving = serving.unwrap_or_else(|| {
        let mut err = String::new();
        let _ = child.stderr.take().unwrap().read_to_string(&mut err);
        panic!("the server never said it was serving: {lines:?}{err}")
    });
    assert!(
        lines.contains(&"http://nas.local:8470 is plain http: passwords and photos cross the network unencrypted".to_owned()),
        "{lines:?}"
    );
    assert!(!lines.iter().any(|l| l.contains("photos.example")), "{lines:?}");
    assert!(
        serving.contains("reached as http://nas.local:8470, https://photos.example"),
        "{serving}"
    );
}

#[test]
fn the_announcement_names_the_address_and_the_origins() {
    let cli = Cli::new();
    create_account(&cli);
    let mut child = cli.spawn_with(
        &[
            "serve",
            "--json",
            "--listen",
            "0.0.0.0:0",
            "--origin",
            "https://Photos.Example/",
        ],
        NO_ENV,
    );
    let mut out = BufReader::new(child.stdout.take().unwrap());
    let mut announced = String::new();
    while !announced.trim_end().ends_with('}') {
        if out.read_line(&mut announced).unwrap() == 0 {
            break;
        }
    }
    let _ = child.kill();
    let _ = child.wait();
    let said: serde_json::Value = serde_json::from_str(&announced).unwrap_or_else(|e| panic!("{e}: {announced}"));
    let bound: std::net::SocketAddr = said["listen"].as_str().unwrap().parse().unwrap();
    assert!(bound.ip().is_unspecified());
    assert_ne!(bound.port(), 0);
    assert_eq!(said["url"], format!("http://127.0.0.1:{}", bound.port()));
    assert_eq!(said["origins"], serde_json::json!(["https://photos.example"]));
    assert_eq!(said["no_login"], false);
}

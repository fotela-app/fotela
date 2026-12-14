//! The route table and the one guard: what each route of `fotela serve`
//! needs, and what a request without a session gets once an account exists.

use crate::common;
use common::*;
use fotela_media::testkit::{JpegSpec, photo_jpeg};

const ID: &str = "01JDXK3M8Q4T7W2N5R9B6C0FHZ";
const OP_ID: &str = "01JDXM00000000000000000000";
const OPS: &str = "/api/v1/libraries/family/ops";

/// A library with a picture that can be thumbnailed, imported.
fn library() -> Cli {
    let cli = Cli::new();
    cli.write(
        "real/upright.jpg",
        &photo_jpeg(
            &JpegSpec {
                date_time_original: Some("2021:03:01 10:00:00"),
                payload: b"upright",
                ..Default::default()
            },
            400,
            200,
        ),
    );
    cli.import().ok();
    cli
}

fn create_account(cli: &Cli) {
    cli.run_with_input(&["account", "create", "anna", "--admin"], "correct horse\n")
        .ok();
}

/// `(method, path, needs)` of every route, as `fotela debug routes` prints them.
fn table(cli: &Cli) -> Vec<(String, String, String)> {
    let routes = cli.run(&["debug", "routes"]).ok().json();
    routes
        .as_array()
        .unwrap()
        .iter()
        .map(|r| {
            let text = |k: &str| r[k].as_str().unwrap_or_else(|| panic!("{k} in {r}")).to_owned();
            (text("method"), text("path"), text("needs"))
        })
        .collect()
}

/// A path the route `pattern` answers.
fn concrete(pattern: &str) -> String {
    pattern
        .replace("{asset_id}", ID)
        .replace("{edge}", "256")
        .replace("{slug}", "family")
        .replace("{account_id}", ID)
}

fn ask(server: &Server, method: &str, path: &str) -> Reply {
    if method == "GET" {
        server.get(path)
    } else {
        server.change(method, path, "{}", &[])
    }
}

fn post_favorite(server: &Server, asset: &str) -> Reply {
    let body = format!("{{\"op_id\":\"{OP_ID}\",\"op\":\"favorite.set\",\"args\":{{\"assets\":[\"{asset}\"],\"value\":true}}}}");
    server.post(OPS, &body, &[])
}

/// The last line of the newest journal segment of `family`.
fn last_journal_line(cli: &Cli) -> String {
    let root = cli.data().join("meta/family/journal");
    let newest = cli.files("meta/family/journal").pop().expect("a journal segment");
    let text = std::fs::read_to_string(root.join(newest)).unwrap();
    text.lines().rfind(|l| !l.trim().is_empty()).unwrap().to_owned()
}

#[track_caller]
fn is_refused_for_no_session(reply: &Reply, what: &str) {
    assert_eq!(reply.status, 401, "{what}: {}", String::from_utf8_lossy(&reply.body));
    assert_eq!(
        reply.json(),
        serde_json::json!({ "error": "log in first", "code": "log_in" }),
        "{what}"
    );
}

#[test]
fn without_an_account_every_route_answers_as_it_did() {
    let cli = library();
    let server = Server::start(&cli);
    assert_eq!(server.get("/api/v1/libraries").status, 200);
    assert_eq!(server.get("/api/v1/libraries/family/timeline").status, 200);
    assert_eq!(server.get("/api/watch").status, 200);
    let id = item_named(&server, "upright.jpg")["id"].as_str().unwrap().to_owned();
    let thumb = server.get(&format!("/t/{id}/256"));
    assert_eq!(thumb.status, 200, "{}", String::from_utf8_lossy(&thumb.body));
    assert_eq!(server.get(&format!("/o/{id}")).status, 200);
    let posted = post_favorite(&server, &id);
    assert_eq!(posted.status, 200, "{}", String::from_utf8_lossy(&posted.body));
    assert!(
        last_journal_line(&cli).contains("\"actor\":\"web\""),
        "{}",
        last_journal_line(&cli)
    );
}

#[test]
fn the_table_names_every_route_once() {
    let cli = Cli::new();
    let routes = table(&cli);
    assert!(!routes.is_empty());
    for (i, (method, path, needs)) in routes.iter().enumerate() {
        assert!(
            [
                "nothing",
                "session",
                "reader",
                "reader or shown",
                "writer",
                "owner",
                "administrator",
                "guest",
                "guest's upload"
            ]
            .contains(&needs.as_str()),
            "{method} {path}: {needs}"
        );
        assert!(
            !routes[i + 1..].iter().any(|(m, p, _)| m == method && p == path),
            "{method} {path} twice"
        );
    }
}

#[test]
fn once_an_account_exists_only_the_routes_that_need_nothing_answer_without_a_session() {
    let cli = library();
    create_account(&cli);
    let server = Server::start(&cli);
    let routes = table(&cli);
    assert!(routes.iter().any(|(_, _, n)| n == "nothing"));
    assert!(routes.iter().any(|(_, _, n)| n != "nothing"));
    for (method, pattern, needs) in &routes {
        let path = concrete(pattern);
        let reply = ask(&server, method, &path);
        if needs == "nothing" {
            assert_ne!(reply.status, 401, "{method} {path}");
        } else {
            is_refused_for_no_session(&reply, &format!("{method} {path}"));
        }
    }
    // A query the timeline cannot read is no way around the session.
    for path in [
        "/api/v1/libraries/family/timeline?limit=many",
        "/api/v1/libraries/family/timeline?library=trips",
    ] {
        is_refused_for_no_session(&server.get(path), path);
    }
}

/// The guard lets a method the table has no entry for through to the router,
/// so the router must not answer it with a handler: only "method not allowed".
#[test]
fn a_method_the_table_does_not_list_for_a_path_reaches_no_handler() {
    let cli = library();
    create_account(&cli);
    let server = Server::start(&cli);
    let routes = table(&cli);
    for (_, pattern, _) in &routes {
        let path = concrete(pattern);
        for method in ["GET", "POST", "PUT", "DELETE", "PATCH"] {
            if routes.iter().any(|(m, p, _)| m == method && p == pattern) {
                continue;
            }
            let reply = ask(&server, method, &path);
            assert_eq!(reply.status, 405, "{method} {path}: {}", String::from_utf8_lossy(&reply.body));
        }
    }
}

#[test]
fn a_thumbnail_asked_for_without_a_session_starts_no_decoder_and_caches_nothing() {
    let cli = library();
    let id = {
        let server = Server::start(&cli);
        item_named(&server, "upright.jpg")["id"].as_str().unwrap().to_owned()
    };
    assert_eq!(cli.files("derived"), Vec::<String>::new());
    create_account(&cli);
    {
        let server = Server::start(&cli);
        is_refused_for_no_session(&server.get(&format!("/t/{id}/256")), "the thumbnail");
        is_refused_for_no_session(&server.get(&format!("/o/{id}")), "the original");
    }
    assert_eq!(cli.files("derived"), Vec::<String>::new());
    // The control: the same request with login off makes and keeps the thumbnail.
    let server = Server::start_args(&cli, &["--no-login"]);
    let reply = server.get(&format!("/t/{id}/256"));
    assert_eq!(reply.status, 200, "{}", String::from_utf8_lossy(&reply.body));
    assert_ne!(cli.files("derived"), Vec::<String>::new());
}

#[test]
fn a_head_request_is_guarded_like_a_get() {
    let cli = library();
    {
        let server = Server::start(&cli);
        assert_eq!(server.head("/api/v1/libraries", &[]).status, 200);
    }
    create_account(&cli);
    let server = Server::start(&cli);
    for path in ["/api/v1/libraries", "/api/watch", "/api/v1/libraries/family/timeline"] {
        assert_eq!(server.head(path, &[]).status, 401, "HEAD {path}");
    }
    assert_eq!(server.head(&format!("/o/{ID}"), &[]).status, 401);
    assert_eq!(server.head("/", &[]).status, 200);
}

#[test]
fn a_cookie_that_names_no_session_is_no_session() {
    let cli = library();
    create_account(&cli);
    let server = Server::start(&cli);
    let port = server.addr.rsplit(':').next().unwrap();
    let name = format!("fotela_session_{port}");
    let other: u32 = port.parse::<u32>().unwrap() + 1;
    let cookies = [
        format!("{name}={}", "a".repeat(64)),
        format!("{name}="),
        format!("{name}={}", "a".repeat(8 * 1024)),
        format!("fotela_session_{other}={}", "a".repeat(64)),
    ];
    for cookie in &cookies {
        for path in ["/api/v1/libraries", "/api/v1/libraries/family/timeline", "/api/watch"] {
            let reply = server.request(path, &[("Cookie", cookie)]);
            is_refused_for_no_session(&reply, &format!("{path} with a cookie of {} bytes", cookie.len()));
        }
    }
}

#[test]
fn the_refusal_carries_the_security_headers_and_is_not_stored() {
    let cli = library();
    create_account(&cli);
    let server = Server::start(&cli);
    for reply in [server.get("/api/v1/libraries"), post_favorite(&server, ID)] {
        assert_eq!(reply.status, 401);
        assert_eq!(reply.header("cache-control"), Some("no-store"));
        assert_eq!(reply.header("x-content-type-options"), Some("nosniff"));
        let csp = reply.header("content-security-policy");
        assert!(
            csp.is_some_and(|p| p.starts_with("default-src 'none';") && p.contains("frame-ancestors 'none'")),
            "{csp:?}"
        );
    }
}

#[test]
fn a_path_no_route_knows_is_404_with_or_without_accounts() {
    let cli = library();
    let paths = ["/nowhere", "/api/nothing-here", "/t/only-one-part"];
    {
        let server = Server::start(&cli);
        for path in paths {
            assert_eq!(server.get(path).status, 404, "{path} without accounts");
        }
    }
    create_account(&cli);
    let server = Server::start(&cli);
    for path in paths {
        assert_eq!(server.get(path).status, 404, "{path} with an account");
        assert_eq!(ask(&server, "POST", path).status, 404, "POST {path} with an account");
    }
}

#[test]
fn with_no_login_a_request_without_a_session_is_the_administrator() {
    let cli = library();
    create_account(&cli);
    let server = Server::start_args(&cli, &["--no-login"]);
    let libraries = server.get("/api/v1/libraries");
    assert_eq!(libraries.status, 200);
    assert!(
        libraries.json()["libraries"]
            .as_array()
            .unwrap()
            .iter()
            .any(|l| l["slug"] == "family"),
        "{}",
        libraries.json()
    );
    assert_eq!(server.get("/api/watch").status, 200);
    let id = item_named(&server, "upright.jpg")["id"].as_str().unwrap().to_owned();
    let posted = post_favorite(&server, &id);
    assert_eq!(posted.status, 200, "{}", String::from_utf8_lossy(&posted.body));
    assert!(
        last_journal_line(&cli).contains("\"actor\":\"web\""),
        "{}",
        last_journal_line(&cli)
    );
}

#[test]
fn the_server_says_at_start_that_login_is_off() {
    let cli = Cli::new();
    create_account(&cli);
    let (_server, lines) = Server::start_plain_args(&cli, &["--no-login"], &[]);
    assert!(
        lines
            .iter()
            .any(|l| l == "login is off for this run (--no-login): anyone using this computer is the administrator"),
        "{lines:?}"
    );
}

#[test]
fn a_server_without_accounts_prints_nothing_new_at_start() {
    let cli = Cli::new();
    let (_server, lines) = Server::start_plain(&cli, &[]);
    for line in &lines {
        let lower = line.to_lowercase();
        assert!(!lower.contains("account") && !lower.contains("login"), "{lines:?}");
    }
}

#[test]
fn a_truncated_account_document_stops_the_server_from_starting() {
    let cli = Cli::new();
    create_account(&cli);
    let path = cli.data().join("meta/system/accounts.json");
    let bytes = std::fs::read(&path).unwrap();
    std::fs::write(&path, &bytes[..bytes.len() / 2]).unwrap();
    let run = cli.run(&["serve", "--port", "0"]);
    assert_eq!(run.code, 1, "{}{}", run.stdout, run.stderr);
    assert!(run.stderr.contains("accounts.json"), "{}", run.stderr);
    assert!(!run.stdout.contains("serving at"), "{}", run.stdout);
}

#[test]
fn an_account_document_from_a_newer_version_stops_the_server_from_starting() {
    let cli = Cli::new();
    create_account(&cli);
    let path = cli.data().join("meta/system/accounts.json");
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains("\"v\": 1"), "{text}");
    std::fs::write(&path, text.replacen("\"v\": 1", "\"v\": 2", 1)).unwrap();
    let run = cli.run(&["serve", "--port", "0"]);
    assert_eq!(run.code, 1, "{}{}", run.stdout, run.stderr);
    assert!(run.stderr.contains("accounts.json"), "{}", run.stderr);
    assert!(!run.stdout.contains("serving at"), "{}", run.stdout);
}

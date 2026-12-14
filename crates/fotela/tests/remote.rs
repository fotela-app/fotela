//! A server reached by another name through a reverse proxy, with devices: what it answers and what it leaks.

use crate::common;
use common::*;
use serde_json::{Value, json};
use std::ffi::OsStr;
use std::io::{BufRead, BufReader, Read};
use std::sync::atomic::{AtomicU64, Ordering};

const PASSWORD: &str = "anna's long password";
const HOST: &str = "photos.example";
const ORIGIN: &str = "https://photos.example";
const NO_ENV: &[(&str, &OsStr)] = &[];
const SERVER_ARGS: [&str; 6] = [
    "--listen",
    "0.0.0.0:0",
    "--origin",
    "https://photos.example",
    "--trust-proxy",
    "127.0.0.1",
];
const SECURITY_HEADERS: [&str; 4] = [
    "x-content-type-options",
    "referrer-policy",
    "cross-origin-resource-policy",
    "content-security-policy",
];

/// A data directory with the administrator `anna` and the usual pictures in `family`.
fn data() -> Cli {
    let cli = Cli::new();
    cli.run_with_input(&["account", "create", "anna", "--admin"], &format!("{PASSWORD}\n"))
        .ok();
    cli.import().ok();
    cli
}

fn served() -> (Cli, Server) {
    let cli = data();
    let server = Server::start_listening(&cli, &SERVER_ARGS, NO_ENV);
    (cli, server)
}

fn text(reply: &Reply) -> String {
    String::from_utf8_lossy(&reply.body).into_owned()
}

/// A valid operation id nobody used before in this process.
fn favorite(asset: &str) -> (String, String) {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let op_id = format!("01JDXP{:020}", NEXT.fetch_add(1, Ordering::Relaxed));
    let body = json!({
        "op_id": op_id,
        "op": "favorite.set",
        "args": { "assets": [asset], "value": true },
    })
    .to_string();
    (op_id, body)
}

/// The login of the page, as the browser sends it through the proxy: the cookie it is given, and the whole answer.
fn browser_login(server: &Server, password: &str) -> Reply {
    let body = json!({ "login": "anna", "password": password }).to_string();
    server.post("/api/v1/session", &body, &[("Host", HOST), ("Origin", ORIGIN)])
}

fn cookie_of(reply: &Reply) -> String {
    assert_eq!(reply.status, 200, "logging in: {}", text(reply));
    reply
        .header("set-cookie")
        .expect("a cookie")
        .split(';')
        .next()
        .unwrap()
        .to_owned()
}

/// A device's login, as an app sends it through the proxy.
fn device(server: &Server, password: &str, name: &str) -> Reply {
    let body = json!({ "login": "anna", "password": password, "name": name }).to_string();
    server.bare(
        "POST",
        "/api/v1/devices",
        &[("Host", HOST), ("X-Forwarded-For", "10.0.0.7")],
        Some(&body),
    )
}

fn token_of(reply: &Reply) -> String {
    assert_eq!(reply.status, 201, "logging a device in: {}", text(reply));
    reply.json()["token"].as_str().expect("a token").to_owned()
}

/// A request of the page: with the cookie, this server's name and its origin.
fn as_page(server: &Server, method: &str, path: &str, body: &str, cookie: &str) -> Reply {
    let headers = [("Host", HOST), ("Origin", ORIGIN), ("Cookie", cookie)];
    if method == "GET" {
        server.request(path, &[("Host", HOST), ("Cookie", cookie)])
    } else {
        server.change(method, path, body, &headers)
    }
}

/// A request of an app: the token, this server's name, nothing else.
fn as_app(server: &Server, method: &str, path: &str, body: &str, token: &str) -> Reply {
    let authorization = format!("Bearer {token}");
    let headers = [("Host", HOST), ("Authorization", authorization.as_str())];
    if method == "GET" {
        server.bare(method, path, &headers, None)
    } else {
        server.bare(method, path, &headers, Some(body))
    }
}

fn an_asset(server: &Server, cookie: &str) -> String {
    let reply = as_page(server, "GET", "/api/v1/libraries/family/timeline?limit=10", "", cookie);
    assert_eq!(reply.status, 200, "{}", text(&reply));
    reply.json()["items"][0]["id"].as_str().expect("an asset").to_owned()
}

/// Every file below `sub` with its bytes.
fn contents(cli: &Cli, sub: &str) -> Vec<(String, Vec<u8>)> {
    let root = cli.data().join(sub);
    cli.files(sub)
        .into_iter()
        .map(|rel| {
            let bytes = std::fs::read(root.join(&rel)).unwrap();
            (rel, bytes)
        })
        .collect()
}

fn journal_lines(cli: &Cli, op_id: &str) -> Vec<String> {
    contents(cli, "meta/family/journal")
        .into_iter()
        .flat_map(|(_, bytes)| {
            String::from_utf8(bytes)
                .unwrap()
                .lines()
                .map(str::to_owned)
                .collect::<Vec<_>>()
        })
        .filter(|l| l.contains(op_id))
        .collect()
}

fn accounts_file(cli: &Cli) -> Vec<u8> {
    std::fs::read(cli.data().join("meta/system/accounts.json")).unwrap()
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty() && haystack.windows(needle.len()).any(|w| w == needle)
}

#[test]
fn a_browser_behind_the_proxy_logs_in_and_sees_the_timeline() {
    let (_cli, server) = served();
    let reply = browser_login(&server, PASSWORD);
    assert_eq!(reply.status, 200, "{}", text(&reply));
    let set = reply.header("set-cookie").expect("a cookie");
    assert!(
        set.split(';').any(|part| part.trim() == "Secure"),
        "the cookie is not Secure: {set}"
    );
    let cookie = cookie_of(&reply);
    let timeline = server.request("/api/v1/libraries/family/timeline", &[("Host", HOST), ("Cookie", &cookie)]);
    assert_eq!(timeline.status, 200, "{}", text(&timeline));
    assert!(!timeline.json()["items"].as_array().unwrap().is_empty());
}

#[test]
fn a_device_behind_the_proxy_logs_in_and_writes() {
    let (cli, server) = served();
    let cookie = cookie_of(&browser_login(&server, PASSWORD));
    let asset = an_asset(&server, &cookie);
    let reply = device(&server, PASSWORD, "the phone");
    let account_id = reply.json()["account"]["account_id"].as_str().unwrap().to_owned();
    let token = token_of(&reply);
    let (op_id, body) = favorite(&asset);
    let written = as_app(&server, "POST", "/api/v1/libraries/family/ops", &body, &token);
    assert_eq!(written.status, 200, "{}", text(&written));
    let lines = journal_lines(&cli, &op_id);
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(lines[0].contains(&format!("\"actor\":\"user:{account_id}\"")), "{}", lines[0]);
}

#[test]
fn the_server_answers_no_other_name_whatever_the_request_carries() {
    let (cli, server) = served();
    let cookie = cookie_of(&browser_login(&server, PASSWORD));
    let asset = an_asset(&server, &cookie);
    let token = token_of(&device(&server, PASSWORD, "the phone"));
    let journal = contents(&cli, "meta/family/journal");
    let authorization = format!("Bearer {token}");
    let (_, body) = favorite(&asset);
    for path in ["/api/v1/libraries", "/api/v1/devices", "/"] {
        let by_cookie = server.request(path, &[("Host", "evil.example"), ("Cookie", &cookie)]);
        assert_eq!(by_cookie.status, 403, "GET {path} with the cookie: {}", text(&by_cookie));
        let by_token = server.bare(
            "GET",
            path,
            &[("Host", "evil.example"), ("Authorization", &authorization)],
            None,
        );
        assert_eq!(by_token.status, 403, "GET {path} with the token: {}", text(&by_token));
    }
    let ops = "/api/v1/libraries/family/ops";
    let by_cookie = server.change(
        "POST",
        ops,
        &body,
        &[("Host", "evil.example"), ("Origin", ORIGIN), ("Cookie", &cookie)],
    );
    assert_eq!(by_cookie.status, 403, "{}", text(&by_cookie));
    let by_token = server.bare(
        "POST",
        ops,
        &[("Host", "evil.example"), ("Authorization", &authorization)],
        Some(&body),
    );
    assert_eq!(by_token.status, 403, "{}", text(&by_token));
    assert_eq!(contents(&cli, "meta/family/journal"), journal);
}

#[test]
fn a_page_on_another_site_gets_nowhere_with_the_browsers_cookie() {
    let (cli, server) = served();
    let cookie = cookie_of(&browser_login(&server, PASSWORD));
    let asset = an_asset(&server, &cookie);
    let journal = contents(&cli, "meta/family/journal");
    let accounts = accounts_file(&cli);
    let (_, op) = favorite(&asset);
    let login = json!({ "login": "anna", "password": PASSWORD }).to_string();
    let device = json!({ "login": "anna", "password": PASSWORD, "name": "from afar" }).to_string();
    let requests = [
        ("the write route", "/api/v1/libraries/family/ops", op),
        ("the device route", "/api/v1/devices", device),
        ("the login route", "/api/v1/session", login),
    ];
    let from = [
        ("Host", HOST),
        ("Origin", "https://evil.example"),
        ("Cookie", cookie.as_str()),
    ];
    for (what, path, body) in requests {
        let reply = server.change("POST", path, &body, &from);
        assert_eq!(reply.status, 403, "{what}: {}", text(&reply));
    }
    assert_eq!(contents(&cli, "meta/family/journal"), journal, "the journal");
    assert_eq!(accounts_file(&cli), accounts, "the account document");
    let devices = as_page(&server, "GET", "/api/v1/devices", "", &cookie);
    assert_eq!(devices.status, 200, "{}", text(&devices));
    assert_eq!(devices.json()["devices"], json!([]), "a device was added");
}

/// One answer of each kind: a 200, a 400, a 401, a 403 and a 404.
fn one_of_each(server: &Server) -> Vec<(u16, Reply)> {
    let cookie = cookie_of(&browser_login(server, PASSWORD));
    let token = token_of(&device(server, PASSWORD, "the phone"));
    let authorization = format!("Bearer {token}");
    let both = server.bare(
        "GET",
        "/api/v1/libraries",
        &[("Host", HOST), ("Cookie", &cookie), ("Authorization", &authorization)],
        None,
    );
    vec![
        (
            200,
            server.request("/api/v1/libraries", &[("Host", HOST), ("Cookie", &cookie)]),
        ),
        (400, both),
        (401, server.request("/api/v1/libraries", &[("Host", HOST)])),
        (403, server.request("/api/v1/libraries", &[("Host", "evil.example")])),
        (
            404,
            server.request("/t/01JDXK3M8Q4T7W2N5R9B6C0FHZ/256", &[("Host", HOST), ("Cookie", &cookie)]),
        ),
        // A second 200 and a 404 that are not from an API handler: the page, and a path no route has.
        (200, server.request("/", &[("Host", HOST)])),
        (404, server.request("/api/nosuch", &[("Host", HOST), ("Cookie", &cookie)])),
    ]
}

#[test]
fn every_answer_carries_the_security_headers_also_the_refusals() {
    let (_cli, server) = served();
    for (expected, reply) in one_of_each(&server) {
        assert_eq!(reply.status, expected, "{}", text(&reply));
        for name in SECURITY_HEADERS {
            assert!(reply.header(name).is_some(), "a {expected} lacks {name}");
        }
    }
}

#[test]
fn no_answer_sets_a_cors_header() {
    let (_cli, server) = served();
    for (expected, reply) in one_of_each(&server) {
        assert_eq!(reply.status, expected, "{}", text(&reply));
        let cors: Vec<&String> = reply
            .headers
            .iter()
            .map(|(name, _)| name)
            .filter(|name| name.starts_with("access-control-"))
            .collect();
        assert!(cors.is_empty(), "a {expected} sets {cors:?}");
    }
    let preflight = server.bare(
        "OPTIONS",
        "/api/v1/devices",
        &[
            ("Host", HOST),
            ("Origin", "https://evil.example"),
            ("Access-Control-Request-Method", "POST"),
            ("Access-Control-Request-Headers", "authorization, content-type"),
        ],
        None,
    );
    assert!(
        preflight.headers.iter().all(|(name, _)| !name.starts_with("access-control-")),
        "a preflight from another site was answered with {:?}",
        preflight.headers
    );
    assert!(
        !(200..300).contains(&preflight.status),
        "the preflight got {}",
        preflight.status
    );
}

/// Start `serve --listen` with its output kept, as `Server::start_captured` does for `--port 0`:
/// everything the server writes is collected until [`Kept::finish`].
struct Kept {
    out: std::sync::Arc<std::sync::Mutex<Vec<u8>>>,
    err: std::sync::Arc<std::sync::Mutex<Vec<u8>>>,
    readers: Vec<std::thread::JoinHandle<()>>,
}

impl Kept {
    fn finish(self) -> Vec<u8> {
        for reader in self.readers {
            reader.join().unwrap();
        }
        let mut all = self.out.lock().unwrap().clone();
        all.extend_from_slice(&self.err.lock().unwrap());
        all
    }
}

fn start_kept(cli: &Cli) -> (Server, Kept) {
    let mut command = vec!["serve"];
    command.extend_from_slice(&SERVER_ARGS);
    let mut server = Server {
        child: cli.spawn_with(&command, NO_ENV),
        addr: String::new(),
    };
    let out_buffer = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let err_buffer = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let mut out = BufReader::new(server.child.stdout.take().unwrap());
    loop {
        let mut line = String::new();
        if out.read_line(&mut line).unwrap() == 0 {
            let mut err = String::new();
            server.child.stderr.take().unwrap().read_to_string(&mut err).unwrap();
            panic!("the server exited before announcing itself: {err}");
        }
        out_buffer.lock().unwrap().extend_from_slice(line.as_bytes());
        if let Some(rest) = line.trim_end().strip_prefix("serving at ") {
            let url = rest.split(' ').next().unwrap();
            let port = url.rsplit(':').next().unwrap();
            server.addr = format!("127.0.0.1:{port}");
            break;
        }
    }
    let drain = |mut pipe: Box<dyn Read + Send>, buffer: std::sync::Arc<std::sync::Mutex<Vec<u8>>>| {
        std::thread::spawn(move || {
            let mut chunk = [0u8; 4096];
            while let Ok(n) = pipe.read(&mut chunk) {
                if n == 0 {
                    break;
                }
                buffer.lock().unwrap().extend_from_slice(&chunk[..n]);
            }
        })
    };
    let readers = vec![
        drain(Box::new(out), out_buffer.clone()),
        drain(Box::new(server.child.stderr.take().unwrap()), err_buffer.clone()),
    ];
    (
        server,
        Kept {
            out: out_buffer,
            err: err_buffer,
            readers,
        },
    )
}

#[test]
fn after_a_whole_session_nothing_secret_is_in_the_data_directory_or_the_output() {
    let cli = data();
    let (server, kept) = start_kept(&cli);
    let mut secrets: Vec<String> = vec![PASSWORD.into()];

    let first = browser_login(&server, PASSWORD);
    let cookie = cookie_of(&first);
    secrets.push(cookie.split_once('=').unwrap().1.to_owned());
    let phone = device(&server, PASSWORD, "the phone");
    let tablet = device(&server, PASSWORD, "the tablet");
    let (phone_token, tablet_token) = (token_of(&phone), token_of(&tablet));
    secrets.push(phone_token.clone());
    secrets.push(tablet_token.clone());

    // Use, list, revoke one.
    let asset = an_asset(&server, &cookie);
    let (_, body) = favorite(&asset);
    let written = as_app(&server, "POST", "/api/v1/libraries/family/ops", &body, &phone_token);
    assert_eq!(written.status, 200, "{}", text(&written));
    let listed = as_app(&server, "GET", "/api/v1/devices", "", &tablet_token);
    assert_eq!(listed.status, 200, "{}", text(&listed));
    let phone_id = phone.json()["device_id"].as_str().unwrap().to_owned();
    let revoked = as_app(&server, "DELETE", &format!("/api/v1/devices/{phone_id}"), "{}", &tablet_token);
    assert_eq!(revoked.status, 204, "{}", text(&revoked));
    assert_eq!(as_app(&server, "GET", "/api/v1/libraries", "", &phone_token).status, 401);

    // Change the password, log in again, and a device with a wrong password.
    let new = "anna's brand new password";
    secrets.push(new.into());
    let changed = as_page(
        &server,
        "POST",
        "/api/v1/account/password",
        &json!({ "current": PASSWORD, "new": new }).to_string(),
        &cookie,
    );
    assert_eq!(changed.status, 204, "{}", text(&changed));
    let again = browser_login(&server, new);
    secrets.push(cookie_of(&again).split_once('=').unwrap().1.to_owned());
    let wrong = "wrong-QX7-distinctive-guess";
    secrets.push(wrong.into());
    assert_eq!(device(&server, wrong, "the thief").status, 401);
    let fresh = token_of(&device(&server, new, "the new phone"));
    secrets.push(fresh);

    drop(server);
    let output = kept.finish();
    for (n, secret) in secrets.iter().enumerate() {
        assert!(
            !contains(&output, secret.as_bytes()),
            "the server's output holds secret number {n}"
        );
    }
    for rel in cli.files("") {
        let bytes = std::fs::read(cli.data().join(&rel)).unwrap();
        for (n, secret) in secrets.iter().enumerate() {
            assert!(!contains(&bytes, secret.as_bytes()), "{rel} holds secret number {n}");
        }
    }
    assert!(contains(&accounts_file(&cli), b"$argon2id$"));
}

#[test]
fn the_devices_and_accounts_survive_deleting_the_index_and_a_rebuild() {
    let cli = data();
    let token = {
        let server = Server::start_listening(&cli, &SERVER_ARGS, NO_ENV);
        token_of(&device(&server, PASSWORD, "the phone"))
    };
    let before = accounts_file(&cli);
    assert!(contains(&before, b"the phone"), "the device is in the account document");
    std::fs::remove_dir_all(cli.data().join("db")).unwrap();
    cli.run(&["rebuild"]).ok();
    assert_eq!(accounts_file(&cli), before, "after the rebuild");
    let server = Server::start_listening(&cli, &SERVER_ARGS, NO_ENV);
    let reply = as_app(&server, "GET", "/api/v1/libraries", "", &token);
    assert_eq!(reply.status, 200, "{}", text(&reply));
    let listed: Value = as_app(&server, "GET", "/api/v1/devices", "", &token).json();
    assert_eq!(listed["devices"].as_array().unwrap().len(), 1, "{listed}");
    drop(server);
    assert_eq!(accounts_file(&cli), before, "after the server ran");
}

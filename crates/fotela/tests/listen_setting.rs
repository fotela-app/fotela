//! The listening setting saved in `config.toml` (OpenSpec `admin-console`,
//! U3 and D8): `fotela listen set` and `show`, `serve` reading it when it is
//! given no listening flag, and a flag winning over it.

mod common;
use common::*;
use serde_json::{Value, json};
use std::ffi::OsStr;

const NO_ENV: &[(&str, &OsStr)] = &[];
const PASSWORD: &str = "correct horse";

fn create_account(cli: &Cli) {
    cli.run_with_input(&["account", "create", "anna", "--admin"], &format!("{PASSWORD}\n"))
        .ok();
}

/// A port nothing listens on now. Another process could take it before the
/// test does; on this machine, in a test, it is not expected to.
fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

fn config(cli: &Cli) -> String {
    std::fs::read_to_string(cli.data().join("config.toml")).unwrap()
}

#[track_caller]
fn refused(run: &Run, said: &str) {
    assert_eq!(run.code, 2, "stdout:\n{}\nstderr:\n{}", run.stdout, run.stderr);
    assert!(run.stderr.contains(said), "{said:?} not in: {}", run.stderr);
}

fn show(cli: &Cli) -> Value {
    cli.run(&["listen", "show", "--json"]).ok().json()
}

/// What `GET /api/admin/server` says of the setting, asked with `cookie`.
fn served(server: &Server, cookie: &str) -> Value {
    let answer = server.request("/api/admin/server", &[("Cookie", cookie)]);
    assert_eq!(answer.status, 200, "{}", String::from_utf8_lossy(&answer.body));
    let answer = answer.json();
    json!({ "listen": answer["listen"], "origins": answer["origins"], "trust_proxy": answer["trust_proxy"] })
}

#[test]
fn listen_set_saves_where_serve_listens_from_its_next_start_and_show_says_so() {
    let cli = Cli::new();
    assert_eq!(
        show(&cli),
        json!({ "listen": "127.0.0.1:8470", "origins": [], "trust_proxy": [], "from": "default", "url": "http://127.0.0.1:8470" })
    );
    let port = free_port();
    let saved = cli.run(&["listen", "set", "--port", &port.to_string(), "--json"]).ok().json();
    let expected = json!({
        "listen": format!("127.0.0.1:{port}"),
        "origins": [],
        "trust_proxy": [],
        "from": "saved",
        "url": format!("http://127.0.0.1:{port}"),
    });
    assert_eq!(saved, expected);
    assert_eq!(show(&cli), expected);
    assert!(
        config(&cli).contains(&format!("[serve]\nlisten = \"127.0.0.1:{port}\"\n")),
        "{}",
        config(&cli)
    );

    let server = Server::start_listening(&cli, &[], NO_ENV);
    assert_eq!(server.addr, format!("127.0.0.1:{port}"));
    let cookie = server.setup("anna", "Anna", PASSWORD);
    assert_eq!(
        served(&server, &cookie),
        json!({
            "listen": { "value": format!("127.0.0.1:{port}"), "from": "saved" },
            "origins": { "value": [], "from": "saved" },
            "trust_proxy": { "value": [], "from": "saved" },
        })
    );
    drop(server);

    // Reachable, with the names and the proxy, once there is an account.
    let addr = format!("0.0.0.0:{port}");
    let origin = format!("http://nas.local:{port}");
    let args = [
        "listen",
        "set",
        "--listen",
        &addr,
        "--origin",
        &origin,
        "--trust-proxy",
        "127.0.0.1",
    ];
    let said = cli.run(&args).ok();
    assert!(
        said.stdout
            .contains(&format!("fotela serve listens on {addr} (saved in config.toml)")),
        "{}",
        said.stdout
    );
    assert_eq!(show(&cli)["origins"], json!([origin]));
    assert_eq!(show(&cli)["trust_proxy"], json!(["127.0.0.1"]));
    assert_eq!(show(&cli)["url"], format!("http://127.0.0.1:{port}"));
}

#[test]
fn listen_set_refuses_what_serve_refuses_in_the_same_words_and_saves_nothing() {
    let cli = Cli::new();
    let before = config(&cli);
    let port = free_port().to_string();
    let reachable = format!("0.0.0.0:{port}");
    let origin = format!("http://nas.local:{port}");

    let no_account = ["--listen", reachable.as_str(), "--origin", origin.as_str()];
    refused(
        &cli.run(&[&["listen", "set"][..], &no_account].concat()),
        "fotela account create",
    );
    refused(&cli.run(&[&["serve"][..], &no_account].concat()), "fotela account create");
    create_account(&cli);

    let no_origin = format!(
        "listening on {reachable}, an address other than this computer's, needs an origin (--origin): the name people will type to reach the server, e.g. http://nas.local:{port}"
    );
    refused(&cli.run(&["listen", "set", "--listen", &reachable]), &no_origin);
    refused(&cli.run(&["serve", "--listen", &reachable]), &no_origin);
    refused(
        &cli.run(&["listen", "set", "--listen", &reachable, "--origin", "photos.example/path"]),
        "photos.example/path is not an origin",
    );
    refused(
        &cli.run(&["listen", "set", "--port", "0"]),
        "port 0 picks a different port at every start and cannot be saved",
    );
    refused(
        &cli.run(&["listen", "set"]),
        "say where to listen: --port <n>, or --listen <address:port> with --origin",
    );
    assert_eq!(
        cli.run(&["listen", "set", "--origin", &origin]).code,
        2,
        "--origin needs --listen"
    );
    assert_eq!(config(&cli), before, "nothing was saved");
    assert_eq!(show(&cli)["from"], "default");
}

#[test]
fn a_flag_wins_over_the_saved_setting_and_with_one_config_toml_is_not_read() {
    let cli = Cli::new();
    let saved = free_port();
    cli.run(&["listen", "set", "--port", &saved.to_string()]).ok();
    let server = Server::start_listening(&cli, &["--port", "0"], NO_ENV);
    assert_ne!(server.addr, format!("127.0.0.1:{saved}"));
    let cookie = server.setup("anna", "Anna", PASSWORD);
    assert_eq!(
        served(&server, &cookie),
        json!({
            "listen": { "value": server.addr, "from": "flag", "flag": "--port" },
            "origins": { "value": [], "from": "default" },
            "trust_proxy": { "value": [], "from": "default" },
        })
    );
    drop(server);

    // A file that cannot be read stops a start without flags, and not one with.
    std::fs::write(cli.data().join("config.toml"), "[serve\n").unwrap();
    let run = cli.run(&["serve"]);
    assert_eq!(run.code, 1, "{}", run.stderr);
    assert!(run.stderr.contains("config.toml cannot be read: "), "{}", run.stderr);
    let server = Server::start_listening(&cli, &["--listen", "127.0.0.1:0"], NO_ENV);
    assert_eq!(server.get("/").status, 200);
}

#[test]
fn a_saved_setting_other_devices_reach_is_refused_under_no_login_with_the_way_past_it() {
    let cli = Cli::new();
    create_account(&cli);
    let port = free_port().to_string();
    let addr = format!("0.0.0.0:{port}");
    let origin = format!("http://nas.local:{port}");
    cli.run(&["listen", "set", "--listen", &addr, "--origin", &origin]).ok();
    let run = cli.run(&["serve", "--no-login"]);
    refused(
        &run,
        "--no-login lets anyone in as the administrator and cannot be used when other devices can reach the server; this is the listening setting saved in config.toml: start with --port <n> (this computer only) or --listen to use another for this run",
    );
    let server = Server::start_listening(&cli, &["--port", "0", "--no-login"], NO_ENV);
    assert_eq!(server.get("/").status, 200);
}

#[test]
fn while_serve_runs_listen_set_and_show_are_refused_as_every_other_command_is() {
    let cli = Cli::new();
    let server = Server::start(&cli);
    let set = cli.run(&["listen", "set", "--port", &free_port().to_string()]);
    assert_eq!(set.code, 2, "{}", set.stderr);
    assert_eq!(cli.run(&["listen", "show"]).code, 2);
    drop(server);
    assert_eq!(show(&cli)["from"], "default", "nothing was saved");
}

// ---- From the page --------------------------------------------------------------------------

/// A server started with no listening flag on `port`, saved, and its administrator's cookie.
fn saved_on(cli: &Cli, port: u16) -> (Server, String) {
    cli.run(&["listen", "set", "--port", &port.to_string()]).ok();
    let server = Server::start_listening(cli, &[], NO_ENV);
    assert_eq!(server.addr, format!("127.0.0.1:{port}"));
    let cookie = server.setup("anna", "Anna", PASSWORD);
    (server, cookie)
}

fn listen_at(server: &Server, cookie: &str, listen: &str, origins: &[&str], trust_proxy: &[&str]) -> Reply {
    let body = json!({ "listen": listen, "origins": origins, "trust_proxy": trust_proxy, "password": PASSWORD });
    server.post("/api/admin/listen", &body.to_string(), &[("Cookie", cookie)])
}

fn error_of(reply: &Reply) -> String {
    reply.json()["error"].as_str().unwrap_or_default().to_owned()
}

#[track_caller]
fn until_refused(port: u16) {
    let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while std::net::TcpStream::connect(("127.0.0.1", port)).is_ok() {
        assert!(std::time::Instant::now() < end, "port {port} still takes connections");
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

#[test]
fn a_port_changed_from_the_page_moves_the_server_asks_for_a_login_there_and_is_kept_across_a_restart() {
    let cli = Cli::new();
    let first = free_port();
    let (mut server, cookie) = saved_on(&cli, first);
    let second = free_port();
    let moved = listen_at(&server, &cookie, &format!("127.0.0.1:{second}"), &[], &[]);
    assert_eq!(moved.status, 200, "{}", error_of(&moved));
    assert_eq!(moved.header("cache-control"), Some("no-store"));
    assert_eq!(
        moved.json(),
        json!({ "origin": format!("http://127.0.0.1:{second}"), "listen": format!("127.0.0.1:{second}"), "origins": [], "trust_proxy": [] })
    );
    until_refused(first);
    server.addr = format!("127.0.0.1:{second}");
    // The session's cookie was named for the old port: the new one asks for a login.
    assert_eq!(server.request("/api/admin/server", &[("Cookie", &cookie)]).status, 401);
    let cookie = server.login("anna", PASSWORD);
    assert!(cookie.starts_with(&format!("fotela_session_{second}=")), "{cookie}");
    assert_eq!(
        served(&server, &cookie)["listen"],
        json!({ "value": format!("127.0.0.1:{second}"), "from": "saved" })
    );
    assert!(
        config(&cli).contains(&format!("listen = \"127.0.0.1:{second}\"")),
        "{}",
        config(&cli)
    );

    drop(server);
    let server = Server::start_listening(&cli, &[], NO_ENV);
    assert_eq!(server.addr, format!("127.0.0.1:{second}"), "a restart keeps it");
}

/// One connection kept open between requests, as a browser keeps it.
struct KeptAlive {
    tcp: std::net::TcpStream,
    port: u16,
}

impl KeptAlive {
    fn open(port: u16) -> Self {
        let tcp = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        tcp.set_read_timeout(Some(std::time::Duration::from_secs(10))).unwrap();
        KeptAlive { tcp, port }
    }

    /// The status of `GET path`, its answer read to the end and the connection kept.
    fn get(&mut self, path: &str) -> u16 {
        use std::io::{Read, Write};
        let asked = format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\n\r\n", self.port);
        self.tcp.write_all(asked.as_bytes()).unwrap();
        let mut got = Vec::new();
        let mut byte = [0u8; 1];
        while !got.ends_with(b"\r\n\r\n") {
            assert_eq!(self.tcp.read(&mut byte).unwrap(), 1, "the connection was closed");
            got.push(byte[0]);
        }
        let head = String::from_utf8(got).unwrap().to_ascii_lowercase();
        let length: usize = (head.lines())
            .find_map(|l| l.strip_prefix("content-length: ").map(|v| v.trim().parse().unwrap()))
            .expect("a length");
        let mut body = vec![0u8; length];
        self.tcp.read_exact(&mut body).unwrap();
        head[9..12].parse().unwrap()
    }

    /// Whether the server closes the connection within ten seconds.
    fn closed(&mut self) -> bool {
        use std::io::Read;
        matches!(self.tcp.read(&mut [0u8; 1]), Ok(0))
    }
}

#[test]
fn a_connection_kept_alive_on_the_old_address_is_closed_once_the_server_has_moved() {
    let cli = Cli::new();
    let first = free_port();
    let (server, cookie) = saved_on(&cli, first);
    let mut kept = KeptAlive::open(first);
    assert_eq!(kept.get("/"), 200);
    assert_eq!(kept.get("/"), 200, "kept alive");
    let second = free_port();
    let moved = listen_at(&server, &cookie, &format!("127.0.0.1:{second}"), &[], &[]);
    assert_eq!(moved.status, 200, "{}", error_of(&moved));
    assert!(kept.closed(), "a connection to the old address goes on being served");
}

#[test]
fn two_changes_at_once_leave_the_server_listening_where_it_saved_and_answering_to_it() {
    let cli = Cli::new();
    let first = free_port();
    let (mut server, cookie) = saved_on(&cli, first);
    let ports = [free_port(), free_port()];
    // Each is answered, unless the other moved the server first: then its
    // connection is closed, or its name or cookie no longer the server's.
    let answers: Vec<Option<u16>> = std::thread::scope(|s| {
        let asked = ports.map(|port| {
            let (server, cookie) = (&server, &cookie);
            s.spawn(move || listen_at(server, cookie, &format!("127.0.0.1:{port}"), &[], &[]).status)
        });
        asked.into_iter().map(|a| a.join().ok()).collect()
    });
    assert!(answers.contains(&Some(200)), "{answers:?}");
    assert!(answers.iter().flatten().all(|s| [200, 401, 403].contains(s)), "{answers:?}");
    let saved = config(&cli);
    let last = *ports
        .iter()
        .find(|p| saved.contains(&format!("listen = \"127.0.0.1:{p}\"")))
        .unwrap();
    for port in [first, ports[0], ports[1]].into_iter().filter(|p| *p != last) {
        until_refused(port);
    }
    server.addr = format!("127.0.0.1:{last}");
    let cookie = server.login("anna", PASSWORD);
    assert_eq!(served(&server, &cookie)["listen"]["value"], server.addr.as_str());
}

#[test]
fn names_and_proxies_changed_from_the_page_keep_the_address_and_the_session() {
    let cli = Cli::new();
    let port = free_port();
    let (server, cookie) = saved_on(&cli, port);
    assert_eq!(server.request("/", &[("Host", "photos.example")]).status, 403);
    let addr = format!("127.0.0.1:{port}");
    let moved = listen_at(&server, &cookie, &addr, &["https://photos.example"], &["127.0.0.1"]);
    assert_eq!(moved.status, 200, "{}", error_of(&moved));
    assert_eq!(moved.json()["origin"], format!("http://{addr}"), "the page stays where it is");
    assert_eq!(
        served(&server, &cookie),
        json!({
            "listen": { "value": addr, "from": "saved" },
            "origins": { "value": ["https://photos.example"], "from": "saved" },
            "trust_proxy": { "value": ["127.0.0.1"], "from": "saved" },
        }),
        "the session lives on"
    );
    assert_eq!(
        server.request("/", &[("Host", "photos.example")]).status,
        200,
        "the new name is answered"
    );
    drop(server);
    assert_eq!(show(&cli)["origins"], json!(["https://photos.example"]));
}

#[test]
fn an_address_that_cannot_be_bound_is_400_with_the_reason_and_nothing_changes() {
    let cli = Cli::new();
    let port = free_port();
    let (server, cookie) = saved_on(&cli, port);
    let (before, saved) = (served(&server, &cookie), config(&cli));
    let taken = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let taken = taken.local_addr().unwrap().to_string();
    let refused = listen_at(&server, &cookie, &taken, &[], &[]);
    assert_eq!(refused.status, 400);
    assert!(
        error_of(&refused).starts_with(&format!("cannot listen on {taken}: ")),
        "{}",
        error_of(&refused)
    );
    // An address this computer does not have (TEST-NET-1).
    let elsewhere = listen_at(&server, &cookie, "192.0.2.1:8470", &["http://192.0.2.1:8470"], &[]);
    assert_eq!(elsewhere.status, 400);
    assert!(
        error_of(&elsewhere).starts_with("cannot listen on 192.0.2.1:8470: "),
        "{}",
        error_of(&elsewhere)
    );
    assert_eq!(
        served(&server, &cookie),
        before,
        "the old address still serves, the session too"
    );
    assert_eq!(config(&cli), saved, "nothing was saved");
}

#[test]
fn the_page_is_refused_what_the_command_line_refuses_and_a_flag_s_setting() {
    let cli = Cli::new();
    let port = free_port();
    let (server, cookie) = saved_on(&cli, port);
    let saved = config(&cli);
    let reachable = format!("0.0.0.0:{}", free_port());
    let refused = listen_at(&server, &cookie, &reachable, &[], &[]);
    assert_eq!(refused.status, 400);
    assert_eq!(
        error_of(&refused),
        format!(
            "listening on {reachable}, an address other than this computer's, needs an origin (--origin): the name people will type to reach the server, e.g. http://nas.local:{}",
            reachable.rsplit(':').next().unwrap()
        )
    );
    for (body, said) in [
        (
            json!({ "listen": "nas.local:1", "origins": [], "trust_proxy": [], "password": PASSWORD }),
            "\"nas.local:1\" is not an address and port, e.g. 0.0.0.0:8470",
        ),
        (
            json!({ "listen": "127.0.0.1:1", "origins": [], "password": PASSWORD }),
            "\"trust_proxy\" is missing",
        ),
        (
            json!({ "listen": "127.0.0.1:1", "origins": [1], "trust_proxy": [], "password": PASSWORD }),
            "\"origins\" is not a list of strings",
        ),
        (
            json!({ "listen": "127.0.0.1:0", "origins": [], "trust_proxy": [], "password": PASSWORD }),
            "port 0 picks a different port at every start and cannot be saved",
        ),
        (
            json!({ "listen": "127.0.0.1:1", "origins": [], "trust_proxy": [], "password": "wrong" }),
            "the password is wrong",
        ),
    ] {
        let reply = server.post("/api/admin/listen", &body.to_string(), &[("Cookie", cookie.as_str())]);
        assert_eq!(error_of(&reply), said, "{body}");
        assert_eq!(reply.status, if said.contains("password") { 403 } else { 400 }, "{body}");
    }
    assert_eq!(config(&cli), saved, "nothing was saved");
    assert_eq!(server.get("/").status, 200);
    drop(server);

    // Given by a flag, the setting is the command line's.
    let server = Server::start_listening(&cli, &["--port", "0"], NO_ENV);
    let cookie = server.login("anna", PASSWORD);
    let refused = listen_at(&server, &cookie, &format!("127.0.0.1:{}", free_port()), &[], &[]);
    assert_eq!((refused.status, error_of(&refused)), (409, "the server was started with --port, so where it listens is the command line's for this run; start it without --port, --listen, --origin and --trust-proxy to change it here".to_owned()));
    assert_eq!(config(&cli), saved);
}

#[test]
fn without_an_account_or_under_no_login_the_page_cannot_change_where_the_server_listens() {
    let refused = "log in to change where the server listens; without a login, stop the server and run `fotela listen set`";
    let cli = Cli::new();
    cli.run(&["listen", "set", "--port", &free_port().to_string()]).ok();
    let saved = config(&cli);
    let body = json!({ "listen": format!("127.0.0.1:{}", free_port()), "origins": [], "trust_proxy": [], "password": PASSWORD })
        .to_string();
    let server = Server::start_listening(&cli, &[], NO_ENV);
    let reply = server.post("/api/admin/listen", &body, &[]);
    assert_eq!((reply.status, error_of(&reply).as_str()), (403, refused), "no account");
    drop(server);
    create_account(&cli);
    let server = Server::start_listening(&cli, &["--no-login"], NO_ENV);
    let reply = server.post("/api/admin/listen", &body, &[]);
    assert_eq!((reply.status, error_of(&reply).as_str()), (403, refused), "--no-login");
    assert_eq!(config(&cli), saved);
}

/// Linux does not let `0.0.0.0:<port>` be bound while `127.0.0.1:<port>`
/// listens (measured 2026-12-04, in a Debian container); the server says
/// how to get there.
#[cfg(target_os = "linux")]
#[test]
fn widening_to_every_address_on_the_same_port_is_refused_with_the_way_there() {
    let cli = Cli::new();
    let port = free_port();
    let (server, cookie) = saved_on(&cli, port);
    let saved = config(&cli);
    let every = format!("0.0.0.0:{port}");
    let refused = listen_at(&server, &cookie, &every, &[&format!("http://nas.local:{port}")], &[]);
    assert_eq!(refused.status, 400);
    assert_eq!(
        error_of(&refused),
        format!(
            "cannot listen on {every} while the server listens on 127.0.0.1:{port}: they share port {port} and this system does not let both be listened on at once. Move to another port first, and from there to {every}"
        )
    );
    assert_eq!(config(&cli), saved);
    assert_eq!(server.get("/").status, 200);
}

/// macOS lets `0.0.0.0:<port>` be bound while `127.0.0.1:<port>` listens
/// (measured 2026-12-04): the server widens in one change, and a page on
/// this computer stays where it is, logged in.
#[cfg(target_os = "macos")]
#[test]
fn widening_to_every_address_on_the_same_port_keeps_the_page_and_its_session() {
    let cli = Cli::new();
    let port = free_port();
    let (server, cookie) = saved_on(&cli, port);
    let every = format!("0.0.0.0:{port}");
    let named = format!("http://nas.local:{port}");
    let moved = listen_at(&server, &cookie, &every, &[&named], &[]);
    assert_eq!(moved.status, 200, "{}", error_of(&moved));
    assert_eq!(moved.json()["origin"], format!("http://127.0.0.1:{port}"));
    assert_eq!(served(&server, &cookie)["listen"]["value"], every.as_str());
    let host = format!("nas.local:{port}");
    assert_eq!(server.request("/", &[("Host", &host)]).status, 200);
}

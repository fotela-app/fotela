//! The listening setting saved in `config.toml` (OpenSpec `admin-console`,
//! U3 and D8): `fotela listen set` and `show`, `serve` reading it when it is
//! given no listening flag, and a flag winning over it.

use crate::common;
use common::*;
use serde_json::{Value, json};
use std::ffi::OsStr;
use std::sync::atomic::{AtomicU32, Ordering};

const NO_ENV: &[(&str, &OsStr)] = &[];
const PASSWORD: &str = "correct horse";

fn create_account(cli: &Cli) {
    cli.run_with_input(&["account", "create", "anna", "--admin"], &format!("{PASSWORD}\n"))
        .ok();
}

/// A port nothing listens on, never the same one twice. It is below those the system gives out by
/// itself: such a one, let go here, could go to another test before the server takes it.
fn free_port() -> u16 {
    static ASKED: AtomicU32 = AtomicU32::new(0);
    loop {
        // Test processes that run at once have numbers of their own, sixteen apart.
        let n = std::process::id()
            .wrapping_mul(16)
            .wrapping_add(ASKED.fetch_add(1, Ordering::Relaxed));
        let port = 20_000 + (n % 12_000) as u16;
        if std::net::TcpListener::bind(("127.0.0.1", port)).is_ok() {
            return port;
        }
    }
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

/// `server`, asked at `127.0.0.1:<port>`.
fn at<T>(server: &mut Server, port: u16, ask: impl FnOnce(&Server) -> T) -> T {
    let was = std::mem::replace(&mut server.addr, format!("127.0.0.1:{port}"));
    let got = ask(server);
    server.addr = was;
    got
}

/// Keep the change that waits, from where `server.addr` is, as the page does.
fn keep(server: &Server, cookie: &str, extra: &[(&str, &str)]) -> Reply {
    let mut headers = vec![("Cookie", cookie)];
    headers.extend_from_slice(extra);
    server.post("/api/admin/listen/confirm", "{}", &headers)
}

/// The change that waits, as `GET /api/admin/server` says it, less the seconds left.
fn pending(server: &Server, cookie: &str, extra: &[(&str, &str)]) -> Value {
    let mut headers = vec![("Cookie", cookie)];
    headers.extend_from_slice(extra);
    let answer = server.request("/api/admin/server", &headers);
    assert_eq!(answer.status, 200, "{}", String::from_utf8_lossy(&answer.body));
    let mut pending = answer.json()["pending"].clone();
    if let Some(waiting) = pending.as_object_mut() {
        let left = waiting.remove("seconds_left").and_then(|s| s.as_u64()).expect("seconds_left");
        assert!((1..=120).contains(&left), "{left}");
    }
    pending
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
        json!({ "origin": format!("http://127.0.0.1:{second}"), "listen": format!("127.0.0.1:{second}"), "origins": [], "trust_proxy": [], "keep_within_s": 120 })
    );
    // Until it is kept, the old port answers as it did, the session too,
    // and says what waits; nothing is saved.
    let waiting = json!({ "listen": format!("127.0.0.1:{second}"), "origins": [], "trust_proxy": [], "here": false });
    assert_eq!(pending(&server, &cookie, &[]), waiting);
    assert_eq!(
        served(&server, &cookie)["listen"],
        json!({ "value": format!("127.0.0.1:{first}"), "from": "saved" })
    );
    assert!(
        config(&cli).contains(&format!("listen = \"127.0.0.1:{first}\"")),
        "{}",
        config(&cli)
    );
    let refused = keep(&server, &cookie, &[]);
    assert_eq!(
        (refused.status, error_of(&refused)),
        (
            409,
            format!(
                "keep this setting from a page that reaches the server where it now listens, 127.0.0.1:{second}, by a name it answers to (http://127.0.0.1:{second}, http://localhost:{second}, http://[::1]:{second}); this one came to 127.0.0.1:{first}"
            )
        )
    );
    let again = listen_at(&server, &cookie, &format!("127.0.0.1:{}", free_port()), &[], &[]);
    assert_eq!(again.status, 409, "{}", error_of(&again));
    assert!(
        error_of(&again).starts_with(&format!("the change to 127.0.0.1:{second} waits to be kept from there")),
        "{}",
        error_of(&again)
    );

    server.addr = format!("127.0.0.1:{second}");
    // The session's cookie was named for the old port: the new one asks for a login.
    assert_eq!(server.request("/api/admin/server", &[("Cookie", &cookie)]).status, 401);
    let cookie = server.login("anna", PASSWORD);
    assert!(cookie.starts_with(&format!("fotela_session_{second}=")), "{cookie}");
    let mut here = waiting.clone();
    here["here"] = true.into();
    assert_eq!(pending(&server, &cookie, &[]), here, "it can be kept from here");
    let kept = keep(&server, &cookie, &[]);
    assert_eq!(kept.status, 204, "{}", error_of(&kept));
    until_refused(first);
    assert_eq!(pending(&server, &cookie, &[]), Value::Null);
    assert_eq!(
        served(&server, &cookie)["listen"],
        json!({ "value": format!("127.0.0.1:{second}"), "from": "saved" })
    );
    assert!(
        config(&cli).contains(&format!("listen = \"127.0.0.1:{second}\"")),
        "{}",
        config(&cli)
    );
    let twice = keep(&server, &cookie, &[]);
    assert_eq!(
        (twice.status, error_of(&twice).as_str()),
        (409, "no change of where the server listens waits to be kept")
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
fn a_connection_kept_alive_on_the_old_address_is_answered_while_the_change_waits_and_closed_once_it_is_kept() {
    let cli = Cli::new();
    let first = free_port();
    let (mut server, cookie) = saved_on(&cli, first);
    let mut kept = KeptAlive::open(first);
    assert_eq!(kept.get("/"), 200);
    assert_eq!(kept.get("/"), 200, "kept alive");
    let second = free_port();
    let moved = listen_at(&server, &cookie, &format!("127.0.0.1:{second}"), &[], &[]);
    assert_eq!(moved.status, 200, "{}", error_of(&moved));
    assert_eq!(kept.get("/"), 200, "the old address is answered while the change waits");
    let kept_there = at(&mut server, second, |server| {
        let cookie = server.login("anna", PASSWORD);
        keep(server, &cookie, &[]).status
    });
    assert_eq!(kept_there, 204);
    assert!(kept.closed(), "a connection to the old address goes on being served");
}

/// How the tests that wait for a change to go back tune the server: two seconds.
fn going_back() -> [(&'static str, &'static OsStr); 1] {
    [(
        "FOTELA_DEBUG_TUNING",
        OsStr::new("durable=0,password_memory_kib=64,password_passes=1,listen_keep_ms=2000"),
    )]
}

#[test]
fn a_change_not_kept_in_time_goes_back_on_its_own_and_nothing_was_saved() {
    let cli = Cli::new();
    let first = free_port();
    cli.run(&["listen", "set", "--port", &first.to_string()]).ok();
    let saved = config(&cli);
    let server = Server::start_listening(&cli, &[], &going_back());
    let cookie = server.setup("anna", "Anna", PASSWORD);
    let second = free_port();
    let moved = listen_at(&server, &cookie, &format!("127.0.0.1:{second}"), &[], &[]);
    assert_eq!(moved.status, 200, "{}", error_of(&moved));
    assert_eq!(moved.json()["keep_within_s"], 2);
    // A page that went there and kept its connection, but never kept the change.
    let mut there = KeptAlive::open(second);
    assert_eq!(there.get("/"), 200);
    until_refused(second);
    assert!(there.closed(), "a connection to the address given up goes on being served");
    assert_eq!(pending(&server, &cookie, &[]), Value::Null);
    assert_eq!(
        served(&server, &cookie)["listen"],
        json!({ "value": format!("127.0.0.1:{first}"), "from": "saved" }),
        "the old address and its session, as before"
    );
    assert_eq!(config(&cli), saved, "nothing was saved");
    let again = listen_at(&server, &cookie, &format!("127.0.0.1:{}", free_port()), &[], &[]);
    assert_eq!(again.status, 200, "another change can be made: {}", error_of(&again));
}

#[test]
fn a_server_stopped_while_a_change_waits_starts_where_it_listened_before() {
    let cli = Cli::new();
    let first = free_port();
    let (server, cookie) = saved_on(&cli, first);
    let saved = config(&cli);
    let moved = listen_at(&server, &cookie, &format!("127.0.0.1:{}", free_port()), &[], &[]);
    assert_eq!(moved.status, 200, "{}", error_of(&moved));
    drop(server);
    assert_eq!(config(&cli), saved);
    let server = Server::start_listening(&cli, &[], NO_ENV);
    assert_eq!(server.addr, format!("127.0.0.1:{first}"));
}

/// The case found in review: a page at `http://nas.local:<first>` changes
/// only the port, and the name it is at is the setting's on the old port only.
#[test]
fn a_page_reached_by_its_name_that_changes_only_the_port_is_refused_before_binding_unless_the_name_follows() {
    let cli = Cli::new();
    create_account(&cli);
    let first = free_port();
    let named = |port: u16| format!("http://nas.local:{port}");
    let (every, origin) = (format!("0.0.0.0:{first}"), named(first));
    cli.run(&["listen", "set", "--listen", &every, "--origin", &origin]).ok();
    let saved = config(&cli);
    let mut server = Server::start_listening(&cli, &[], NO_ENV);
    let host = format!("nas.local:{first}");
    let page = [("Host", host.as_str()), ("Origin", origin.as_str())];
    let login = json!({ "login": "anna", "password": PASSWORD }).to_string();
    let logged = server.post("/api/v1/session", &login, &page);
    assert_eq!(logged.status, 200, "{}", error_of(&logged));
    let cookie = logged.header("set-cookie").unwrap().split(';').next().unwrap().to_owned();
    let second = free_port();
    let elsewhere = format!("0.0.0.0:{second}");
    let ask = |server: &Server, origins: &[&str]| {
        let body = json!({ "listen": elsewhere, "origins": origins, "trust_proxy": [], "password": PASSWORD });
        let mut headers = vec![("Cookie", cookie.as_str())];
        headers.extend_from_slice(&page);
        server.post("/api/admin/listen", &body.to_string(), &headers)
    };

    let forgotten = ask(&server, &[&origin]);
    assert_eq!(
        (forgotten.status, error_of(&forgotten)),
        (
            400,
            format!(
                "this page is at {origin}, so on port {second} it would be at {}, which the setting does not name: add {} to the origins",
                named(second),
                named(second)
            )
        )
    );
    assert!(
        std::net::TcpStream::connect(("127.0.0.1", second)).is_err(),
        "nothing was bound"
    );
    assert_eq!(config(&cli), saved);

    let moved = ask(&server, &[&named(second)]);
    assert_eq!(moved.status, 200, "{}", error_of(&moved));
    assert_eq!(moved.json()["origin"], named(second));
    let (host, origin) = (format!("nas.local:{second}"), named(second));
    let there = [("Host", host.as_str()), ("Origin", origin.as_str())];
    let kept = at(&mut server, second, |server| {
        let logged = server.post("/api/v1/session", &login, &there);
        assert_eq!(logged.status, 200, "the new name is answered: {}", error_of(&logged));
        let cookie = logged.header("set-cookie").unwrap().split(';').next().unwrap().to_owned();
        assert_eq!(pending(server, &cookie, &[("Host", host.as_str())])["here"], true);
        keep(server, &cookie, &there).status
    });
    assert_eq!(kept, 204);
    until_refused(first);
    assert!(
        config(&cli).contains(&format!("listen = \"{elsewhere}\"")),
        "{}",
        config(&cli)
    );
}

/// A proxy keeps its name whatever the port behind it: the page stays
/// where it is, but the change is kept only once the proxy leads to the
/// new port (here, a request to it as a proxy would send it).
#[test]
fn a_change_behind_a_proxy_is_kept_only_through_the_new_port() {
    let cli = Cli::new();
    create_account(&cli);
    let first = free_port();
    let proxy = "https://photos.example";
    cli.run(&["listen", "set", "--port", &first.to_string()]).ok();
    let mut server = Server::start_listening(&cli, &[], NO_ENV);
    let cookie = server.login("anna", PASSWORD);
    let named = listen_at(&server, &cookie, &format!("127.0.0.1:{first}"), &[proxy], &[]);
    assert_eq!(named.status, 200, "{}", error_of(&named));
    assert_eq!(keep(&server, &cookie, &[]).status, 204);
    let page = [("Host", "photos.example"), ("Origin", proxy)];
    let second = free_port();
    let body = json!({ "listen": format!("127.0.0.1:{second}"), "origins": [proxy], "trust_proxy": [], "password": PASSWORD });
    let mut headers = vec![("Cookie", cookie.as_str())];
    headers.extend_from_slice(&page);
    let moved = server.post("/api/admin/listen", &body.to_string(), &headers);
    assert_eq!(moved.status, 200, "{}", error_of(&moved));
    assert_eq!(moved.json()["origin"], proxy, "the page stays where it is");

    let through_old = keep(&server, &cookie, &page);
    assert_eq!(through_old.status, 409);
    assert!(
        error_of(&through_old).ends_with(&format!("this one came to 127.0.0.1:{first}")),
        "{}",
        error_of(&through_old)
    );
    let kept = at(&mut server, second, |server| {
        let login = json!({ "login": "anna", "password": PASSWORD }).to_string();
        let logged = server.post("/api/v1/session", &login, &page);
        let cookie = logged.header("set-cookie").unwrap().split(';').next().unwrap().to_owned();
        keep(server, &cookie, &page).status
    });
    assert_eq!(kept, 204);
    until_refused(first);
}

#[test]
fn two_changes_at_once_are_one_tried_and_the_other_refused_while_it_waits() {
    let cli = Cli::new();
    let first = free_port();
    let (mut server, cookie) = saved_on(&cli, first);
    let ports = [free_port(), free_port()];
    let answers: Vec<Reply> = std::thread::scope(|s| {
        let asked = ports.map(|port| {
            let (server, cookie) = (&server, &cookie);
            s.spawn(move || listen_at(server, cookie, &format!("127.0.0.1:{port}"), &[], &[]))
        });
        asked.into_iter().map(|a| a.join().unwrap()).collect()
    });
    let mut statuses: Vec<u16> = answers.iter().map(|a| a.status).collect();
    statuses.sort();
    assert_eq!(statuses, [200, 409], "{:?}", answers.iter().map(error_of).collect::<Vec<_>>());
    let tried = ports[answers.iter().position(|a| a.status == 200).unwrap()];
    let other = ports.into_iter().find(|p| *p != tried).unwrap();
    assert!(
        std::net::TcpStream::connect(("127.0.0.1", other)).is_err(),
        "{other} was bound"
    );
    let kept = at(&mut server, tried, |server| {
        let cookie = server.login("anna", PASSWORD);
        keep(server, &cookie, &[]).status
    });
    assert_eq!(kept, 204);
    until_refused(first);
    server.addr = format!("127.0.0.1:{tried}");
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
        pending(&server, &cookie, &[]),
        json!({ "listen": addr, "origins": ["https://photos.example"], "trust_proxy": ["127.0.0.1"], "here": true }),
        "the session lives on, and keeps it from where it is"
    );
    assert_eq!(keep(&server, &cookie, &[]).status, 204);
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
    // A connection through loopback still lands on the old listener, the
    // more specific; once the old is let go the new one takes it.
    assert_eq!(pending(&server, &cookie, &[])["here"], true);
    assert_eq!(keep(&server, &cookie, &[]).status, 204);
    assert_eq!(served(&server, &cookie)["listen"]["value"], every.as_str());
    let host = format!("nas.local:{port}");
    assert_eq!(server.request("/", &[("Host", &host)]).status, 200);
}

// ---- The share address ----------------------------------------------------------------------

/// `GET /api/admin/server`'s share fields, asked with `cookie`.
fn share_served(server: &Server, cookie: &str) -> Value {
    let answer = server.request("/api/admin/server", &[("Cookie", cookie)]);
    assert_eq!(answer.status, 200, "{}", String::from_utf8_lossy(&answer.body));
    let answer = answer.json();
    json!({ "share_listen": answer["share_listen"], "share_origins": answer["share_origins"] })
}

/// A change of where the server listens that leaves it where it is and says `share` of the share address.
fn share_at(server: &Server, cookie: &str, main: u16, share: Value) -> Reply {
    let mut body = json!({
        "listen": format!("127.0.0.1:{main}"),
        "origins": [],
        "trust_proxy": [],
        "password": PASSWORD,
    });
    for (key, value) in share.as_object().unwrap() {
        body[key] = value.clone();
    }
    server.post("/api/admin/listen", &body.to_string(), &[("Cookie", cookie)])
}

/// Whether the guests' routes answer at `port`: 200 where they do (they ask who is asking, and
/// 401 or 403 says so), 404 where they are not.
fn guests_at(server: &mut Server, port: u16) -> u16 {
    match at(server, port, |s| s.get("/c/album").status) {
        404 => 404,
        _ => 200,
    }
}

/// A saved setting on `main`, with the share address `share` written into its `[serve]` table by hand.
fn saved_with_share(cli: &Cli, main: u16, share: u16) {
    cli.run(&["listen", "set", "--port", &main.to_string()]).ok();
    let mut text = config(cli);
    text.push_str(&format!("share_listen = \"127.0.0.1:{share}\"\nshare_origins = []\n"));
    std::fs::write(cli.data().join("config.toml"), text).unwrap();
}

#[test]
fn a_saved_share_address_is_served_when_no_flag_is_given_and_listen_set_leaves_it_be() {
    let cli = Cli::new();
    create_account(&cli);
    let (main, share) = (free_port(), free_port());
    saved_with_share(&cli, main, share);
    let other = free_port();
    cli.run(&["listen", "set", "--port", &other.to_string()]).ok();
    assert!(
        config(&cli).contains(&format!("share_listen = \"127.0.0.1:{share}\"\n")),
        "{}",
        config(&cli)
    );
    cli.run(&["listen", "set", "--port", &main.to_string()]).ok();

    let mut server = Server::start_listening(&cli, &[], NO_ENV);
    let cookie = server.login("anna", PASSWORD);
    assert_eq!(
        share_served(&server, &cookie),
        json!({
            "share_listen": { "value": format!("127.0.0.1:{share}"), "from": "saved" },
            "share_origins": { "value": [], "from": "saved" },
        })
    );
    assert_eq!(guests_at(&mut server, share), 200, "guests come in at the saved address");
    assert_eq!(guests_at(&mut server, main), 404, "and not at the server's own");
    assert_eq!(at(&mut server, share, |s| s.get("/api/v1/albums").status), 404);
    drop(server);

    // A flag wins, and with it the saved share address is not read.
    let mut server = Server::start_listening(&cli, &["--port", "0"], NO_ENV);
    let cookie = server.login("anna", PASSWORD);
    assert_eq!(
        share_served(&server, &cookie),
        json!({
            "share_listen": { "value": null, "from": "default" },
            "share_origins": { "value": [], "from": "default" },
        })
    );
    let port: u16 = server.addr.rsplit(':').next().unwrap().parse().unwrap();
    assert_eq!(guests_at(&mut server, port), 200, "the guests' door is the server's own");
    drop(server);

    let given = free_port();
    let mut server = Server::start_listening(&cli, &["--share-listen", &format!("127.0.0.1:{given}")], NO_ENV);
    let cookie = server.login("anna", PASSWORD);
    assert_eq!(
        share_served(&server, &cookie)["share_listen"],
        json!({ "value": format!("127.0.0.1:{given}"), "from": "flag", "flag": "--share-listen" })
    );
    assert_eq!(guests_at(&mut server, given), 200);
    until_refused(share);
}

#[test]
fn a_saved_share_address_the_server_would_refuse_stops_a_start_that_gives_no_flag() {
    let cli = Cli::new();
    create_account(&cli);
    let main = free_port();
    cli.run(&["listen", "set", "--port", &main.to_string()]).ok();
    let mut text = config(&cli);
    text.push_str(&format!("share_listen = \"127.0.0.1:{main}\"\n"));
    std::fs::write(cli.data().join("config.toml"), text).unwrap();
    let run = cli.run(&["serve"]);
    refused(&run, "the share address is the address of the server itself");
    assert!(
        run.stderr.contains("this is the share address saved in config.toml"),
        "{}",
        run.stderr
    );
}

#[test]
fn a_share_address_added_from_the_page_is_kept_from_the_server_s_own_address_and_taken_away_with_null() {
    let cli = Cli::new();
    let main = free_port();
    let (mut server, cookie) = saved_on(&cli, main);
    let saved = config(&cli);
    let share = free_port();
    assert_eq!(
        guests_at(&mut server, main),
        200,
        "no share address: the guests' door is the server's own"
    );

    let added = share_at(
        &server,
        &cookie,
        main,
        json!({ "share_listen": format!("127.0.0.1:{share}"), "share_origins": [] }),
    );
    assert_eq!(added.status, 200, "{}", error_of(&added));
    assert_eq!(added.json()["share_listen"], json!(format!("127.0.0.1:{share}")));
    assert_eq!(added.json()["share_origins"], json!([]));
    assert_eq!(config(&cli), saved, "nothing is saved until it is kept");
    assert_eq!(guests_at(&mut server, share), 200, "the new address answers while it waits");
    assert_eq!(
        pending(&server, &cookie, &[])["share_listen"],
        json!(format!("127.0.0.1:{share}"))
    );
    // The page that is at the server's own address keeps it.
    let kept = keep(&server, &cookie, &[]);
    assert_eq!(kept.status, 204, "{}", error_of(&kept));
    assert_eq!(pending(&server, &cookie, &[]), Value::Null);
    assert_eq!(guests_at(&mut server, share), 200);
    assert_eq!(guests_at(&mut server, main), 404, "the guests' door has moved");
    assert_eq!(
        at(&mut server, share, |s| s.get("/").status),
        404,
        "and nothing else is served there"
    );
    assert!(
        config(&cli).contains(&format!("share_listen = \"127.0.0.1:{share}\"\nshare_origins = []\n")),
        "{}",
        config(&cli)
    );
    assert_eq!(
        share_served(&server, &cookie)["share_listen"],
        json!({ "value": format!("127.0.0.1:{share}"), "from": "saved" })
    );

    // Moved to another port, it is kept as the main address is, and the old one is let go.
    let moved = free_port();
    let reply = share_at(
        &server,
        &cookie,
        main,
        json!({ "share_listen": format!("127.0.0.1:{moved}") }),
    );
    assert_eq!(reply.status, 200, "{}", error_of(&reply));
    assert_eq!(guests_at(&mut server, share), 200, "the old address answers while it waits");
    assert_eq!(guests_at(&mut server, moved), 200);
    assert_eq!(keep(&server, &cookie, &[]).status, 204);
    until_refused(share);
    assert_eq!(guests_at(&mut server, moved), 200);
    assert!(config(&cli).contains(&format!("share_listen = \"127.0.0.1:{moved}\"")));

    // Taken away: the guests' door is the server's own again, and the keys are gone from the file.
    let gone = share_at(&server, &cookie, main, json!({ "share_listen": null }));
    assert_eq!(gone.status, 200, "{}", error_of(&gone));
    assert_eq!(gone.json()["share_listen"], Value::Null);
    assert_eq!(keep(&server, &cookie, &[]).status, 204);
    until_refused(moved);
    assert_eq!(guests_at(&mut server, main), 200);
    assert_eq!(config(&cli), saved, "as it was before there was a share address");
    drop(server);
    let server = Server::start_listening(&cli, &[], NO_ENV);
    assert_eq!(server.addr, format!("127.0.0.1:{main}"));
}

#[test]
fn a_share_change_not_kept_in_time_goes_back_with_the_main_one_and_nothing_was_saved() {
    let cli = Cli::new();
    let (main, share) = (free_port(), free_port());
    cli.run(&["listen", "set", "--port", &main.to_string()]).ok();
    let saved = config(&cli);
    let mut server = Server::start_listening(&cli, &[], &going_back());
    let cookie = server.setup("anna", "Anna", PASSWORD);
    let added = share_at(
        &server,
        &cookie,
        main,
        json!({ "share_listen": format!("127.0.0.1:{share}") }),
    );
    assert_eq!(added.status, 200, "{}", error_of(&added));
    assert_eq!(guests_at(&mut server, share), 200);
    until_refused(share);
    assert_eq!(pending(&server, &cookie, &[]), Value::Null);
    assert_eq!(
        guests_at(&mut server, main),
        200,
        "the guests' door is the server's own again"
    );
    assert_eq!(
        share_served(&server, &cookie)["share_listen"],
        json!({ "value": null, "from": "default" })
    );
    assert_eq!(config(&cli), saved, "nothing was saved");

    // Taking one away that is not kept comes back too.
    let share = free_port();
    drop(server);
    saved_with_share(&cli, main, share);
    let mut server = Server::start_listening(&cli, &[], &going_back());
    let cookie = server.login("anna", PASSWORD);
    let saved = config(&cli);
    assert_eq!(guests_at(&mut server, main), 404);
    let gone = share_at(&server, &cookie, main, json!({ "share_listen": null }));
    assert_eq!(gone.status, 200, "{}", error_of(&gone));
    assert_eq!(guests_at(&mut server, share), 200, "it answers while it waits");
    assert_eq!(guests_at(&mut server, main), 200, "and so does the server's own");
    std::thread::sleep(std::time::Duration::from_millis(2600));
    assert_eq!(guests_at(&mut server, main), 404);
    assert_eq!(guests_at(&mut server, share), 200, "the share address is still there");
    assert_eq!(config(&cli), saved);
}

#[test]
fn the_page_cannot_change_a_share_address_a_flag_gave_nor_one_the_command_line_refuses() {
    let cli = Cli::new();
    let main = free_port();
    let (server, cookie) = saved_on(&cli, main);
    let saved = config(&cli);
    for (share, said) in [
        (
            json!({ "share_listen": format!("127.0.0.1:{main}") }),
            "the share address is the address of the server itself: give the guests a port of their own",
        ),
        (
            json!({ "share_listen": "0.0.0.0:47123", "share_origins": [] }),
            "listening on 0.0.0.0:47123, an address other than this computer's, needs an origin (--origin): the name people will type to reach the server, e.g. http://nas.local:47123",
        ),
        (
            json!({ "share_listen": "127.0.0.1:0" }),
            "port 0 picks a different port at every start and cannot be saved",
        ),
        (
            json!({ "share_listen": "127.0.0.1:47124", "share_origins": ["share.example"] }),
            "share.example is not an origin: write it as https://name or http://name:port",
        ),
        (
            json!({ "share_listen": null, "share_origins": ["https://share.example"] }),
            "\"share_origins\" names a share address that \"share_listen\" takes away",
        ),
        (
            json!({ "share_origins": ["https://share.example"] }),
            "there is no share address to give names to; send \"share_listen\" too",
        ),
        (json!({ "share_listen": 1 }), "\"share_listen\" is not a string or null"),
    ] {
        let reply = share_at(&server, &cookie, main, share.clone());
        assert_eq!((reply.status, error_of(&reply)), (400, said.to_owned()), "{share}");
    }
    assert_eq!(config(&cli), saved, "nothing was saved");
    drop(server);

    let given = free_port();
    let server = Server::start_listening(&cli, &["--share-listen", &format!("127.0.0.1:{given}")], NO_ENV);
    let cookie = server.login("anna", PASSWORD);
    let other = free_port();
    let refused = share_at(
        &server,
        &cookie,
        main,
        json!({ "share_listen": format!("127.0.0.1:{other}") }),
    );
    assert_eq!(
        (refused.status, error_of(&refused)),
        (
            409,
            "the server was started with --share-listen, so where it serves guests is the command line's for this run; start it without --share-listen and --share-origin to change it here"
                .to_owned()
        )
    );
    // The main setting alone may change, and the share address in the file is what the file had.
    let moved = share_at(&server, &cookie, main, json!({}));
    assert_eq!(moved.status, 200, "{}", error_of(&moved));
    assert_eq!(keep(&server, &cookie, &[]).status, 204);
    assert_eq!(config(&cli), saved, "the flag's share address is not saved");
}

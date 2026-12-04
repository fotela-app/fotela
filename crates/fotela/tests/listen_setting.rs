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

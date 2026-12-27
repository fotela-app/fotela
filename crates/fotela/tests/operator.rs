//! The socket on which `serve` answers whoever runs it (`[operator]` in `config.toml`, OpenSpec
//! `operator-channel`), asked of the real binary.

use crate::common;

use common::*;
use serde_json::{Value, json};
use std::ffi::OsStr;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::fs::{FileTypeExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const PASSWORD: &str = "correct horse";
const ENV: [(&str, &str); 1] = [("FOTELA_DEBUG_TUNING", "durable=0,password_memory_kib=64,password_passes=1")];
/// In every name a library has in [`no_answer_of_the_channel_holds_a_word_from_a_library`].
const WORD: &str = "zebrafinch";

/// The settings are `text`, and where the originals are when they are in a storage.
fn configure(cli: &Cli, text: &str) {
    let config = cli.data().join("config.toml");
    let before = std::fs::read_to_string(&config).unwrap();
    let originals = before.find("[originals]").map_or("", |at| &before[at..]);
    std::fs::write(config, format!("{text}\n{originals}")).unwrap();
}

/// A data directory with an operator, and where the socket is made.
fn operated() -> (Cli, PathBuf) {
    let cli = Cli::new();
    let socket = cli.dir.path().join("op.sock");
    configure(&cli, &format!("[operator]\nsocket = {socket:?}\n"));
    (cli, socket)
}

fn start(cli: &Cli) -> (Server, Captured) {
    Server::start_captured(cli, &[], &ENV.map(|(name, value)| (name, OsStr::new(value))))
}

fn connect(socket: &Path) -> UnixStream {
    let stream = UnixStream::connect(socket).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
    stream
}

/// The raw line that answers `line`.
fn said(socket: &Path, line: &str) -> String {
    let mut stream = connect(socket);
    stream.write_all(format!("{line}\n").as_bytes()).unwrap();
    let mut answer = String::new();
    BufReader::new(stream).read_line(&mut answer).unwrap();
    answer
}

fn state(socket: &Path) -> Value {
    let answer: Value = serde_json::from_str(&said(socket, r#"{"v":1,"ask":"state"}"#)).unwrap();
    assert_eq!((&answer["v"], &answer["ok"]), (&json!(1), &json!(true)), "{answer}");
    answer["state"].clone()
}

fn until(what: &str, done: impl Fn() -> bool) {
    let end = Instant::now() + Duration::from_secs(120);
    while !done() {
        assert!(Instant::now() < end, "{what}");
        std::thread::sleep(Duration::from_millis(25));
    }
}

/// Whether restic is there; a skip says so, and fails where it was promised.
fn restic() -> bool {
    let tool = std::env::var_os("FOTELA_BACKUP_TOOL_DIR").map(PathBuf::from);
    let there = tool.is_some_and(|dir| dir.join("restic").is_file());
    if !there {
        eprintln!("no restic found: NOT TESTED");
        let promised = std::env::var("FOTELA_TEST_BACKUP").as_deref() == Ok("works");
        assert!(!promised, "no restic was found");
    }
    there
}

#[test]
fn without_an_operator_there_is_no_socket_and_the_command_says_what_to_add() {
    let cli = Cli::new();
    let (_server, _) = start(&cli);
    let sockets = std::fs::read_dir(cli.dir.path())
        .unwrap()
        .chain(std::fs::read_dir(cli.data()).unwrap());
    for entry in sockets {
        let entry = entry.unwrap();
        assert!(!entry.file_type().unwrap().is_socket(), "{:?}", entry.path());
    }
    let run = cli.run(&["operator", "state"]);
    assert_eq!(run.code, 2, "{}", run.stdout);
    assert!(run.stderr.contains("[operator]"), "{}", run.stderr);
}

#[test]
fn the_state_has_exactly_these_fields_and_only_the_servers_own_user_may_ask() {
    let (cli, socket) = operated();
    cli.import().ok();
    let down = cli.run(&["operator", "state"]);
    assert_eq!(down.code, 2, "{}", down.stdout);
    assert!(down.stderr.contains("nothing answers"), "{}", down.stderr);

    let (server, _) = start(&cli);
    let mode = std::fs::symlink_metadata(&socket).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);

    let anna = server.setup("anna", "Anna", PASSWORD);
    let page = server.request("/api/admin/server", &[("Cookie", &anna)]).json();
    let mut answer = state(&socket);
    assert!(answer["uptime_seconds"].take().is_u64());
    let bytes = answer["photo_bytes"].take();
    assert!(bytes.as_u64().unwrap() > 0);
    assert_eq!(bytes, page["resources"]["originals_bytes"]);
    let rest = json!({
        "version": env!("CARGO_PKG_VERSION"), "uptime_seconds": null, "health": "ok", "look_only": false, "fixed": ["listen"],
        "photo_bytes": null, "backup": { "set_up": false, "running": false },
    });
    assert_eq!(answer, rest);
    assert_eq!(
        page["fixed"],
        json!(["listen"]),
        "nothing but the operator writes config.toml"
    );

    // The command asks while the server holds the data directory.
    let asked = cli.run(&["operator", "state", "--json"]).ok().json();
    assert_eq!(asked["photo_bytes"], bytes);
    let words = cli.run(&["operator", "state"]).ok().stdout;
    assert!(words.contains("no backup is set up") && words.contains("listen"), "{words}");
}

#[test]
fn a_backup_shows_as_the_last_good_one_and_a_later_failure_beside_it() {
    if !restic() {
        return;
    }
    let (cli, socket) = operated();
    cli.import().ok();
    let repo = cli.dir.path().join("repo");
    std::fs::create_dir(&repo).unwrap();
    let (server, _) = start(&cli);
    let anna = server.setup("anna", "Anna", PASSWORD);
    let cookie = [("Cookie", anna.as_str())];
    let folder = json!({ "dir": repo, "external": false, "password": PASSWORD }).to_string();
    assert_eq!(server.post("/api/backup/folder", &folder, &cookie).status, 200);
    let backup = || state(&socket)["backup"].clone();
    assert_eq!((&backup()["set_up"], backup().get("last_good")), (&json!(true), None));

    assert_eq!(server.post("/api/backup/start", "{}", &cookie).status, 202);
    until("the backup was not told", || {
        let now = backup();
        now["last_try"]["result"] == "complete" && now["last_good"].is_string() && now["bytes"].as_u64() > Some(0)
    });
    let good = backup()["last_good"].clone();
    assert_eq!(state(&socket).get("last_failure"), None);

    std::fs::rename(&repo, cli.dir.path().join("gone")).unwrap();
    assert_eq!(server.post("/api/backup/start", "{}", &cookie).status, 202);
    until("the failure was not told", || backup()["last_try"]["result"] == "failed");
    let now = state(&socket);
    assert_eq!(
        (&now["backup"]["last_good"], &now["last_failure"]["job"]),
        (&good, &json!("backup"))
    );

    // It is read again from the folder after a restart.
    drop(server);
    std::fs::rename(cli.dir.path().join("gone"), &repo).unwrap();
    let (_server, _) = start(&cli);
    until("the last good backup was not read again", || backup()["last_good"] == good);
}

#[test]
fn a_killed_server_answers_on_the_same_path_again() {
    let (cli, socket) = operated();
    let (server, _) = start(&cli);
    // `Server` kills its process and gives it no time to tidy.
    drop(server);
    assert!(std::fs::symlink_metadata(&socket).unwrap().file_type().is_socket());
    let (_server, _) = start(&cli);
    assert_eq!(state(&socket)["health"], "ok");
    let left: Vec<_> = list(cli.dir.path())
        .into_iter()
        .filter(|name| name.starts_with(".fotela-"))
        .collect();
    assert!(left.is_empty(), "{left:?}");
}

#[test]
fn what_else_is_on_the_path_keeps_serve_from_starting_and_is_left_alone() {
    let (cli, socket) = operated();
    let refused = |said: &str| {
        let run = cli.run(&["serve", "--port", "0"]);
        assert_eq!(run.code, 2, "{}", run.stdout);
        assert!(run.stderr.contains(said) && run.stderr.contains("op.sock"), "{}", run.stderr);
    };
    std::fs::write(&socket, "a file of somebody's").unwrap();
    refused("not a socket");
    assert_eq!(std::fs::read_to_string(&socket).unwrap(), "a file of somebody's");
    std::fs::remove_file(&socket).unwrap();

    let other = UnixListener::bind(&socket).unwrap();
    refused("another program answers");
    other.set_nonblocking(true).unwrap();
    assert!(other.accept().is_ok(), "the other program is still the one that is reached");
}

#[test]
fn an_operators_table_that_cannot_be_used_keeps_serve_from_starting() {
    let (cli, _) = operated();
    for (text, said) in [
        ("[operator]\nsocket = \"op.sock\"\n".to_owned(), "absolute path"),
        (
            format!("[operator]\nsocket = {:?}\n", cli.data().join("op.sock")),
            "inside the data directory",
        ),
        (
            format!("[operator]\nsocket = {:?}\n", cli.dir.path().join("none/op.sock")),
            "is not there",
        ),
        (
            format!(
                "[operator]\nsocket = {:?}\nlook_onyl = true\n",
                cli.dir.path().join("op.sock")
            ),
            "look_onyl",
        ),
    ] {
        configure(&cli, &text);
        let run = cli.run(&["serve", "--port", "0"]);
        assert_eq!(run.code, 2, "{text}: {}", run.stdout);
        assert!(run.stderr.contains(said), "{text}: {}", run.stderr);
    }
}

#[test]
fn four_are_answered_at_once_and_one_that_says_nothing_or_too_much_is_closed() {
    let (cli, socket) = operated();
    let (_server, _) = start(&cli);
    let started = Instant::now();
    let mut silent: Vec<_> = (0..4).map(|_| connect(&socket)).collect();
    // A fifth waits until one of the four is closed for its silence, and is answered then.
    assert!(said(&socket, r#"{"v":1,"ask":"state"}"#).contains("\"ok\":true"));
    assert!(started.elapsed() >= Duration::from_secs(9), "{:?}", started.elapsed());
    for stream in &mut silent {
        assert_eq!(stream.read(&mut [0; 1]).unwrap(), 0);
    }

    let bad = "{\"v\":1,\"ok\":false,\"error\":\"bad_request\"}\n";
    // Two lines that come together are answered each.
    let mut two = connect(&socket);
    two.write_all(b"hello\n{\"v\":1,\"ask\":\"state\"}\n").unwrap();
    two.shutdown(std::net::Shutdown::Write).unwrap();
    let mut answers = String::new();
    two.read_to_string(&mut answers).unwrap();
    assert!(answers.starts_with(bad) && answers.contains("\"ok\":true"), "{answers}");
    // Exactly as long as is read, and one more: the connection ends there, whatever would follow.
    let line = |length: usize| format!("{{\"v\":1,\"ask\":\"state\"{}}}", " ".repeat(length - 21));
    assert!(said(&socket, &line(4095)).contains("\"ok\":true"));
    assert_eq!(said(&socket, &line(4096)), bad);
}

fn login(server: &Server, name: &str, password: &str) -> Reply {
    let body = json!({ "login": name, "password": password }).to_string();
    server.post("/api/v1/session", &body, &[])
}

fn reset(server: &Server, token: &str) -> u16 {
    let body = json!({ "token": token, "password": PASSWORD }).to_string();
    server.post("/api/reset", &body, &[]).status
}

/// The token of a first link that was made.
fn first_link(cli: &Cli) -> String {
    let link = cli.run(&["operator", "first-link", "--json"]).ok().json();
    assert!(link["ends"].is_string(), "{link}");
    let path = link["path"].as_str().unwrap();
    let token = path.strip_prefix("/reset#").unwrap();
    assert!(token.starts_with("fr1_"), "{path}");
    token.to_owned()
}

#[test]
fn a_first_link_sets_the_password_of_an_account_made_without_one_and_then_none_is_made_again() {
    let (cli, socket) = operated();
    let made = cli.run(&["account", "create", "anna", "--admin", "--no-password"]).ok();
    assert!(made.stdout.contains("nobody can log in"), "{}", made.stdout);
    assert!(cli.run(&["account", "list"]).ok().stdout.contains("no password yet"));
    let (server, log) = start(&cli);

    // Nobody is let in without logging in, nor with anything that could stand for no password.
    assert_eq!(server.request("/api/v1/libraries", &[]).status, 401);
    let wrong = login(&server, "nobody", PASSWORD);
    for password in ["", "unset", PASSWORD] {
        let refused = login(&server, "anna", password);
        assert_eq!(
            (refused.status, refused.body),
            (wrong.status, wrong.body.clone()),
            "{password:?}"
        );
    }
    let phone = json!({ "login": "anna", "password": "unset", "name": "Phone" }).to_string();
    let refused = server.bare("POST", "/api/v1/devices", &[], Some(&phone));
    assert_eq!(refused.status, wrong.status);

    let first = first_link(&cli);
    let second = first_link(&cli);
    assert_eq!(reset(&server, &first), 404);
    assert_eq!(reset(&server, &second), 204);
    assert_eq!(reset(&server, &second), 404);
    assert_eq!(login(&server, "anna", PASSWORD).status, 200);

    // Refused for good: what decides it is no cache.
    let in_use = || {
        let answer = said(&socket, r#"{"v":1,"ask":"first_link"}"#);
        assert_eq!(answer, "{\"v\":1,\"ok\":false,\"error\":\"in_use\"}\n");
    };
    in_use();
    drop(server);
    let log = String::from_utf8(log.finish()).unwrap();
    assert!(
        log.contains("a link for the first administrator's password was made"),
        "{log}"
    );
    assert!(!log.contains(&first) && !log.contains(&second), "{log}");
    for cache in ["db", "derived"] {
        let _ = std::fs::remove_dir_all(cli.data().join(cache));
    }
    let (_server, _) = start(&cli);
    in_use();
    let refused = cli.run(&["operator", "first-link"]);
    assert_eq!(refused.code, 2, "{}", refused.stdout);
    assert!(refused.stderr.contains("never had a password"), "{}", refused.stderr);
}

#[test]
fn after_a_restore_no_first_link_is_made_for_an_account_that_had_a_password() {
    if !restic() {
        return;
    }
    let (cli, _) = operated();
    let repo = cli.dir.path().join("repo");
    std::fs::create_dir(&repo).unwrap();
    let repo = repo.to_str().unwrap();
    cli.run(&["account", "create", "anna", "--admin", "--no-password"]).ok();
    cli.run_with_input(&["account", "password", "anna"], &format!("{PASSWORD}\n"))
        .ok();
    cli.run(&["backup", "set", repo]).ok();
    cli.run(&["backup", "push"]).ok();
    let copy = cli.dir.path().join("copy");
    cli.run(&["backup", "restore", "--from", repo, copy.to_str().unwrap()]).ok();

    let socket = cli.dir.path().join("copy.sock");
    let table = format!("[operator]\nsocket = {socket:?}\n");
    std::fs::write(copy.join("config.toml"), table).unwrap();
    let mut env = ENV.map(|(name, value)| (name, OsStr::new(value))).to_vec();
    env.push(("FOTELA_DATA", copy.as_os_str()));
    let (_server, _) = Server::start_captured(&cli, &[], &env);
    let answer = said(&socket, r#"{"v":1,"ask":"first_link"}"#);
    assert!(answer.contains("in_use"), "{answer}");
}

#[test]
fn a_server_others_can_reach_starts_with_an_account_that_has_no_password_and_makes_none_without_one() {
    let (cli, socket) = operated();
    let (server, _) = start(&cli);
    let answer = said(&socket, r#"{"v":1,"ask":"first_link"}"#);
    assert!(answer.contains("no_account"), "{answer}");
    drop(server);
    cli.run(&["account", "create", "anna", "--admin", "--no-password"]).ok();
    let args = ["--listen", "0.0.0.0:0", "--origin", "https://photos.example"];
    let server = Server::start_listening(&cli, &args, &ENV.map(|(name, value)| (name, OsStr::new(value))));
    assert_eq!(server.request("/api/v1/libraries", &[]).status, 401);
    let setup = json!({ "login": "eve", "name": "Eve", "password": PASSWORD }).to_string();
    assert_eq!(server.post("/api/setup", &setup, &[]).status, 409);
}

/// Every question there is: a command of `fotela operator` each.
fn questions(cli: &Cli) -> Vec<String> {
    let help = cli.run(&["operator", "--help"]).ok().stdout;
    let commands = help.split("Commands:").nth(1).unwrap().split("Options:").next().unwrap();
    let names = commands
        .lines()
        .filter_map(|line| line.strip_prefix("  "))
        .filter(|line| !line.starts_with(' '));
    let names = names
        .filter_map(|line| line.split(' ').next())
        .filter(|name| !["", "help"].contains(name));
    names.map(|name| name.replace('-', "_")).collect()
}

#[test]
fn no_answer_of_the_channel_holds_a_word_from_a_library() {
    let (cli, socket) = operated();
    cli.write(
        &format!("{WORD}.jpg"),
        &fotela_media::testkit::photo_jpeg(&Default::default(), 64, 32),
    );
    cli.import().ok();
    cli.run(&["library", "create", &format!("{WORD}-lib"), "--name", WORD]).ok();
    let watched = cli.dir.path().join(format!("{WORD}-in"));
    std::fs::create_dir(&watched).unwrap();
    cli.run(&["watch", "add", watched.to_str().unwrap(), "--library", &format!("{WORD}-lib")])
        .ok();

    let (server, log) = start(&cli);
    let anna = server.setup(WORD, WORD, PASSWORD);
    let cookie = [("Cookie", anna.as_str())];
    let photo = server.request("/api/v1/libraries/family/timeline?undated=1", &cookie).json();
    let photo = photo["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["name"].as_str().unwrap().contains(WORD));
    let photo = photo.unwrap()["id"].clone();
    for (n, op, args) in [
        (
            1,
            "album.create",
            json!({ "album_id": "01JDXN00000000000000000910", "title": WORD }),
        ),
        (2, "tag.add", json!({ "assets": [photo], "tag": WORD })),
        (3, "asset.trash", json!({ "assets": [photo] })),
    ] {
        let body = json!({ "op_id": format!("01JDXN0000000000000000090{n}"), "op": op, "args": args }).to_string();
        let done = server.post("/api/v1/libraries/family/ops", &body, &cookie);
        assert_eq!(done.status, 200, "{op}: {}", String::from_utf8_lossy(&done.body));
    }
    server.request(&format!("/api/v1/libraries/family/search?q={WORD}"), &cookie);

    let ask = || {
        let mut answers = String::new();
        let questions = questions(&cli);
        assert!(questions.contains(&"state".to_owned()), "{questions:?}");
        for question in &questions {
            answers += &said(&socket, &json!({ "v": 1, "ask": question }).to_string());
        }
        // Every way of being refused, each naming the word.
        for line in [
            WORD.to_owned(),
            json!({ "v": 1, "ask": WORD }).to_string(),
            json!({ "v": 2, "ask": "state", "why": WORD }).to_string(),
            json!({ "v": 1, "ask": "state", WORD: 1 }).to_string(),
        ] {
            let answer = said(&socket, &line);
            assert!(answer.contains("bad_request"), "{line}: {answer}");
            answers += &answer;
        }
        assert!(!answers.contains(WORD), "{answers}");
        answers
    };
    ask();

    // Jobs that fail, and whose sentences name what they are about.
    std::fs::remove_file(&cli.original_paths()[0]).unwrap();
    assert_eq!(server.post("/api/admin/verify", r#"{"full": true}"#, &cookie).status, 202);
    until("the verify did not fail", || {
        state(&socket)["last_failure"]["job"] == "verify"
    });
    ask();
    if restic() {
        let repo = cli.dir.path().join(format!("{WORD}-repo"));
        std::fs::create_dir(&repo).unwrap();
        let folder = json!({ "dir": repo, "external": false, "password": PASSWORD }).to_string();
        assert_eq!(server.post("/api/backup/folder", &folder, &cookie).status, 200);
        std::fs::remove_dir_all(&repo).unwrap();
        assert_eq!(server.post("/api/backup/start", "{}", &cookie).status, 202);
        until("the backup did not fail", || {
            state(&socket)["backup"]["last_try"]["result"] == "failed"
        });
        let why = server.request("/api/backup", &cookie).json()["failed"]["message"].to_string();
        assert!(why.contains(WORD), "the page is told more: {why}");
        ask();
    }

    // Nor is what somebody sends to the channel written to the log.
    said(&socket, "magpie");
    drop(server);
    let log = String::from_utf8(log.finish()).unwrap();
    assert!(!log.contains("magpie"), "{log}");
}

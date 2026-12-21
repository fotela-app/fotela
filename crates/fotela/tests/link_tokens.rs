//! What the `invitations` specification promises about secrets (OpenSpec change
//! `family-and-friends`), asked of the real binary: a link's token is in the three answers that
//! issue or show one, and nowhere else.

use crate::common;
use common::*;
use serde_json::{Value, json};
use std::ffi::OsStr;

const ANNA: &str = "anna's long password";
const CARL: &str = "carl's long password";
const BEN: &str = "ben's long password";
const NEW: &str = "a brand new password";

/// Cheap hashes, and wrong links never slowed.
const QUIET: &str = "batch_files=4,durable=0,segment_max_records=3,password_memory_kib=64,password_passes=1,\
                     login_delay_after=1000,login_lock_after=1000";

/// One answer: what it was, its status, headers and body, and whether it may carry a token.
type Answer = (String, Vec<(String, String)>, Vec<u8>, bool);

/// What the test sent and what came back, kept to look through at the end.
#[derive(Default)]
struct Tape {
    /// Every request line: method, path and query.
    lines: Vec<String>,
    /// Every answer: what it was, its status, headers and body, and whether it may carry a token.
    answers: Vec<Answer>,
}

impl Tape {
    fn keep(&mut self, what: &str, line: String, reply: Reply, may_carry: bool) -> Reply {
        self.lines.push(line);
        self.answers
            .push((what.to_owned(), reply.headers.clone(), reply.body.clone(), may_carry));
        reply
    }

    fn get(&mut self, server: &Server, what: &str, path: &str, cookie: &str, may_carry: bool) -> Reply {
        let reply = server.request(path, &[("Cookie", cookie)]);
        self.keep(what, format!("GET {path}"), reply, may_carry)
    }

    fn post(&mut self, server: &Server, what: &str, path: &str, body: &Value, cookie: &str, may_carry: bool) -> Reply {
        let extra: Vec<(&str, &str)> = if cookie.is_empty() { vec![] } else { vec![("Cookie", cookie)] };
        let reply = server.post(path, &body.to_string(), &extra);
        self.keep(what, format!("POST {path}"), reply, may_carry)
    }
}

fn holds(haystack: &[u8], needle: &str) -> bool {
    haystack.windows(needle.len()).any(|w| w == needle.as_bytes())
}

#[test]
fn no_link_token_reaches_a_log_an_address_or_an_answer_but_the_three_that_issue_or_show_one() {
    let cli = Cli::new();
    cli.run_with_input(&["account", "create", "anna", "--admin"], &format!("{ANNA}\n"))
        .ok();
    let (server, captured) = Server::start_captured(&cli, &[], &[("FOTELA_DEBUG_TUNING", OsStr::new(QUIET))]);
    let anna = server.login("anna", ANNA);
    let mut tape = Tape::default();

    let carl = {
        let body = json!({ "login": "carl", "name": "carl", "role": "member", "password": CARL });
        let made = tape.post(&server, "making carl", "/api/v1/accounts", &body, &anna, false);
        assert_eq!(made.status, 201);
        made.json()["account"]["account_id"].as_str().unwrap().to_owned()
    };

    let invitation = json!({
        "name": "Ben",
        "role": "member",
        "grants": [{ "library": "family", "level": "reader" }],
        "own_library": false,
    });
    let made = tape.post(
        &server,
        "making invitation A",
        "/api/v1/invitations",
        &invitation,
        &anna,
        true,
    );
    assert_eq!(made.status, 201);
    let said = made.json();
    let id_a = said["invitation"]["link_id"].as_str().unwrap().to_owned();
    let a = said["token"].as_str().unwrap().to_owned();
    let read = tape.get(
        &server,
        "reading invitation A back",
        &format!("/api/v1/invitations/{id_a}"),
        &anna,
        true,
    );
    assert_eq!(read.json()["token"], a.as_str());
    let listed = tape.get(&server, "listing invitations", "/api/v1/invitations", &anna, false);
    assert_eq!(listed.status, 200);

    let made = tape.post(
        &server,
        "making invitation B",
        "/api/v1/invitations",
        &invitation,
        &anna,
        true,
    );
    assert_eq!(made.status, 201);
    let said = made.json();
    let id_b = said["invitation"]["link_id"].as_str().unwrap().to_owned();
    let b = said["token"].as_str().unwrap().to_owned();
    let removed = tape.post(
        &server,
        "taking back B",
        &format!("/api/v1/invitations/{id_b}/remove"),
        &json!({}),
        &anna,
        false,
    );
    assert!(removed.status < 300, "{}", String::from_utf8_lossy(&removed.body));

    let made = tape.post(
        &server,
        "making reset link R",
        &format!("/api/v1/accounts/{carl}/reset"),
        &json!({ "current": ANNA }),
        &anna,
        true,
    );
    assert_eq!(made.status, 201);
    let r = made.json()["token"].as_str().unwrap().to_owned();

    let looked = tape.post(&server, "looking at A", "/api/join/look", &json!({ "token": a }), "", false);
    assert_eq!(looked.status, 200);
    let joining = json!({ "token": a, "login": "ben", "name": "Ben K", "password": BEN });
    let joined = tape.post(&server, "joining with A", "/api/join", &joining, "", false);
    assert!(joined.status < 300, "{}", String::from_utf8_lossy(&joined.body));
    let again = tape.post(&server, "joining with A again", "/api/join", &joining, "", false);
    assert_eq!(again.status, 404);
    let looked = tape.post(&server, "looking at R", "/api/reset/look", &json!({ "token": r }), "", false);
    assert!(looked.status < 300, "{}", String::from_utf8_lossy(&looked.body));
    let used = tape.post(
        &server,
        "using R",
        "/api/reset",
        &json!({ "token": r, "password": NEW }),
        "",
        false,
    );
    assert!(used.status < 300, "{}", String::from_utf8_lossy(&used.body));
    let taken = json!({ "token": b, "login": "bea", "name": "Bea", "password": BEN });
    assert_eq!(
        tape.post(&server, "joining with B", "/api/join", &taken, "", false).status,
        404
    );
    let malformed = json!({ "token": "fi1_not-a-token" });
    assert!(
        tape.post(&server, "a malformed token", "/api/join/look", &malformed, "", false)
            .status
            >= 400
    );

    drop(server);
    let printed = captured.finish();

    let commands: [(&str, &[&str]); 3] = [
        ("account list", &["account", "list", "--json"]),
        ("status", &["status", "--json"]),
        ("verify", &["verify", "--json"]),
    ];
    let outputs: Vec<(&str, String)> = commands
        .iter()
        .map(|(what, args)| {
            let run = cli.run(args);
            (*what, format!("{}\n{}", run.stdout, run.stderr))
        })
        .collect();

    let tokens: Vec<(&str, &String)> = vec![("A", &a), ("B", &b), ("R", &r)];
    let mut needles: Vec<(&str, String)> = vec![];
    for (name, token) in &tokens {
        needles.push((name, (*token).clone()));
        needles.push((name, token[4..].to_owned()));
    }
    for (name, needle) in &needles {
        assert!(!holds(&printed, needle), "token {name} is in what the server printed");
        for line in &tape.lines {
            assert!(!line.contains(needle.as_str()), "token {name} is in the request line {line}");
        }
        for (what, headers, body, may_carry) in &tape.answers {
            for (header, value) in headers {
                assert!(
                    !value.contains(needle.as_str()),
                    "token {name} is in the {header} header of {what}"
                );
            }
            assert!(*may_carry || !holds(body, needle), "token {name} is in the body of {what}");
        }
        for (what, output) in &outputs {
            assert!(
                !output.contains(needle.as_str()),
                "token {name} is in the output of `fotela {what} --json`"
            );
        }
        for rel in cli.files("") {
            if rel == "meta/system/links.json" {
                continue;
            }
            let bytes = std::fs::read(cli.data().join(&rel)).unwrap();
            assert!(!holds(&bytes, needle), "token {name} is in the file {rel}");
        }
        let links = std::fs::read(cli.data().join("meta/system/links.json")).unwrap();
        assert!(!holds(&links, needle), "token {name} is in meta/system/links.json");
    }
}

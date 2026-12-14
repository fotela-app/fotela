//! `POST /api/admin/folder-dialog`, asked of the real binary with a stand-in for the system's
//! dialog (`FOTELA_FOLDER_DIALOG`, a shell script): who may open it, what it answers, one at a
//! time. The system's own dialog needs a person at the screen; it is not run here.
#![cfg(unix)]

use crate::common;

use common::*;
use serde_json::{Value, json};
use std::ffi::OsStr;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const PASSWORD: &str = "correct horse";
const TUNED: &str = "durable=0,password_memory_kib=64,password_passes=1";
const ROUTE: &str = "/api/admin/folder-dialog";

/// A dialog that writes what it was given beside itself and acts by its prompt: "cancel"
/// cancels as osascript does, "slow" answers after a while, "broken" fails, anything else
/// chooses `/Volumes/Photo Drive/` (with the slash `POSIX path of` ends a folder with).
fn stand_in(dir: &Path) -> PathBuf {
    let script = dir.join("dialog.sh");
    std::fs::write(
        &script,
        "#!/bin/sh\n\
         printf '%s\\n' \"$@\" > \"$0.args\"\n\
         case \"$1\" in\n\
         cancel) echo '0:207: execution error: User canceled. (-128)' >&2; exit 1;;\n\
         broken) echo 'execution error: No user interaction allowed. (-1713)' >&2; exit 1;;\n\
         slow) sleep 2;;\n\
         esac\n\
         echo '/Volumes/Photo Drive/'\n",
    )
    .unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    script
}

fn start(cli: &Cli, dialog: &Path) -> Server {
    let env = [
        ("FOTELA_DEBUG_TUNING", OsStr::new(TUNED)),
        ("FOTELA_FOLDER_DIALOG", dialog.as_os_str()),
    ];
    Server::start_plain_args(cli, &[], &env).0
}

fn said(reply: &Reply) -> Value {
    reply.json()
}

fn args_of(dialog: &Path) -> Option<Vec<String>> {
    let text = std::fs::read_to_string(dialog.with_extension("sh.args")).ok()?;
    Some(text.lines().map(str::to_owned).collect())
}

#[test]
fn the_page_on_this_computer_gets_the_folder_chosen_or_null_when_cancelled() {
    let cli = Cli::new();
    let dialog = stand_in(cli.dir.path());
    let server = start(&cli, &dialog);
    let admin = server.setup("anna", "Anna", PASSWORD);
    let cookie = [("Cookie", admin.as_str())];

    let server_state = server.request("/api/admin/server", &cookie);
    assert_eq!(said(&server_state)["folder_dialog"], json!(true));

    let chosen = server.post(ROUTE, &json!({ "prompt": "Choose a watched folder" }).to_string(), &cookie);
    assert_eq!(chosen.status, 200, "{:?}", String::from_utf8_lossy(&chosen.body));
    assert_eq!(said(&chosen), json!({ "dir": "/Volumes/Photo Drive" }));
    assert_eq!(args_of(&dialog), Some(vec!["Choose a watched folder".to_owned()]));

    // A folder that is there is where the dialog starts; one that is not is left out.
    let here = cli.dir.path().to_str().unwrap();
    let body = json!({ "prompt": "Choose", "start": here }).to_string();
    assert_eq!(server.post(ROUTE, &body, &cookie).status, 200);
    assert_eq!(args_of(&dialog), Some(vec!["Choose".to_owned(), here.to_owned()]));
    let body = json!({ "prompt": "Choose", "start": "/no/such/folder" }).to_string();
    assert_eq!(server.post(ROUTE, &body, &cookie).status, 200);
    assert_eq!(args_of(&dialog), Some(vec!["Choose".to_owned()]));

    let cancelled = server.post(ROUTE, &json!({ "prompt": "cancel" }).to_string(), &cookie);
    assert_eq!((cancelled.status, said(&cancelled)), (200, json!({ "dir": null })));

    let broken = server.post(ROUTE, &json!({ "prompt": "broken" }).to_string(), &cookie);
    assert_eq!(broken.status, 500);
    assert!(
        said(&broken)["error"].as_str().unwrap().contains("(-1713)"),
        "{}",
        said(&broken)
    );

    // An administrator's device on this computer is answered as Anna's session is.
    let (token, _) = server.device_login("anna", PASSWORD, "Laptop");
    let bearer = format!("Bearer {token}");
    let body = json!({ "prompt": "Choose" }).to_string();
    let by_device = server.bare("POST", ROUTE, &[("Authorization", &bearer)], Some(&body));
    assert_eq!(
        (by_device.status, said(&by_device)),
        (200, json!({ "dir": "/Volumes/Photo Drive" }))
    );

    let bad = server.post(ROUTE, &json!({ "prompt": "Choose", "dir": "/" }).to_string(), &cookie);
    assert_eq!(bad.status, 400);
}

#[test]
fn a_proxy_a_page_by_another_name_a_member_and_a_made_up_token_cannot_open_the_dialog() {
    let cli = Cli::new();
    let dialog = stand_in(cli.dir.path());
    let server = start(&cli, &dialog);
    let admin = server.setup("anna", "Anna", PASSWORD);
    let body = json!({ "prompt": "Choose" }).to_string();
    let not_here = json!({ "error": "only the computer fotela runs on can do this", "code": "not_allowed" });

    // Through a proxy on this computer: the connection is loopback, the proxy says so.
    for proxy in ["X-Forwarded-For", "Forwarded", "X-Real-IP"] {
        let headers = [("Cookie", admin.as_str()), (proxy, "192.168.1.20")];
        let reply = server.post(ROUTE, &body, &headers);
        assert_eq!((reply.status, said(&reply)), (403, not_here.clone()), "{proxy}");
        let state = server.request("/api/admin/server", &headers);
        assert_eq!(said(&state)["folder_dialog"], json!(false), "{proxy}");
    }
    // A page reached by a name of the network, through a tunnel that connects from loopback.
    let named = [("Cookie", admin.as_str()), ("Origin", "https://photos.example.org")];
    assert_eq!(server.post(ROUTE, &body, &named).status, 403);
    // An administrator's device through a proxy, and a token no one was given.
    let (token, _) = server.device_login("anna", PASSWORD, "Laptop");
    let bearer = format!("Bearer {token}");
    let proxied = [("Authorization", bearer.as_str()), ("X-Forwarded-For", "192.168.1.20")];
    let reply = server.bare("POST", ROUTE, &proxied, Some(&body));
    assert_eq!((reply.status, said(&reply)), (403, not_here.clone()));
    let made_up = format!("Bearer fd1_{}", "a".repeat(64));
    assert_eq!(
        server.bare("POST", ROUTE, &[("Authorization", &made_up)], Some(&body)).status,
        401
    );
    // A member.
    let member = json!({ "login": "ben", "name": "Ben", "password": PASSWORD, "role": "member" }).to_string();
    let made = server.post("/api/v1/accounts", &member, &[("Cookie", admin.as_str())]);
    assert_eq!(made.status, 201, "{}", said(&made));
    let ben = server.login("ben", PASSWORD);
    assert_eq!(server.post(ROUTE, &body, &[("Cookie", ben.as_str())]).status, 403);
    // No one logged in.
    assert_eq!(server.post(ROUTE, &body, &[]).status, 401);
    assert_eq!(args_of(&dialog), None, "the dialog was never opened");
}

#[test]
fn a_second_dialog_waits_for_the_first_to_close() {
    let cli = Cli::new();
    let dialog = stand_in(cli.dir.path());
    let server = std::sync::Arc::new(start(&cli, &dialog));
    let admin = server.setup("anna", "Anna", PASSWORD);
    let body = json!({ "prompt": "slow" }).to_string();
    let first = {
        let (server, admin, body) = (server.clone(), admin.clone(), body.clone());
        std::thread::spawn(move || server.post(ROUTE, &body, &[("Cookie", admin.as_str())]))
    };
    let end = Instant::now() + Duration::from_secs(60);
    while args_of(&dialog).is_none() {
        assert!(Instant::now() < end, "the first dialog never opened");
        std::thread::sleep(Duration::from_millis(25));
    }
    let second = server.post(
        ROUTE,
        &json!({ "prompt": "Choose" }).to_string(),
        &[("Cookie", admin.as_str())],
    );
    assert_eq!(
        (second.status, said(&second)),
        (409, json!({ "error": "a folder dialog is open already", "code": "conflict" }))
    );
    let first = first.join().unwrap();
    assert_eq!((first.status, said(&first)), (200, json!({ "dir": "/Volumes/Photo Drive" })));
    let third = server.post(
        ROUTE,
        &json!({ "prompt": "Choose" }).to_string(),
        &[("Cookie", admin.as_str())],
    );
    assert_eq!(third.status, 200);
}

//! An encrypted data directory from outside: the passphrase comes on standard input, for every
//! command and for `serve`, and is nowhere else.
#![cfg(not(windows))]

use crate::common::{Cli, PASSPHRASE, Run, Server};
use fotela_media::testkit::{JpegSpec, photo_jpeg};
use serde_json::{Value, json};
use std::path::PathBuf;

const PASSWORD: &str = "a good password";

/// Commands on a data directory of the test's own, with all of standard input given.
struct Bare(tempfile::TempDir);

impl Bare {
    fn new() -> Self {
        Self(tempfile::tempdir().unwrap())
    }

    fn data(&self) -> PathBuf {
        self.0.path().join("data")
    }

    fn run(&self, args: &[&str], input: &str) -> Run {
        let typed = self.0.path().join("typed");
        std::fs::write(&typed, input).unwrap();
        let out = std::process::Command::new(env!("CARGO_BIN_EXE_fotela"))
            .args(args)
            .env("FOTELA_DATA", self.data())
            .env("FOTELA_DEBUG_TUNING", "durable=0,password_memory_kib=64,password_passes=1")
            .stdin(std::fs::File::open(typed).unwrap())
            .output()
            .unwrap();
        Run {
            code: out.status.code().unwrap_or(-1),
            stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
        }
    }

    fn init(&self, input: &str) -> Run {
        self.run(&["init", self.data().to_str().unwrap(), "--encrypted", "--json"], input)
    }
}

fn text(v: &Value) -> String {
    v.as_str().unwrap().to_owned()
}

#[test]
fn a_program_makes_one_and_is_told_the_recovery_code_once() {
    let bare = Bare::new();
    let made = bare.init(&format!("{PASSPHRASE}\n")).ok().json();
    assert_eq!(made["mode"], "encrypted");
    assert!(made.get("passphrase").is_none(), "the one given is not repeated");
    let code = text(&made["recovery_code"]);
    let status = bare.run(&["status"], &format!("{PASSPHRASE}\n")).ok();
    assert!(status.stderr.contains("draft"), "each start says so: {}", status.stderr);
    for (name, bytes) in files(&bare.data()) {
        for secret in [PASSPHRASE, &code] {
            assert!(
                !bytes.windows(secret.len()).any(|w| w == secret.as_bytes()),
                "{secret} in {name}"
            );
        }
    }
}

fn files(dir: &std::path::Path) -> Vec<(String, Vec<u8>)> {
    let all = crate::common::list(dir).into_iter();
    all.map(|name| (name.clone(), std::fs::read(dir.join(name)).unwrap()))
        .collect()
}

#[test]
fn without_a_passphrase_one_is_made_that_opens_it() {
    let bare = Bare::new();
    let made = bare.init("").ok().json();
    let passphrase = text(&made["passphrase"]);
    assert_ne!(passphrase, text(&made["recovery_code"]));
    bare.run(&["status"], &passphrase).ok();
}

#[test]
fn a_weak_passphrase_makes_nothing() {
    let bare = Bare::new();
    for weak in ["password1\n", "seven brown \u{e9}migr\u{e9}s dance\n"] {
        let refused = bare.init(weak);
        assert_eq!(refused.code, 2, "{}", refused.stderr);
        assert!(
            !refused.stderr.contains(weak.trim()),
            "it is not repeated: {}",
            refused.stderr
        );
        assert!(!bare.data().exists());
    }
}

#[test]
fn a_wrong_passphrase_or_none_ends_every_command_with_2_and_serve_before_it_listens() {
    let bare = Bare::new();
    bare.init(&format!("{PASSPHRASE}\n")).ok();
    for command in [
        &["status"][..],
        &["verify"],
        &["library", "create", "family"],
        &["serve", "--port", "0", "--json"],
    ] {
        for input in ["", "\n", "seven brown owls dance\n"] {
            let refused = bare.run(command, input);
            assert_eq!(refused.code, 2, "{command:?}: {}", refused.stderr);
            assert!(refused.stderr.contains("passphrase"), "{command:?}: {}", refused.stderr);
            assert_eq!(refused.stdout, "", "{command:?} announced something");
        }
    }
}

#[test]
fn a_password_comes_on_the_line_after_the_passphrase() {
    let bare = Bare::new();
    bare.init(&format!("{PASSPHRASE}\n")).ok();
    let create = ["account", "create", "anna", "--admin"];
    bare.run(&create, &format!("{PASSPHRASE}\r\na good password\r\n")).ok();
    let missing = bare.run(&["account", "password", "anna"], &format!("{PASSPHRASE}\n"));
    assert_eq!(missing.code, 2);
    assert!(missing.stderr.contains("no password"), "{}", missing.stderr);
    bare.run(&["account", "password", "anna"], &format!("{PASSPHRASE}\nanother password\n"))
        .ok();
}

#[test]
fn the_passphrase_is_changed_and_reset_with_the_recovery_code() {
    let bare = Bare::new();
    let made = bare.init(&format!("{PASSPHRASE}\n")).ok().json();
    bare.run(&["passphrase", "change"], &format!("{PASSPHRASE}\neleven quiet herons\n"))
        .ok();
    assert_eq!(bare.run(&["status"], PASSPHRASE).code, 2);
    bare.run(&["status"], "eleven quiet herons").ok();
    // A weak one changes nothing, a wrong one neither.
    assert_eq!(bare.run(&["passphrase", "change"], "eleven quiet herons\nshort\n").code, 2);
    assert_eq!(
        bare.run(&["passphrase", "change"], "eleven loud herons\nnine herons and one\n")
            .code,
        2
    );
    let reset = bare.run(
        &["passphrase", "reset", "--recovery-code", "--json"],
        &text(&made["recovery_code"]),
    );
    let passphrase = text(&reset.ok().json()["passphrase"]);
    bare.run(&["status"], &passphrase).ok();
    assert_eq!(bare.run(&["status"], "eleven quiet herons").code, 2);
}

#[test]
fn an_encrypted_library_is_served_and_what_would_lie_in_the_clear_is_refused() {
    let cli = Cli::with(true);
    let spec = JpegSpec {
        date_time_original: Some("2021:03:02 10:00:00"),
        ..Default::default()
    };
    cli.write("turned.jpg", &photo_jpeg(&spec, 320, 200));
    cli.import().ok();
    let server = Server::start(&cli);
    let cookie = server.setup("anna", "Anna", PASSWORD);
    let cookie = [("Cookie", cookie.as_str())];
    let timeline = server.request("/api/v1/libraries/family/timeline", &cookie).json();
    let mut items = timeline["items"].as_array().unwrap().iter();
    let turned = items.find(|i| i["name"] == "turned.jpg").unwrap();
    let address = format!("/t/{}/256?v={}", text(&turned["id"]), text(&turned["version"]));
    // Made, and then read back from where it is kept.
    let thumb = server.request(&address, &cookie);
    assert_eq!((thumb.status, thumb.header("content-type")), (200, Some("image/jpeg")));
    assert_eq!(server.request(&address, &cookie).body, thumb.body);
    let folder = cli.src();
    for (path, body) in [
        (
            "/api/admin/watch",
            json!({"dir": folder, "library": "family", "delete_after_import": false, "password": PASSWORD}),
        ),
        (
            "/api/admin/libraries",
            json!({"slug": "films", "external_root": folder, "password": PASSWORD}),
        ),
    ] {
        let refused = server.post(path, &body.to_string(), &cookie);
        let said = String::from_utf8_lossy(&refused.body).into_owned();
        assert_eq!(refused.status, 400, "{path}: {said}");
        assert!(said.contains("encrypted"), "{path}: {said}");
    }
    // The writer is still there.
    let made = server.post("/api/admin/libraries", r#"{"slug": "trips"}"#, &cookie);
    assert_eq!(made.status, 201, "{}", String::from_utf8_lossy(&made.body));
}

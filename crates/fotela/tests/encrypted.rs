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

/// In every name and text the server is told.
const WORD: &str = "zanzibar";

/// A server that has imported, been uploaded to, searched and asked for what is not there, and has
/// failed at each, on a library named, filled and owned with [`WORD`]; everything it printed.
fn told_and_failed(encrypted: bool) -> String {
    let cli = Cli::with(encrypted);
    let slug = format!("{WORD}-trip");
    cli.run(&["library", "create", &slug, "--name", WORD]).ok();
    cli.write(&format!("{WORD}/{WORD}.jpg"), &photo_jpeg(&Default::default(), 320, 200));
    // Interrupted, so that the start has something to say about the library.
    cli.crash(
        "import.sidecars",
        &["import", cli.src().to_str().unwrap(), "--library", &slug],
    );
    let env = [(
        "FOTELA_DEBUG_TUNING",
        std::ffi::OsStr::new(
            "durable=0,password_memory_kib=64,password_passes=1,trash_empty_first_ms=0,trash_empty_every_ms=100,trash_retention_s=0",
        ),
    )];
    let (server, said) = Server::start_captured(&cli, &["--empty-trash"], &env);
    let cookie = server.setup(WORD, WORD, PASSWORD);
    let cookie = [("Cookie", cookie.as_str())];
    let base = format!("/api/v1/libraries/{slug}");
    let timeline = server.request(&format!("{base}/timeline?undated=1"), &cookie).json();
    let photo = text(&timeline["items"][0]["id"]);
    let op = |n: u32, op: &str, args: Value| {
        let body = json!({"op": op, "args": args, "op_id": format!("01JDXM{n:020}")}).to_string();
        let done = server.post(&format!("{base}/ops"), &body, &cookie);
        assert_eq!(done.status, 200, "{op}: {}", String::from_utf8_lossy(&done.body));
    };
    op(1, "tag.add", json!({"assets": [photo], "tag": WORD}));
    server.request(&format!("{base}/search?q={WORD}"), &cookie);
    server.request(&format!("/{WORD}?{WORD}"), &cookie);
    server.post("/api/v1/session", &json!({"login": WORD, "password": WORD}).to_string(), &[]);
    let send = |name: &str, bytes: &[u8]| {
        let headers = [cookie[0], ("Content-Type", "application/octet-stream"), ("Fotela-Name", name)];
        server.post_bytes(&format!("{base}/uploads"), bytes, &headers).status
    };
    assert_eq!(send(&format!("{WORD}.txt"), WORD.as_bytes()) / 100, 4);
    let spec = JpegSpec {
        payload: b"another",
        ..Default::default()
    };
    assert_eq!(send(&format!("{WORD}.jpg"), &photo_jpeg(&spec, 32, 32)) / 100, 2);
    op(2, "asset.trash", json!({"assets": [photo]}));
    let began = std::time::Instant::now();
    while !said.has_said("purged 1") {
        assert!(began.elapsed().as_secs() < 30, "the trash was not emptied");
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    // What it cannot read any more.
    for (name, _) in files(&cli.data().join("meta")) {
        if name.ends_with("accounts.json") || name.contains("/assets/") {
            std::fs::write(cli.data().join("meta").join(name), WORD).unwrap();
        }
    }
    server.post("/api/admin/verify", &json!({"full": true}).to_string(), &cookie);
    std::thread::sleep(std::time::Duration::from_millis(500));
    drop(server);
    String::from_utf8_lossy(&said.finish()).into_owned()
}

#[test]
fn the_log_names_no_library_file_person_or_search() {
    // A plaintext one does, so that finding nothing below means something.
    let plain = told_and_failed(false);
    for line in ["interrupted", "upload ", "trash "] {
        let named = plain.lines().any(|l| l.contains(line) && l.contains(WORD));
        assert!(named, "no line with {line:?} names the library:\n{plain}");
    }
    let sealed = told_and_failed(true);
    assert!(sealed.contains("purged 1") && sealed.contains("interrupted"), "{sealed}");
    assert!(!sealed.to_lowercase().contains(WORD), "{sealed}");
    assert!(!sealed.contains(PASSPHRASE), "{sealed}");
}

/// A stand-in for the video decoder in `dir`: it passes fotela's check, and writes down what it was
/// given to read and what lay in the temporary folder meanwhile.
#[cfg(target_os = "linux")]
fn watching_decoder(dir: &std::path::Path) {
    use fotela_media::video::{KNOWN_CLIP_QUARTERS, KNOWN_CLIP_SIZE};
    use std::os::unix::fs::PermissionsExt;
    let (width, height) = KNOWN_CLIP_SIZE;
    let mut frame = format!("P6\n{width} {height}\n255\n").into_bytes();
    for (y, x) in (0..height).flat_map(|y| (0..width).map(move |x| (y, x))) {
        let quarter = usize::from(y >= height / 2) * 2 + usize::from(x >= width / 2);
        frame.extend(KNOWN_CLIP_QUARTERS[quarter].1);
    }
    std::fs::create_dir(dir).unwrap();
    std::fs::write(dir.join("frame.ppm"), frame).unwrap();
    let script = "#!/bin/sh\nhere=$(dirname \"$0\")\necho \"$@\" >> \"$here/asked\"\nls -A \"$TMPDIR\" >> \"$here/on-disk\"\nfor last; do :; done\ncat \"$here/frame.ppm\" > \"${last#file:}\"\n";
    std::fs::write(dir.join("ffmpeg"), script).unwrap();
    std::fs::set_permissions(dir.join("ffmpeg"), std::fs::Permissions::from_mode(0o755)).unwrap();
}

#[cfg(target_os = "linux")]
#[test]
fn a_video_is_decoded_in_a_folder_that_is_kept_in_memory() {
    for encrypted in [false, true] {
        let cli = Cli::with(encrypted);
        let (decoder, temporary) = (cli.dir.path().join("decoder"), cli.dir.path().join("temporary"));
        watching_decoder(&decoder);
        std::fs::create_dir(&temporary).unwrap();
        cli.import().ok();
        let env = [("FOTELA_VIDEO_DIR", decoder.as_os_str()), ("TMPDIR", temporary.as_os_str())];
        let (server, _) = Server::start_plain(&cli, &env);
        let cookie = server.setup("anna", "Anna", PASSWORD);
        let cookie = [("Cookie", cookie.as_str())];
        let timeline = server.request("/api/v1/libraries/family/timeline?undated=1", &cookie).json();
        let dated = server.request("/api/v1/libraries/family/timeline", &cookie).json();
        let all = [&timeline, &dated].map(|t| t["items"].as_array().unwrap().clone()).concat();
        for item in all {
            server.request(&format!("/t/{}/256?v={}", text(&item["id"]), text(&item["version"])), &cookie);
        }
        let asked = std::fs::read_to_string(decoder.join("asked")).unwrap();
        let on_disk = std::fs::read_to_string(decoder.join("on-disk")).unwrap();
        let in_memory = asked.lines().all(|l| l.contains("/dev/shm/fotela-video-"));
        // A plaintext library's are in the temporary folder: the stand-in sees them there.
        assert_eq!(
            (in_memory, on_disk.trim().is_empty()),
            (encrypted, encrypted),
            "{asked}{on_disk}"
        );
    }
}

#[cfg(target_os = "linux")]
#[test]
fn an_encrypted_library_does_not_open_when_its_photos_would_be_decoded_on_a_disk() {
    let cli = Cli::with(true);
    let disk = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    for folder in [disk.path(), &disk.path().join("none")] {
        let refused = cli.run_with(&["status"], &[("FOTELA_MEMORY_DIR", folder.as_os_str())]);
        assert_eq!(refused.code, 2, "{}", refused.stderr);
        assert!(refused.stderr.contains("FOTELA_MEMORY_DIR"), "{}", refused.stderr);
    }
    cli.run_with(&["status"], &[("FOTELA_MEMORY_DIR", "/dev/shm".as_ref())]).ok();
}

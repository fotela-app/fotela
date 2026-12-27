//! An encrypted data directory from outside: the passphrase comes on standard input, for every
//! command and for `serve`, and is nowhere else.
#![cfg(not(windows))]

use crate::common::{Captured, Cli, PASSPHRASE, Run, Server};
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
            .env(
                "FOTELA_DEBUG_TUNING",
                "durable=0,password_memory_kib=64,password_passes=1,keyring_costs_nothing=1",
            )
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
        for (what, secret) in [("the passphrase", PASSPHRASE), ("the recovery code", &code)] {
            assert!(
                !bytes.windows(secret.len()).any(|w| w == secret.as_bytes()),
                "{what} is in {name}"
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
fn without_a_passphrase_nothing_is_made() {
    let bare = Bare::new();
    for none in ["", "\n", "\r\n", "                    \n"] {
        let refused = bare.init(none);
        assert_eq!((refused.code, refused.stdout.as_str()), (2, ""), "{}", refused.stderr);
        assert!(refused.stderr.contains("no new passphrase was given"), "{}", refused.stderr);
        assert!(!bare.data().exists());
    }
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
    // None or a weak one changes nothing, a wrong one neither.
    for new in ["", "\n", "short\n"] {
        let typed = format!("eleven quiet herons\n{new}");
        assert_eq!(bare.run(&["passphrase", "change"], &typed).code, 2, "{new:?}");
    }
    assert_eq!(
        bare.run(&["passphrase", "change"], "eleven loud herons\nnine herons and one\n")
            .code,
        2
    );
    let reset = |new: &str| {
        let typed = format!("{}\n{new}", text(&made["recovery_code"]));
        bare.run(&["passphrase", "reset", "--recovery-code", "--json"], &typed)
    };
    assert_eq!(reset("").code, 2);
    bare.run(&["status"], "eleven quiet herons").ok();
    let answer = reset("twelve calm bitterns\n").ok().json();
    assert_eq!(answer, serde_json::json!({ "changed": true }), "the new one is not repeated");
    bare.run(&["status"], "twelve calm bitterns").ok();
    assert_eq!(bare.run(&["status"], "eleven quiet herons").code, 2);
}

#[test]
fn an_encrypted_library_is_served() {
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
    let body = json!({"slug": "films", "external_root": cli.src(), "password": PASSWORD}).to_string();
    assert_eq!(server.post("/api/admin/libraries", &body, &cookie).status, 201);
    let before = files(&cli.src());
    let headers = [
        cookie[0],
        ("Content-Type", "application/octet-stream"),
        ("Fotela-Name", "sent.jpg"),
    ];
    let refused = server.post_bytes("/api/v1/libraries/films/uploads", &photo_jpeg(&spec, 32, 32), &headers);
    assert_eq!(refused.status / 100, 4, "{}", String::from_utf8_lossy(&refused.body));
    assert!(files(&cli.src()) == before, "an upload wrote into the folder");
    // The writer is still there.
    let made = server.post("/api/admin/libraries", r#"{"slug": "trips"}"#, &cookie);
    assert_eq!(made.status, 201, "{}", String::from_utf8_lossy(&made.body));
}

/// In every name and text the server is told.
const WORD: &str = "zanzibar";

fn until_said(said: &Captured, what: &str) {
    let began = std::time::Instant::now();
    while !said.has_said(what) {
        assert!(began.elapsed().as_secs() < 30, "never said: {what}; only:\n{}", said.errors());
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}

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
            "durable=0,password_memory_kib=64,password_passes=1,watch_settle_ms=100,watch_scan_every_ms=200,trash_empty_first_ms=0,trash_empty_every_ms=100,trash_retention_s=0",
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
    // A watched folder with a photo that cannot be read, and one that is gone.
    let watched = cli.dir.path().join(format!("{WORD}-phone"));
    let gone = cli.dir.path().join(format!("{WORD}-tablet"));
    for folder in [&watched, &gone] {
        std::fs::create_dir(folder).unwrap();
        let body = json!({"dir": folder, "library": slug, "delete_after_import": true, "password": PASSWORD});
        let added = server.post("/api/admin/watch", &body.to_string(), &cookie);
        assert_eq!(added.status, 201, "{}", String::from_utf8_lossy(&added.body));
    }
    std::fs::remove_dir(&gone).unwrap();
    let closed = watched.join(format!("{WORD}.jpg"));
    std::fs::write(&closed, WORD).unwrap();
    std::fs::set_permissions(&closed, std::os::unix::fs::PermissionsExt::from_mode(0o000)).unwrap();
    std::fs::write(watched.join(format!("{WORD}.txt")), WORD).unwrap();
    let began = std::time::Instant::now();
    loop {
        let now = server.request("/api/watch", &cookie).json().to_string();
        if now.contains(&format!("{WORD}.txt")) && now.contains("cannot be read") {
            break;
        }
        assert!(began.elapsed().as_secs() < 60, "the page does not say what went wrong: {now}");
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    // An external library with a file that cannot be read, another that no longer can, and then
    // without its folder.
    let films = cli.dir.path().join(format!("{WORD}-films"));
    let (seen, shut) = (films.join(format!("{WORD}.jpg")), films.join(format!("{WORD}-shut.jpg")));
    let mode = |file: &PathBuf, mode| {
        std::fs::set_permissions(file, std::os::unix::fs::PermissionsExt::from_mode(mode)).unwrap();
    };
    std::fs::create_dir(&films).unwrap();
    std::fs::write(&seen, photo_jpeg(&JpegSpec::default(), 48, 48)).unwrap();
    std::fs::write(&shut, WORD).unwrap();
    mode(&shut, 0o000);
    let named = format!("{WORD}-films");
    let body = json!({"slug": named, "external_root": films, "password": PASSWORD}).to_string();
    assert_eq!(server.post("/api/admin/libraries", &body, &cookie).status, 201);
    let began = std::time::Instant::now();
    let scan = |ends: &str| {
        // Emptying the trash holds the desk now and then.
        while server
            .post(&format!("/api/admin/libraries/{named}/scan"), r#"{"full": false}"#, &cookie)
            .status
            != 202
        {
            assert!(began.elapsed().as_secs() < 60, "no scan begins");
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        loop {
            let jobs = server.request("/api/admin/jobs", &cookie).json().to_string();
            if jobs.contains(ends) {
                break;
            }
            assert!(began.elapsed().as_secs() < 60, "the page does not say {ends:?}: {jobs}");
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    };
    scan(&format!("{WORD}-shut.jpg"));
    let theirs = server.request(&format!("/api/v1/libraries/{named}/timeline?undated=1"), &cookie);
    let theirs = text(&theirs.json()["items"][0]["id"]);
    mode(&seen, 0o000);
    for path in [
        format!("/o/{theirs}"),
        format!("/t/{theirs}/256"),
        format!("/t/{theirs}/1440"),
    ] {
        assert_eq!(server.request(&path, &cookie).status, 500, "{path}");
    }
    std::fs::remove_dir_all(&films).unwrap();
    scan("offline");
    op(2, "asset.trash", json!({"assets": [photo]}));
    until_said(&said, "purged 1");
    let timeline = server.request(&format!("{base}/timeline?undated=1"), &cookie).json();
    let photo = text(&timeline["items"][0]["id"]);
    let album = "01HZZZZZZZZZZZZZZZZZZZZZZZ";
    op(3, "album.create", json!({"album_id": album, "title": WORD}));
    op(4, "album.add", json!({"album_id": album, "assets": [photo]}));
    let invited = || {
        let body = json!({"name": WORD, "role": "member", "own_library": true, "grants": []}).to_string();
        text(&server.post("/api/v1/invitations", &body, &cookie).json()["token"])
    };
    let join = |server: &Server, token: &str, login: &str| {
        let body = json!({"token": token, "login": login, "name": WORD, "password": PASSWORD}).to_string();
        server.post("/api/join", &body, &[]).status
    };
    assert_eq!(join(&server, &invited(), &format!("{WORD}-ben")), 201);
    let late = invited();
    drop(server);
    // Another one, that does not go on emptying the trash: that would stop the writer first.
    let (server, broken) = Server::start_captured(&cli, &[], &env);
    let cookie = server.login(WORD, PASSWORD);
    let cookie = [("Cookie", cookie.as_str())];
    // From here on nothing it reads or writes is as it left it.
    for top in ["meta", "originals"] {
        for (name, _) in files(&cli.data().join(top)) {
            std::fs::write(cli.data().join(top).join(name), WORD).unwrap();
        }
    }
    std::fs::write(cli.data().join("watch.json"), WORD).unwrap();
    let body = json!({"dir": watched, "delete_after_import": false, "password": PASSWORD}).to_string();
    assert_eq!(server.post("/api/admin/watch/change", &body, &cookie).status, 500);
    until_said(&broken, "error: ");
    server.request(&format!("/o/{photo}"), &cookie);
    server.request(&format!("/t/{photo}/1440"), &cookie);
    // Broken off, perhaps before its first byte.
    let ask = format!(
        "GET /api/v1/albums/{album}/archive HTTP/1.1\r\nHost: {}\r\nConnection: close\r\nCookie: {}\r\n\r\n",
        server.addr, cookie[0].1
    );
    let mut stream = std::net::TcpStream::connect(&server.addr).unwrap();
    std::io::Write::write_all(&mut stream, ask.as_bytes()).unwrap();
    let _ = std::io::Read::read_to_end(&mut stream, &mut Vec::new());
    assert_eq!(join(&server, &late, &format!("{WORD}-carl")), 500);
    until_said(&broken, "error: joining");
    server.post("/api/admin/verify", &json!({"full": true}).to_string(), &cookie);
    until_said(&broken, "error: verify");
    drop(server);
    let all = [said.finish(), broken.finish()].concat();
    String::from_utf8_lossy(&all).into_owned()
}

#[test]
fn the_log_names_no_library_file_person_or_search() {
    // A plaintext one does, so that finding nothing below means something.
    let plain = told_and_failed(false);
    for line in ["interrupted", "upload ", "trash ", "error: scan", ".jpg: "] {
        let named = plain.lines().any(|l| l.contains(line) && l.contains(WORD));
        assert!(named, "no line with {line:?} names the library:\n{plain}");
    }
    let sealed = told_and_failed(true);
    assert!(sealed.contains("purged 1") && sealed.contains("interrupted"), "{sealed}");
    assert!(!sealed.to_lowercase().contains(WORD), "{sealed}");
    assert!(!sealed.contains(PASSPHRASE), "{sealed}");
    assert!(sealed.contains("error: taking an album whole"), "{sealed}");
    assert!(sealed.contains("error: a file of external library"), "{sealed}");
    assert!(sealed.contains("error: scan"), "{sealed}");
    assert!(sealed.contains("error: the watched folders could not be changed"), "{sealed}");
    assert_eq!(
        sealed.contains("on macOS a photo or video is written"),
        cfg!(target_os = "macos"),
        "{sealed}"
    );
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
        // One with an index, so that parts of it are written.
        cli.write("clip.mov", fotela_media::video::KNOWN_CLIP);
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
        // fotela's own check has another name.
        assert_eq!(asked.contains("/in.video"), encrypted, "{asked}");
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

/// Core dumps, and another program of the same user reading its memory.
#[cfg(target_os = "linux")]
#[test]
fn a_server_that_holds_the_keys_leaves_its_memory_to_nobody() {
    use std::os::unix::fs::MetadataExt;
    for encrypted in [false, true] {
        let cli = Cli::with(encrypted);
        let (server, _) = Server::start_plain(&cli, &[]);
        let process = std::path::PathBuf::from(format!("/proc/{}", server.child.id()));
        let limits = std::fs::read_to_string(process.join("limits")).unwrap();
        let core = limits.lines().find(|l| l.starts_with("Max core file size")).unwrap();
        let none = core.split_whitespace().skip(4).take(2).all(|n| n == "0");
        assert!(none || !encrypted, "{core}");
        // The kernel gives what belongs to such a process to root; run by root there is no telling.
        let mine = std::fs::metadata(cli.data()).unwrap().uid();
        let its = std::fs::metadata(process.join("environ")).unwrap().uid();
        assert_eq!(its, if encrypted { 0 } else { mine });
    }
}

/// The folder with restic; without one the tests of the backup say so.
fn restic() -> Option<PathBuf> {
    let dir = std::env::var_os("FOTELA_BACKUP_TOOL_DIR").map(PathBuf::from);
    let works = |d: &PathBuf| {
        let asked = std::process::Command::new(d.join("restic")).arg("version").output();
        asked.is_ok_and(|o| o.status.success())
    };
    let found = dir.filter(works);
    if found.is_none() {
        eprintln!("no restic found: NOT TESTED");
        assert_ne!(
            std::env::var("FOTELA_TEST_BACKUP").as_deref(),
            Ok("works"),
            "no restic was found"
        );
    }
    found
}

#[test]
fn a_backup_is_set_made_and_restored_with_what_is_typed_in_the_documented_order() {
    if restic().is_none() {
        return;
    }
    let bare = Bare::new();
    bare.init(&format!("{PASSPHRASE}\n")).ok();
    let at = |name: &str| bare.0.path().join(name);
    std::fs::create_dir(at("src")).unwrap();
    std::fs::write(at("src/1.jpg"), photo_jpeg(&Default::default(), 320, 200)).unwrap();
    bare.run(&["library", "create", "family"], &format!("{PASSPHRASE}\n")).ok();
    let src = at("src");
    let import = ["import", src.to_str().unwrap(), "--library", "family"];
    bare.run(&import, &format!("{PASSPHRASE}\n")).ok();
    std::fs::create_dir(at("repo")).unwrap();
    let (repo, copy) = (at("repo"), at("copy"));
    let (repo, copy) = (repo.to_str().unwrap(), copy.to_str().unwrap());
    // The passphrase, then the backup's password, in every command that opens the library.
    let set = ["backup", "set", repo, "--password-stdin"];
    bare.run(&set, &format!("{PASSPHRASE}\n{PASSWORD}\n")).ok();
    bare.run(&["backup", "push"], &format!("{PASSPHRASE}\n")).ok();
    // A restore has the backup's password to open the backup, before it can ask for the passphrase.
    let restore = ["backup", "restore", "--from", repo, copy, "--password-stdin"];
    let swapped = bare.run(&restore, &format!("{PASSPHRASE}\n{PASSWORD}\n"));
    assert_eq!(swapped.code, 2, "{}{}", swapped.stdout, swapped.stderr);
    let wrong = bare.run(&restore, &format!("{PASSWORD}\nseven brown owls dance\n"));
    assert_eq!(wrong.code, 2, "{}{}", wrong.stdout, wrong.stderr);
    let without = bare.run(&restore, &format!("{PASSWORD}\n"));
    assert_eq!(without.code, 2, "{}{}", without.stdout, without.stderr);
    assert!(!at("copy").exists(), "nothing is made without the passphrase");
    for said in [&swapped, &wrong, &without] {
        assert!(
            !said.stderr.contains(PASSPHRASE) && !said.stderr.contains(PASSWORD),
            "{}",
            said.stderr
        );
    }
    bare.run(&restore, &format!("{PASSWORD}\n{PASSPHRASE}\n")).ok();
    bare.run(&["--data", copy, "verify", "--full"], &format!("{PASSPHRASE}\n"))
        .ok();
}

#[test]
fn a_backup_is_restored_with_the_recovery_code() {
    if restic().is_none() {
        return;
    }
    let bare = Bare::new();
    let at = |name: &str| bare.0.path().join(name);
    let code = text(&bare.init(&format!("{PASSPHRASE}\n")).ok().json()["recovery_code"]);
    std::fs::create_dir(at("repo")).unwrap();
    let (repo, copy) = (at("repo"), at("copy"));
    let (repo, copy) = (repo.to_str().unwrap(), copy.to_str().unwrap());
    bare.run(&["library", "create", "family"], &format!("{PASSPHRASE}\n")).ok();
    bare.run(&["backup", "set", repo], &format!("{PASSPHRASE}\n")).ok();
    bare.run(&["backup", "push"], &format!("{PASSPHRASE}\n")).ok();
    let restore = ["backup", "restore", "--from", repo, copy, "--recovery-code"];
    let wrong = bare.run(&restore, &format!("{PASSPHRASE}\n"));
    assert_eq!(wrong.code, 2, "{}{}", wrong.stdout, wrong.stderr);
    assert!(!at("copy").exists());
    let done = bare.run(&restore, &format!("{code}\n")).ok();
    assert!(!done.stdout.contains(&code) && !done.stderr.contains(&code));
    bare.run(&["--data", copy, "status"], &format!("{PASSPHRASE}\n")).ok();
}

/// Everything a server printed whose backup folder, named with [`WORD`], was taken away.
fn failed_backup(encrypted: bool) -> String {
    let cli = Cli::with(encrypted);
    cli.import().ok();
    let repo = cli.dir.path().join(WORD);
    std::fs::create_dir(&repo).unwrap();
    cli.run(&["backup", "set", repo.to_str().unwrap()]).ok();
    let (server, said) = Server::start_captured(&cli, &[], &[]);
    let cookie = server.setup("anna", "Anna", PASSWORD);
    let cookie = [("Cookie", cookie.as_str())];
    std::fs::remove_dir_all(&repo).unwrap();
    assert_eq!(server.post("/api/backup/start", "{}", &cookie).status, 202);
    until_said(&said, "error: ");
    // The page still says which folder it is about.
    let began = std::time::Instant::now();
    loop {
        let now = server.request("/api/backup", &cookie).json();
        if now["failed"]["message"].as_str().is_some_and(|why| why.contains(WORD)) {
            break;
        }
        assert!(began.elapsed().as_secs() < 30, "the page does not name the folder: {now}");
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    drop(server);
    String::from_utf8_lossy(&said.finish()).into_owned()
}

#[test]
fn a_backup_that_fails_names_its_folder_on_the_page_and_not_in_the_log() {
    if restic().is_none() {
        return;
    }
    let plain = failed_backup(false);
    assert!(plain.contains(WORD), "{plain}");
    let sealed = failed_backup(true);
    assert!(sealed.contains("error: the backup failed"), "{sealed}");
    assert!(!sealed.contains(WORD), "{sealed}");
}

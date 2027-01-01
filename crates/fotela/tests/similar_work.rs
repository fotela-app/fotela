//! The background search for similar photos: its settings, its speed and what it waits for.

use crate::common::*;
use serde_json::{Value, json};
use std::ffi::OsStr;
use std::time::{Duration, Instant};

const SETTINGS: &str = "/api/admin/similar";
const PASSWORD: &str = "correct horse";

fn library() -> Cli {
    let cli = Cli::new();
    cli.import().ok();
    cli
}

fn text(reply: &Reply) -> String {
    String::from_utf8_lossy(&reply.body).into_owned()
}

#[track_caller]
fn get_ok(server: &Server, cookie: &str) -> Value {
    let reply = server.request(SETTINGS, &[("Cookie", cookie)]);
    assert_eq!(reply.status, 200, "{}", text(&reply));
    reply.json()
}

#[track_caller]
fn post_ok(server: &Server, path: &str, body: Value, cookie: &str) -> Value {
    let reply = server.post(path, &body.to_string(), &[("Cookie", cookie)]);
    assert_eq!(reply.status, 200, "{body}: {}", text(&reply));
    reply.json()
}

/// The answer without the libraries: what was chosen.
fn chosen(answer: &Value) -> Value {
    let mut answer = answer.clone();
    answer.as_object_mut().unwrap().remove("libraries");
    answer.as_object_mut().unwrap().remove("has_external");
    answer
}

fn settings_file(cli: &Cli) -> Value {
    serde_json::from_slice(&std::fs::read(cli.data().join("db/models/settings.json")).unwrap()).unwrap()
}

#[test]
fn nobody_was_asked_until_an_administrator_answers() {
    let cli = library();
    let server = Server::start(&cli);
    let anna = server.setup("anna", "Anna", PASSWORD);
    let before = get_ok(&server, &anna);
    assert_eq!(
        chosen(&before),
        json!({ "asked": false, "on": false, "speed": "low", "external": false })
    );
    assert_eq!(before["has_external"], false);
    let libraries = before["libraries"].as_array().unwrap();
    assert_eq!(libraries.len(), 1, "{before}");
    assert_eq!(libraries[0]["slug"], "family");
    assert_eq!(libraries[0]["external"], false);
    assert!(libraries[0]["state"]["state"].is_string(), "{before}");

    let after = post_ok(&server, SETTINGS, json!({ "on": true }), &anna);
    let expected = json!({ "asked": true, "on": true, "speed": "low", "external": false });
    assert_eq!(chosen(&after), expected);
    assert_eq!(chosen(&get_ok(&server, &anna)), expected);
}

#[test]
fn the_speed_outlives_a_restart() {
    let cli = library();
    let server = Server::start(&cli);
    let anna = server.setup("anna", "Anna", PASSWORD);
    post_ok(
        &server,
        SETTINGS,
        json!({ "on": true, "speed": "full", "external": true }),
        &anna,
    );
    // One key: the others stay.
    post_ok(&server, SETTINGS, json!({ "speed": "normal" }), &anna);
    drop(server);
    let server = Server::start(&cli);
    let anna = server.login("anna", PASSWORD);
    assert_eq!(
        chosen(&get_ok(&server, &anna)),
        json!({ "asked": true, "on": true, "speed": "normal", "external": true })
    );
}

#[test]
fn the_speed_is_kept_without_search_set_up() {
    let cli = library();
    let none = tempfile::tempdir().unwrap();
    let env: [(&str, &OsStr); 1] = [("FOTELA_SEARCH_DIR", none.path().as_os_str())];
    let server = Server::start_plain(&cli, &env).0;
    let anna = server.setup("anna", "Anna", PASSWORD);
    post_ok(&server, SETTINGS, json!({ "speed": "paused" }), &anna);
    assert_eq!(
        settings_file(&cli)["similar"],
        json!({ "on": false, "speed": "paused", "external": false })
    );
    drop(server);
    let server = Server::start_plain(&cli, &env).0;
    let anna = server.login("anna", PASSWORD);
    assert_eq!(get_ok(&server, &anna)["speed"], "paused");
}

#[test]
fn other_settings_there_are_kept() {
    let cli = library();
    let folder = cli.data().join("db/models");
    std::fs::create_dir_all(&folder).unwrap();
    // A speed of a later build: as if nobody had answered, and kept until somebody does.
    let written = json!({ "later": { "a": 1 }, "similar": { "on": true, "speed": "warp", "external": false, "later": 2 } });
    std::fs::write(folder.join("settings.json"), written.to_string()).unwrap();
    let server = Server::start(&cli);
    let anna = server.setup("anna", "Anna", PASSWORD);
    assert_eq!(get_ok(&server, &anna)["asked"], false);
    post_ok(&server, "/api/admin/search/indexing", json!({ "speed": "normal" }), &anna);
    let file = settings_file(&cli);
    assert_eq!(file["similar"], written["similar"]);
    assert_eq!(file["later"], written["later"]);

    post_ok(&server, SETTINGS, json!({ "on": true }), &anna);
    let file = settings_file(&cli);
    assert_eq!(
        file["similar"],
        json!({ "on": true, "speed": "low", "external": false, "later": 2 })
    );
    assert_eq!(file["later"], written["later"]);
    assert_eq!(file["speed"], "normal");
}

#[test]
fn a_change_of_search_keeps_the_settings_of_duplicates() {
    let cli = library();
    let server = Server::start(&cli);
    let anna = server.setup("anna", "Anna", PASSWORD);
    let choice = json!({ "on": true, "speed": "full", "external": true });
    post_ok(&server, SETTINGS, choice.clone(), &anna);
    post_ok(&server, "/api/admin/search/indexing", json!({ "speed": "paused" }), &anna);
    assert_eq!(settings_file(&cli)["similar"], choice);
    assert_eq!(settings_file(&cli)["speed"], "paused");
    assert_eq!(get_ok(&server, &anna)["speed"], "full");
}

#[test]
fn a_change_of_duplicates_keeps_the_settings_of_search() {
    let cli = library();
    let server = Server::start(&cli);
    let anna = server.setup("anna", "Anna", PASSWORD);
    post_ok(&server, "/api/admin/search/indexing", json!({ "speed": "paused" }), &anna);
    post_ok(&server, SETTINGS, json!({ "on": true, "speed": "full" }), &anna);
    assert_eq!(settings_file(&cli)["speed"], "paused");
    assert_eq!(settings_file(&cli)["similar"]["speed"], "full");
    let search = server.request("/api/admin/search/model", &[("Cookie", &anna)]);
    assert_eq!(search.json()["speed"], "paused", "{}", text(&search));
}

#[test]
fn a_speed_that_is_none_of_the_four_is_refused() {
    let cli = library();
    let server = Server::start(&cli);
    let anna = server.setup("anna", "Anna", PASSWORD);
    for body in [
        r#"{"speed": "warp"}"#,
        r#"{"speed": 1}"#,
        r#"{"on": true, "speed": "Low"}"#,
        r#"{"on": "yes"}"#,
        r#"{"external": null}"#,
        r#"{"on": true, "later": 1}"#,
        "{}",
        "[]",
    ] {
        let reply = server.post(SETTINGS, body, &[("Cookie", &anna)]);
        assert_eq!(reply.status, 400, "{body}: {}", text(&reply));
    }
    assert_eq!(get_ok(&server, &anna)["asked"], false);
    for speed in ["paused", "low", "normal", "full"] {
        assert_eq!(post_ok(&server, SETTINGS, json!({ "speed": speed }), &anna)["speed"], speed);
    }
}

#[cfg(unix)]
#[test]
fn the_settings_cannot_be_changed_while_the_server_is_look_only() {
    let cli = library();
    let config = cli.data().join("config.toml");
    // Where the originals are stays.
    let kept = std::fs::read_to_string(&config).unwrap_or_default();
    let kept = kept.find("[originals]").map_or("", |at| &kept[at..]).to_owned();
    let socket = cli.dir.path().join("op.sock");
    let configure = |look_only: bool| {
        let text = format!("[operator]\nsocket = {socket:?}\nlook_only = {look_only}\n{kept}");
        std::fs::write(&config, text).unwrap();
    };
    configure(false);
    let server = Server::start(&cli);
    let anna = server.setup("anna", "Anna", PASSWORD);
    post_ok(&server, SETTINGS, json!({ "on": true }), &anna);
    configure(true);
    cli.run(&["operator", "reload", "--json"]).ok();
    let file = settings_file(&cli);
    let reply = server.post(SETTINGS, r#"{"on": false}"#, &[("Cookie", &anna)]);
    assert_eq!(
        (reply.status, reply.header("fotela-code")),
        (503, Some("look_only")),
        "{}",
        text(&reply)
    );
    assert_eq!(settings_file(&cli), file);
    assert_eq!(get_ok(&server, &anna)["on"], true);
}

/// A picture of blocks of grey that `seed` decides: the same seed at another size is a copy.
fn png(seed: u64, width: u32, height: u32) -> Vec<u8> {
    let grey = |column: u32, row: u32| {
        let cell = seed * 64 + u64::from(row * 8 + column);
        (blake3::hash(&cell.to_le_bytes()).as_bytes()[0] / 2) + 60
    };
    let mut raw = Vec::new();
    for y in 0..height {
        raw.push(0);
        for x in 0..width {
            let g = grey(x * 8 / width, y * 6 / height);
            raw.extend_from_slice(&[g, g, g]);
        }
    }
    let mut packed = vec![0x78, 0x01];
    let blocks = raw.chunks(65_535).count();
    for (i, block) in raw.chunks(65_535).enumerate() {
        packed.push(u8::from(i + 1 == blocks));
        let length = block.len() as u16;
        packed.extend_from_slice(&length.to_le_bytes());
        packed.extend_from_slice(&(!length).to_le_bytes());
        packed.extend_from_slice(block);
    }
    let (a, b) = raw.iter().fold((1u32, 0u32), |(a, b), &byte| {
        let a = (a + u32::from(byte)) % 65_521;
        (a, (b + a) % 65_521)
    });
    packed.extend_from_slice(&(b << 16 | a).to_be_bytes());

    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut chunk = |kind: &[u8], data: &[u8]| {
        png.extend_from_slice(&(data.len() as u32).to_be_bytes());
        let body = [kind, data].concat();
        let crc = !body.iter().fold(!0u32, |mut crc, &byte| {
            crc ^= u32::from(byte);
            for _ in 0..8 {
                crc = (crc >> 1) ^ (0xedb8_8320 & (crc & 1).wrapping_neg());
            }
            crc
        });
        png.extend_from_slice(&body);
        png.extend_from_slice(&crc.to_be_bytes());
    };
    let header = [&width.to_be_bytes()[..], &height.to_be_bytes(), &[8, 2, 0, 0, 0]].concat();
    chunk(b"IHDR", &header);
    chunk(b"IDAT", &packed);
    chunk(b"IEND", &[]);
    png
}

/// A library of exactly these photos. Never encrypted: what is kept of a photo is read here.
fn library_of(photos: &[Vec<u8>]) -> Cli {
    let cli = Cli::with(false);
    // Without the usual files.
    std::fs::remove_dir_all(cli.src()).unwrap();
    for (i, bytes) in photos.iter().enumerate() {
        cli.write(&format!("{i}.png"), bytes);
    }
    cli.import().ok();
    cli
}

/// The files of the entries kept.
fn entry_files(cli: &Cli) -> Vec<String> {
    let mut files = cli.files("derived");
    files.retain(|f| f.contains("/similar-v1/") && !f.contains("tmp"));
    files
}

#[track_caller]
fn until(what: &str, mut done: impl FnMut() -> bool) {
    let began = Instant::now();
    while !done() {
        assert!(began.elapsed() < Duration::from_secs(120), "gave up waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn a_killed_server_goes_on_where_it_was() {
    let photos: Vec<Vec<u8>> = (0..60).map(|i| png(i, 600, 450)).collect();
    let cli = library_of(&photos);
    let none = tempfile::tempdir().unwrap();
    let env: [(&str, &OsStr); 1] = [("FOTELA_SEARCH_DIR", none.path().as_os_str())];
    let server = Server::start_plain(&cli, &env).0;
    let anna = server.setup("anna", "Anna", PASSWORD);
    post_ok(&server, SETTINGS, json!({ "on": true, "speed": "low" }), &anna);
    until("the first photos", || entry_files(&cli).len() >= 3);
    drop(server);

    let read = |file: &String| {
        let path = cli.data().join("derived").join(file);
        let written = std::fs::metadata(&path).unwrap().modified().unwrap();
        (std::fs::read(&path).unwrap(), written)
    };
    let found: Vec<_> = entry_files(&cli).into_iter().map(|f| (read(&f), f)).collect();
    assert!(found.len() < photos.len(), "killed too late to say anything");

    // Nobody asks again: it is on in the settings.
    let _server = Server::start_plain(&cli, &env).0;
    until("the rest", || entry_files(&cli).len() == photos.len());
    for (before, file) in &found {
        assert_eq!(&read(file), before, "{file} was looked at again");
    }
}

#[cfg(unix)]
mod with_search {
    use super::*;
    use crate::search_serve::stand_in;
    use std::path::{Path, PathBuf};

    /// What is kept of each photo looked at.
    fn entries(cli: &Cli) -> Vec<Value> {
        entry_files(cli)
            .iter()
            .map(|f| serde_json::from_slice(&cli.opened(&cli.data().join("derived").join(f))).unwrap())
            .collect()
    }

    fn with_key(cli: &Cli, key: &str) -> usize {
        entries(cli).iter().filter(|e| !e[key].is_null()).count()
    }

    /// Long enough for the worker to have done what it should not: for what must stay away.
    fn a_while() {
        std::thread::sleep(Duration::from_secs(3));
    }

    /// `search_serve.rs`'s stand-in, which holds a picture 333 pixels wide while there is a file
    /// `hold` beside it.
    fn helper() -> tempfile::TempDir {
        let dir = stand_in();
        let path = dir.path().join("fotela-search");
        let script = std::fs::read_to_string(&path).unwrap();
        let answer = "  vector($photo{\"${w}x${h}\"}";
        assert!(script.contains(answer), "the stand-in changed");
        let held = format!("  select(undef, undef, undef, 0.05) while $w == 333 && -e dirname($0) . \"/hold\";\n{answer}");
        std::fs::write(&path, script.replace(answer, &held)).unwrap();
        dir
    }

    #[track_caller]
    fn upload(server: &Server, cookie: &str, name: &str, bytes: &[u8]) {
        let headers = [("Cookie", cookie), ("Fotela-Name", name)];
        let reply = server.post_bytes("/api/v1/libraries/family/uploads", bytes, &headers);
        assert!(
            reply.status == 200 || reply.status == 201,
            "{}: {}",
            reply.status,
            text(&reply)
        );
    }

    fn search_progress(server: &Server, cookie: &str) -> Value {
        let reply = server.request("/api/v1/libraries/family/search/state", &[("Cookie", cookie)]);
        reply.json()["progress"].clone()
    }

    #[test]
    fn an_upload_is_compared_without_being_asked() {
        let cli = library_of(&[png(1, 640, 480)]);
        let helper = helper();
        let env: [(&str, &OsStr); 1] = [("FOTELA_SEARCH_DIR", helper.path().as_os_str())];
        let server = Server::start_plain(&cli, &env).0;
        let anna = server.setup("anna", "Anna", PASSWORD);
        post_ok(&server, SETTINGS, json!({ "on": true, "speed": "full" }), &anna);
        until("the first to be compared", || with_key(&cli, "compared") == 1);

        upload(&server, &anna, "b.png", &png(1, 320, 240));
        until("the upload to be compared", || with_key(&cli, "compared") == 2);
        // It was found to be a copy, and so both were measured for the group.
        until("the copies to be measured", || with_key(&cli, "quality") == 2);
    }

    fn restic() -> Option<PathBuf> {
        let dir = std::env::var_os("FOTELA_BACKUP_TOOL_DIR").map(PathBuf::from);
        let found = dir.map(|d| d.join("restic")).filter(|p| p.is_file());
        if found.is_none() {
            eprintln!("no restic found: waiting for a backup is NOT TESTED");
            assert!(
                std::env::var("FOTELA_TEST_BACKUP").as_deref() != Ok("works"),
                "no restic was found"
            );
        }
        found
    }

    /// A folder with a `restic` that does not go on with `backup` while the file `hold` is there.
    fn held_restic(real: &Path, hold: &Path) -> tempfile::TempDir {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let script = format!(
            "#!/bin/sh\ncase \" $* \" in *\" backup \"*) while [ -e '{}' ]; do /bin/sleep 0.05; done;; esac\nexec '{}' \"$@\"\n",
            hold.display(),
            real.display()
        );
        let path = dir.path().join("restic");
        std::fs::write(&path, script).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        dir
    }

    #[test]
    fn comparing_waits_while_search_indexes_and_while_a_backup_runs() {
        let cli = library_of(&[png(1, 640, 480), png(1, 320, 240)]);
        let helper = helper();
        let backup_held = cli.dir.path().join("hold-backup");
        let restic = restic().map(|real| held_restic(&real, &backup_held));
        let mut env: Vec<(&str, &OsStr)> = vec![("FOTELA_SEARCH_DIR", helper.path().as_os_str())];
        if let Some(tool) = &restic {
            let repo = cli.dir.path().join("backup");
            std::fs::create_dir(&repo).unwrap();
            cli.run(&["backup", "set", repo.to_str().unwrap()]).ok();
            env.push(("FOTELA_BACKUP_TOOL_DIR", tool.path().as_os_str()));
        }
        let server = Server::start_plain(&cli, &env).0;
        let anna = server.setup("anna", "Anna", PASSWORD);
        until("search to index", || {
            let progress = search_progress(&server, &anna);
            progress["done"] == 2 && progress["running"] == false
        });

        // A third photo, whose vector stays on its way.
        let search_held = helper.path().join("hold");
        std::fs::write(&search_held, "").unwrap();
        upload(&server, &anna, "c.png", &png(2, 333, 250));
        until("search to see it", || {
            let progress = search_progress(&server, &anna);
            progress["total"] == 3 && progress["running"] == true
        });
        post_ok(&server, SETTINGS, json!({ "on": true, "speed": "full" }), &anna);
        // Fingerprints do not wait, nor does the measuring of the plain copies.
        until("the fingerprints and the copies", || {
            entry_files(&cli).len() == 3 && with_key(&cli, "quality") == 2
        });
        a_while();
        assert_eq!(with_key(&cli, "compared"), 0);
        std::fs::remove_file(&search_held).unwrap();
        until("all to be compared", || with_key(&cli, "compared") == 3);

        if restic.is_none() {
            return;
        }
        let status = || server.request("/api/backup", &[("Cookie", &anna)]).json();
        until("no backup to run", || status().get("running").is_none());
        std::fs::write(&backup_held, "").unwrap();
        post_ok_or_accepted(&server, "/api/backup/start", &anna);
        until("the backup to run", || status().get("running").is_some());
        upload(&server, &anna, "d.png", &png(3, 200, 150));
        a_while();
        assert_eq!(entry_files(&cli).len(), 3, "looked at while a backup ran");
        assert!(status().get("running").is_some(), "{}", status());
        std::fs::remove_file(&backup_held).unwrap();
        until("the last to be compared", || with_key(&cli, "compared") == 4);
    }

    #[track_caller]
    fn post_ok_or_accepted(server: &Server, path: &str, cookie: &str) {
        let reply = server.post(path, "{}", &[("Cookie", cookie)]);
        assert!(
            reply.status == 200 || reply.status == 202,
            "{}: {}",
            reply.status,
            text(&reply)
        );
    }

    #[test]
    fn nothing_is_looked_at_while_the_server_is_look_only() {
        let cli = library_of(&[png(1, 640, 480)]);
        let config = cli.data().join("config.toml");
        // Where the originals are stays.
        let kept = std::fs::read_to_string(&config).unwrap_or_default();
        let kept = kept.find("[originals]").map_or("", |at| &kept[at..]).to_owned();
        let socket = cli.dir.path().join("op.sock");
        let configure = |look_only: bool| {
            let text = format!("[operator]\nsocket = {socket:?}\nlook_only = {look_only}\n{kept}");
            std::fs::write(&config, text).unwrap();
        };
        // Turned on before: the settings cannot be changed on a server that is look only.
        let folder = cli.data().join("db/models");
        std::fs::create_dir_all(&folder).unwrap();
        let on = json!({ "similar": { "on": true, "speed": "full", "external": false } });
        std::fs::write(folder.join("settings.json"), on.to_string()).unwrap();
        configure(true);
        let _server = Server::start(&cli);
        a_while();
        assert_eq!(entry_files(&cli), Vec::<String>::new());

        configure(false);
        cli.run(&["operator", "reload", "--json"]).ok();
        until("the photo to be looked at", || entry_files(&cli).len() == 1);
    }
}

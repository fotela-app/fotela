//! Search asked of the real `fotela serve` (the semantic-search change), with a
//! stand-in helper that answers as EmbeddingGemma 2 does for the known photos
//! and texts (their stored vectors, so the server's check of the pack passes
//! as it does for the real one), and for any other photo a vector fixed by
//! its width. The real helper and pack are exercised by `fotela-core`'s and
//! `fotela-media`'s search tests.
//!
//! The stand-in is a Perl script: Perl is on every Unix these tests run on.

#![cfg(unix)]

use crate::common::*;
use fotela_media::search::KNOWN;
use fotela_store::s3::pretend::Trouble;
use serde_json::{Value, json};
use std::ffi::OsStr;
use std::time::{Duration, Instant};

pub const IDENTITY: &str = "eg2q8-86e5e51a";

/// A folder holding the stand-in `fotela-search`. It writes the arguments of each start, each
/// threads request, each load for texts only and each photo to `started.log` beside it.
pub fn stand_in() -> tempfile::TempDir {
    use std::os::unix::fs::PermissionsExt;
    let expected: Value = serde_json::from_str(
        &std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../fotela-media/assets/search/{IDENTITY}.json")),
        )
        .unwrap(),
    )
    .unwrap();
    // The sizes of the known photos, as decoded: they are under 1440 pixels, so imported and
    // turned upright they come at the same size.
    let sizes = ["640x503", "512x640"];
    let mut photos = String::new();
    let mut texts = String::new();
    for (i, known) in KNOWN.iter().enumerate() {
        photos.push_str(&format!("  '{}' => '{}',\n", sizes[i], expected["photos"][i]));
        texts.push_str(&format!("  '{}' => '{}',\n", known.text, expected["texts"][i]));
    }
    let script = format!(
        r#"#!/usr/bin/perl
use strict;
use warnings;
use File::Basename;
my $log = dirname($0) . "/started.log";
sub note {{ open(my $f, '>>', $log) or die; print $f "@_\n"; close $f; }}
note(join(' ', @ARGV));
binmode STDIN;
binmode STDOUT;
$| = 1;
my %photo = (
{photos});
my %text = (
{texts});
sub onehot {{ my @v = (0) x 512; $v[$_[0] % 512] = 1; return '[' . join(',', @v) . ']'; }}
sub vector {{ print '{{"identity":"{IDENTITY}","vector":' . $_[0] . "}}\n"; }}
while (my $line = <STDIN>) {{
  if ($line =~ /"hello"/) {{
    # Beside a file named old, its computer is an old one with little memory.
    my $old = -e dirname($0) . "/old" ? '"memory":1073741824,"slow_cpu":true,' : '';
    print '{{"helper":"0","pipeline":"p",' . $old . '"packs":[{{"id":"eg2q8","name":"EmbeddingGemma 2","family":"eg2","dim":512,"licence":"Apache-2.0","size":10,"identity":"{IDENTITY}","installed":true}}]}}' . "\n";
  }} elsif ($line =~ /"load"/) {{
    note("texts only") if $line =~ /"texts_only":true/;
    print '{{"identity":"{IDENTITY}","dim":512}}' . "\n";
  }} elsif ($line =~ /"threads":(\d+)/) {{
    note("threads $1");
    print "{{\"threads\":$1}}\n";
  }} elsif ($line =~ /"photo":\[(\d+),(\d+)\]/) {{
    my ($w, $h) = ($1, $2);
    note("photo");
    my ($n) = $line =~ /"bytes":(\d+)/;
    my ($got, $buf) = (0, '');
    while ($got < $n) {{ my $r = read(STDIN, $buf, $n - $got); die "short" unless $r; $got += $r; }}
    vector($photo{{"${{w}}x${{h}}"}} // onehot($w));
  }} elsif ($line =~ /"text":"((?:[^"\\]|\\.)*)"/) {{
    my $t = $1;
    if ($t =~ /^fail/) {{ print '{{"error":"the tokenizer cannot read it"}}' . "\n"; next; }}
    vector($text{{$t}} // ($t =~ /^width (\d+)$/ ? onehot($1) : onehot(511)));
  }} else {{
    print '{{"error":"not understood"}}' . "\n";
  }}
}}
"#
    );
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("fotela-search");
    std::fs::write(&path, script).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    dir
}

/// `family` with the usual files and the two known photographs.
fn world() -> Cli {
    let cli = Cli::new();
    for known in &KNOWN {
        cli.write(&format!("known/{}", known.file), known.jpeg);
    }
    cli.import().ok();
    cli
}

fn serve(cli: &Cli, helper: &std::path::Path) -> Server {
    let env: [(&str, &OsStr); 1] = [("FOTELA_SEARCH_DIR", helper.as_os_str())];
    Server::start_plain(cli, &env).0
}

fn with(cookie: &str) -> Vec<(&str, &str)> {
    vec![("Cookie", cookie)]
}

fn text(reply: &Reply) -> String {
    String::from_utf8_lossy(&reply.body).into_owned()
}

#[track_caller]
fn get_ok(server: &Server, path: &str, cookie: &str) -> Value {
    let reply = server.request(path, &with(cookie));
    assert_eq!(reply.status, 200, "{path}: {}", text(&reply));
    reply.json()
}

/// Waits until every photo of `family` has its vector.
#[track_caller]
fn indexed(server: &Server, cookie: &str) -> Value {
    let began = Instant::now();
    loop {
        let state = get_ok(server, "/api/v1/libraries/family/search/state", cookie);
        let progress = &state["progress"];
        if state["ready"] == true && progress["running"] == false {
            return state;
        }
        assert!(began.elapsed() < Duration::from_secs(60), "not indexed: {state}");
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn search(server: &Server, cookie: &str, query: &str) -> Reply {
    let q: String = query
        .bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect();
    server.request(&format!("/api/v1/libraries/family/search?q={q}"), &with(cookie))
}

fn names(page: &Value) -> Vec<String> {
    page["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["name"].as_str().unwrap_or_default().to_owned())
        .collect()
}

#[test]
fn a_photo_is_found_by_its_description_once_the_server_has_given_it_a_vector() {
    let cli = world();
    let helper = stand_in();
    let server = serve(&cli, helper.path());
    let admin = server.setup("anna", "Anna", "anna-password-1");
    let state = indexed(&server, &admin);
    // The usual files are not pictures that decode: they are passed over, and only the known
    // photographs are searched.
    let progress = &state["progress"];
    let total = progress["done"].as_u64().unwrap();
    assert_eq!(total, 2, "{state}");
    assert_eq!(
        total + progress["passed_over"].as_u64().unwrap(),
        progress["total"].as_u64().unwrap()
    );
    assert_eq!(state["model"], "eg2q8");
    assert_eq!(state["speed"], "low");

    for known in &KNOWN {
        let reply = search(&server, &admin, known.text);
        assert_eq!(reply.status, 200, "{}", text(&reply));
        assert_eq!(reply.header("cache-control"), Some("no-store"));
        let page = reply.json();
        assert_eq!(names(&page)[0], known.file, "{}: {page}", known.text);
        assert_eq!(page["searched"], total, "{page}");
        assert_eq!(page["waiting"], progress["passed_over"], "{page}");
        // Under fifty photos searched, every ranked one is a likely match.
        assert_eq!(page["likely"], total, "{page}");
        assert!(page["items"][0].get("score").is_none(), "no score is answered");
    }

    // Pages: one at a time, in the order of the whole list, and none twice.
    let whole = names(&search(&server, &admin, "three men").json());
    assert_eq!(whole.len() as u64, total);
    let mut paged = Vec::new();
    let mut after = String::new();
    loop {
        let page = get_ok(
            &server,
            &format!("/api/v1/libraries/family/search?q=three%20men&size=1&after={after}"),
            &admin,
        );
        paged.extend(names(&page));
        match page["next"].as_str() {
            Some(next) => {
                assert_eq!(page["more"], true);
                after = next.to_owned();
            }
            None => {
                assert_eq!(page["more"], false);
                break;
            }
        }
    }
    assert_eq!(paged, whole);
    let limited = get_ok(&server, "/api/v1/libraries/family/search?q=three%20men&limit=1", &admin);
    assert_eq!(names(&limited), whole[..1]);
    assert_eq!(limited["more"], false, "the limit bounds the whole search");
}

#[test]
fn photos_whose_storage_is_away_are_not_passed_over_and_get_their_vectors_when_it_is_back() {
    let cli = Cli::with_storage();
    let storage = cli.storage.as_ref().unwrap();
    for known in &KNOWN {
        cli.write(&format!("known/{}", known.file), known.jpeg);
    }
    cli.import().ok();
    let away = Trouble {
        away: true,
        ..Default::default()
    };
    storage.trouble(away);
    let helper = stand_in();
    let env = [
        ("FOTELA_SEARCH_DIR", helper.path().as_os_str()),
        ("FOTELA_DEBUG_TUNING", OsStr::new(crate::storage_behind::TUNED)),
        ("FOTELA_DEBUG_ORIGINALS", OsStr::new("on")),
    ];
    let (server, captured) = Server::start_captured(&cli, &[], &env);
    let admin = server.setup("anna", "Anna", "anna-password-1");
    // More often than a photo may fail on the helper.
    std::thread::sleep(Duration::from_secs(4));
    let state = get_ok(&server, "/api/v1/libraries/family/search/state", &admin);
    let progress = &state["progress"];
    assert_eq!(
        (&progress["done"], &progress["passed_over"]),
        (&json!(0), &json!(0)),
        "{state}"
    );
    storage.trouble(Trouble::default());
    let state = indexed(&server, &admin);
    let progress = &state["progress"];
    assert_eq!(
        progress["done"].as_u64().unwrap() + progress["passed_over"].as_u64().unwrap(),
        progress["total"]
    );
    assert!(progress["done"].as_u64() >= Some(KNOWN.len() as u64), "{state}");
    drop(server);
    let said = String::from_utf8(captured.finish()).unwrap();
    assert!(said.matches("trying again later").count() >= 3, "{said}");
}

#[test]
fn filters_choose_what_is_ranked_and_an_album_the_library_does_not_have_is_not_found() {
    let cli = world();
    let helper = stand_in();
    let server = serve(&cli, helper.path());
    let admin = server.setup("anna", "Anna", "anna-password-1");
    indexed(&server, &admin);
    // A favourite: only it is ranked.
    let williams = search(&server, &admin, "a woman astronaut in front of a flag").json()["items"][0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let op =
        json!({ "op_id": "01JDXS00000000000000000001", "op": "favorite.set", "args": { "assets": [williams], "value": true } });
    let reply = server.post("/api/v1/libraries/family/ops", &op.to_string(), &with(&admin));
    assert_eq!(reply.status, 200, "{}", text(&reply));
    let page = get_ok(&server, "/api/v1/libraries/family/search?q=three%20men&favorite=1", &admin);
    assert_eq!(names(&page), ["williams-2004.jpg"], "{page}");
    assert_eq!(page["searched"], 1);

    for (query, status) in [
        ("q=three%20men&album=01JNOALBUM000000000000000", 404),
        ("q=three%20men&person=01JNOBODY00000000000000000", 404),
        ("q=%20%20", 400),
        ("q=three%20men&from=2024-1-1", 400),
        ("q=three%20men&after=nonsense", 400),
        ("q=three%20men&favorite=yes", 400),
        ("from=2024-01-01", 400),
    ] {
        let reply = server.request(&format!("/api/v1/libraries/family/search?{query}"), &with(&admin));
        assert_eq!(reply.status, status, "{query}: {}", text(&reply));
    }
}

#[test]
fn the_speed_is_an_administrators_kept_in_the_settings_and_read_again_at_start() {
    let cli = world();
    let helper = stand_in();
    let settings = cli.data().join("db/models/settings.json");
    std::fs::create_dir_all(settings.parent().unwrap()).unwrap();
    std::fs::write(&settings, r#"{"speed":"paused","later":1}"#).unwrap();
    let server = serve(&cli, helper.path());
    let admin = server.setup("anna", "Anna", "anna-password-1");
    let body = json!({ "login": "rita", "name": "Rita", "role": "member", "password": "rita-password-1" });
    let created = server.post("/api/v1/accounts", &body.to_string(), &with(&admin));
    assert_eq!(created.status, 201, "{}", text(&created));
    let id = created.json()["account"]["account_id"].as_str().unwrap().to_owned();
    let grant = json!({ "grants": [{ "library": "family", "level": "reader" }] });
    let granted = server.post(&format!("/api/v1/accounts/{id}"), &grant.to_string(), &with(&admin));
    assert_eq!(granted.status, 200, "{}", text(&granted));
    let rita = server.login("rita", "rita-password-1");

    // Paused from the start: the pack is checked, and no photo is given a vector.
    let began = Instant::now();
    while get_ok(&server, "/api/admin/search/model", &admin)["ready"] != true {
        assert!(began.elapsed() < Duration::from_secs(30));
        std::thread::sleep(Duration::from_millis(50));
    }
    std::thread::sleep(Duration::from_millis(500));
    let state = get_ok(&server, "/api/v1/libraries/family/search/state", &rita);
    assert_eq!(state["speed"], "paused", "{state}");
    assert_eq!(state["progress"]["running"], false, "{state}");
    let page = search(&server, &admin, "three men").json();
    assert_eq!(page["searched"], 0, "{page}");
    assert!(page["waiting"].as_u64().unwrap() > 0, "{page}");

    let model = get_ok(&server, "/api/admin/search/model", &admin);
    assert_eq!(model["packs"][0]["id"], "eg2q8", "{model}");
    assert_eq!(model["identity"], IDENTITY, "{model}");
    assert_eq!(model["speeds"], json!(["paused", "low", "normal", "full"]));
    let refused = server.post("/api/admin/search/indexing", r#"{"speed":"low"}"#, &with(&rita));
    assert_eq!(refused.status, 403, "{}", text(&refused));
    for wrong in [r#"{"speed":"warp"}"#, r#"{"speed":"low","threads":4}"#, "[]"] {
        let reply = server.post("/api/admin/search/indexing", wrong, &with(&admin));
        assert_eq!(reply.status, 400, "{wrong}: {}", text(&reply));
    }

    // Full: the helper is started again at the normal priority, with every core, and the photos
    // are given their vectors.
    let set = server.post("/api/admin/search/indexing", r#"{"speed":"full"}"#, &with(&admin));
    assert_eq!(set.status, 200, "{}", text(&set));
    assert_eq!(set.json()["speed"], "full");
    let saved: Value = serde_json::from_slice(&std::fs::read(&settings).unwrap()).unwrap();
    assert_eq!(
        saved,
        json!({ "speed": "full", "later": 1 }),
        "a key of a later build is kept"
    );
    indexed(&server, &admin);
    let log = std::fs::read_to_string(helper.path().join("started.log")).unwrap();
    let last_start = log.lines().rfind(|l| l.starts_with("serve")).unwrap();
    assert!(!last_start.contains("--low-priority"), "{log}");
    let cores = std::thread::available_parallelism().unwrap().get();
    assert!(cores <= 1 || log.lines().any(|l| *l == format!("threads {cores}")), "{log}");
    drop(server);

    // Started again: the speed is read again, and the vectors are kept.
    let server = serve(&cli, helper.path());
    let admin = server.login("anna", "anna-password-1");
    let state = indexed(&server, &admin);
    assert_eq!(state["speed"], "full", "{state}");
    // With nothing to index, a search keeps the helper for the next one, seconds later.
    let starts = || {
        std::fs::read_to_string(helper.path().join("started.log"))
            .unwrap()
            .lines()
            .filter(|l| l.starts_with("serve"))
            .count()
    };
    let before = starts();
    assert_eq!(search(&server, &admin, "three men").json()["searched"], 2);
    std::thread::sleep(Duration::from_secs(3));
    assert_eq!(search(&server, &admin, "width 8").status, 200);
    assert!(
        starts() <= before + 1,
        "{}",
        std::fs::read_to_string(helper.path().join("started.log")).unwrap()
    );
}

#[test]
fn without_a_helper_search_says_why_and_answers_503() {
    let cli = world();
    let empty = tempfile::tempdir().unwrap();
    let server = serve(&cli, empty.path());
    let admin = server.setup("anna", "Anna", "anna-password-1");
    let began = Instant::now();
    let state = loop {
        let state = get_ok(&server, "/api/v1/libraries/family/search/state", &admin);
        if state["reason"].as_str().is_some_and(|r| !r.contains("starting")) {
            break state;
        }
        assert!(began.elapsed() < Duration::from_secs(30), "{state}");
        std::thread::sleep(Duration::from_millis(50));
    };
    assert_eq!(state["ready"], false);
    assert!(state["reason"].as_str().unwrap().contains("not beside it"), "{state}");
    let reply = search(&server, &admin, "three men");
    assert_eq!(reply.status, 503, "{}", text(&reply));
    assert_eq!(reply.json()["code"], "search_off");
    assert!(
        !text(&reply).contains(&*empty.path().to_string_lossy()),
        "no path is answered"
    );
}

/// The file under `dir` with these bytes.
fn file_with(dir: &std::path::Path, bytes: &[u8]) -> Option<std::path::PathBuf> {
    for entry in std::fs::read_dir(dir).ok()?.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if let Some(found) = file_with(&path, bytes) {
                return Some(found);
            }
        } else if std::fs::read(&path).ok().as_deref() == Some(bytes) {
            return Some(path);
        }
    }
    None
}

#[test]
fn an_original_gone_from_the_disk_is_passed_over_and_the_others_are_searched() {
    let cli = world();
    let apollo = file_with(&cli.data().join("originals/family"), KNOWN[0].jpeg).unwrap();
    std::fs::remove_file(apollo).unwrap();
    let helper = stand_in();
    let (server, captured) = Server::start_captured(&cli, &[], &[("FOTELA_SEARCH_DIR", helper.path().as_os_str())]);
    let admin = server.setup("anna", "Anna", "anna-password-1");
    let state = indexed(&server, &admin);
    assert_eq!(state["progress"]["done"], 1, "{state}");
    let page = search(&server, &admin, KNOWN[1].text).json();
    assert_eq!(names(&page), [KNOWN[1].file], "{page}");
    drop(server);
    let said = String::from_utf8_lossy(&captured.finish()).into_owned();
    assert!(!said.contains("search: off"), "{said}");
    assert!(said.lines().filter(|l| l.starts_with("search:")).count() <= 2, "{said}");
}

#[test]
fn a_speed_that_cannot_be_saved_is_refused_and_the_server_goes_on() {
    let cli = world();
    // A folder where the file should be: it cannot be replaced.
    std::fs::create_dir_all(cli.data().join("db/models/settings.json/x")).unwrap();
    let helper = stand_in();
    let server = serve(&cli, helper.path());
    let admin = server.setup("anna", "Anna", "anna-password-1");
    let reply = server.post("/api/admin/search/indexing", r#"{"speed":"full"}"#, &with(&admin));
    assert_eq!(reply.status, 500, "{}", text(&reply));
    assert!(!text(&reply).contains("db/models"), "no path is answered: {}", text(&reply));
    let state = get_ok(&server, "/api/v1/libraries/family/search/state", &admin);
    assert_eq!(state["speed"], "low", "{state}");
    // The writer did not stop.
    let id = indexed(&server, &admin);
    let first = search(&server, &admin, "three men").json()["items"][0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let op = json!({ "op_id": "01JDXS00000000000000000002", "op": "favorite.set", "args": { "assets": [first], "value": true } });
    let done = server.post("/api/v1/libraries/family/ops", &op.to_string(), &with(&admin));
    assert_eq!(done.status, 200, "{id}: {}", text(&done));
}

#[test]
fn only_a_reader_of_the_library_may_search_it_and_the_text_is_never_logged() {
    let cli = world();
    let helper = stand_in();
    let (server, captured) = Server::start_captured(&cli, &[], &[("FOTELA_SEARCH_DIR", helper.path().as_os_str())]);
    let admin = server.setup("anna", "Anna", "anna-password-1");
    let make = |login: &str| -> (String, String) {
        let password = format!("{login}-password-1");
        let body = json!({ "login": login, "name": login, "role": "member", "password": password });
        let created = server.post("/api/v1/accounts", &body.to_string(), &with(&admin));
        assert_eq!(created.status, 201, "{login}: {}", text(&created));
        let id = created.json()["account"]["account_id"].as_str().unwrap().to_owned();
        (server.login(login, &password), id)
    };
    let (shown, shown_id) = make("sam");
    indexed(&server, &admin);
    // An album of `family` shown to sam, who has no grant on the library.
    let williams = search(&server, &admin, KNOWN[1].text).json()["items"][0]["id"].clone();
    for (i, (name, args)) in [
        ("album.create", json!({ "album_id": "crew", "title": "Crew" })),
        ("album.add", json!({ "album_id": "crew", "assets": [williams] })),
        ("album.share", json!({ "album_id": "crew", "shared": true })),
        (
            "album.grant",
            json!({ "album_id": "crew", "account_id": shown_id, "level": "reader" }),
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let op = json!({ "op_id": format!("01JDXS0000000000000000010{i}"), "op": name, "args": args });
        let reply = server.post("/api/v1/libraries/family/ops", &op.to_string(), &with(&admin));
        assert_eq!(reply.status, 200, "{name}: {}", text(&reply));
    }
    for path in [
        "/api/v1/libraries/family/search?q=three%20men",
        "/api/v1/libraries/family/search/state",
    ] {
        assert_eq!(server.request(path, &with(&shown)).status, 404, "{path}");
        assert_eq!(server.request(path, &[]).status, 401, "{path}");
    }
    assert_eq!(server.request("/api/admin/search/model", &with(&shown)).status, 403);

    let secret = "zebra quokka xylophone";
    assert_eq!(search(&server, &admin, secret).status, 200);
    let failed = search(&server, &admin, &format!("fail {secret}"));
    assert_eq!(failed.status, 503, "{}", text(&failed));
    assert!(!text(&failed).contains("zebra"), "{}", text(&failed));

    drop(server);
    let said = String::from_utf8_lossy(&captured.finish()).into_owned();
    assert!(said.contains("a query failed"), "{said}");
    assert!(!said.contains("zebra"), "the text is not logged: {said}");
}

#[test]
fn the_processor_and_the_memory_are_not_said_where_the_computer_is_hidden() {
    let cli = world();
    let helper = stand_in();
    let ready = |server: &Server, admin: &str| {
        let began = Instant::now();
        loop {
            let model = get_ok(server, "/api/admin/search/model", admin);
            if model["ready"] == true {
                return model;
            }
            assert!(began.elapsed() < Duration::from_secs(30), "{model}");
            std::thread::sleep(Duration::from_millis(50));
        }
    };
    // Its photos get their vectors first: a model below its minimum is not begun with.
    let server = serve(&cli, helper.path());
    let admin = server.setup("anna", "Anna", "anna-password-1");
    ready(&server, &admin);
    while get_ok(&server, "/api/v1/libraries/family/search/state", &admin)["progress"]["running"] != false {
        std::thread::sleep(Duration::from_millis(50));
    }
    drop(server);
    std::fs::write(helper.path().join("old"), "").unwrap();
    let server = serve(&cli, helper.path());
    let model = ready(&server, &server.login("anna", "anna-password-1"));
    assert_eq!(model["helper"]["slow_cpu"], true, "{model}");
    assert_eq!(model["packs"][0]["memory"]["short"], true, "{model}");
    drop(server);
    let config = cli.data().join("config.toml");
    let kept = std::fs::read_to_string(&config).unwrap();
    std::fs::write(&config, format!("{kept}\n[fixed]\nsettings = [\"computer\"]\n")).unwrap();
    let server = serve(&cli, helper.path());
    let model = ready(&server, &server.login("anna", "anna-password-1"));
    assert!(model["helper"].get("slow_cpu").is_none(), "{model}");
    assert!(model["helper"].get("memory").is_none(), "{model}");
    assert!(model["packs"][0]["memory"].get("short").is_none(), "{model}");
}

#[test]
fn the_shared_helper_config_toml_names_is_said_kept_from_the_page_and_checked_at_start() {
    let cli = world();
    let helper = stand_in();
    let config = cli.data().join("config.toml");
    let entry = |address: &str| {
        let token = cli.data().parent().unwrap().join("no-such-token");
        format!(
            "[search_helper]\naddress = \"{address}\"\nfingerprint = \"{}\"\ntoken_file = \"{}\"\n",
            "ab".repeat(32),
            token.display()
        )
    };
    // One that cannot be read stops the start, with why, though a flag says where to listen: search
    // must not go to a model here unnoticed.
    for (entry, said) in [
        (entry("nowhere"), "[search_helper] address = \"nowhere\" is not host:port"),
        (entry("nowhere").replace('"', ""), "config.toml cannot be read"),
    ] {
        std::fs::write(&config, entry).unwrap();
        let run = cli.run(&["serve", "--port", "0"]);
        assert_ne!(run.code, 0);
        assert!(run.stderr.contains(said), "{}", run.stderr);
    }

    // A token file that is missing does not: search says it is off, and no model is run here.
    std::fs::write(&config, entry("127.0.0.1:9")).unwrap();
    // It stays when fotela writes the file itself.
    cli.run(&["listen", "set", "--port", "8470"]).ok();
    let kept = std::fs::read_to_string(&config).unwrap();
    assert!(kept.contains("[serve]") && kept.contains(&entry("127.0.0.1:9")), "{kept}");
    let server = serve(&cli, helper.path());
    let admin = server.setup("anna", "Anna", "anna-password-1");
    let began = Instant::now();
    let state = loop {
        let state = get_ok(&server, "/api/v1/libraries/family/search/state", &admin);
        if state.get("checking").is_none() {
            break state;
        }
        assert!(began.elapsed() < Duration::from_secs(30), "{state}");
        std::thread::sleep(Duration::from_millis(50));
    };
    assert_eq!(state["ready"], false);
    assert!(state["reason"].as_str().unwrap().contains("token cannot be read"), "{state}");
    assert_eq!(search(&server, &admin, "three men").status, 503);
    assert!(
        !helper.path().join("started.log").exists(),
        "the helper beside fotela is not a way out"
    );
    let model = get_ok(&server, "/api/admin/search/model", &admin);
    assert_eq!(
        model["helper"],
        json!({ "where": "remote", "address": "127.0.0.1:9", "operator": true })
    );

    // The page cannot choose another.
    let body = json!({ "password": "anna-password-1", "where": "this" }).to_string();
    let reply = server.post("/api/admin/search/helper", &body, &with(&admin));
    assert_eq!(reply.status, 409, "{}", text(&reply));
    assert!(text(&reply).contains("config.toml"), "{}", text(&reply));
}

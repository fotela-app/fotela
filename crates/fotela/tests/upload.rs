//! Uploads to the real `fotela serve`, over real sockets, with real photo files.

use crate::common;

use common::*;
use fotela_media::testkit::{JpegSpec, MovSpec, mov, photo_jpeg};
use serde_json::{Value, json};
use std::ffi::OsStr;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::Path;
use std::time::{Duration, Instant};

/// What `Cli` sets for every command; a test that sets the variable itself repeats it.
const TUNING: &str = "batch_files=4,durable=0,segment_max_records=3,password_memory_kib=64,password_passes=1";

/// A head of a response: its status and its headers, names in lower case.
struct Head {
    status: u16,
    headers: Vec<(String, String)>,
}

impl Head {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_str())
    }
}

/// A final answer, and the interim ones that came before it.
struct Answer {
    interim: Vec<Head>,
    head: Head,
    body: Vec<u8>,
}

impl Answer {
    fn status(&self) -> u16 {
        self.head.status
    }
    fn header(&self, name: &str) -> Option<&str> {
        self.head.header(name)
    }
    fn outcome(&self) -> &str {
        self.header("fotela-outcome").expect("a Fotela-Outcome")
    }
    /// The path of the upload this answer names, from its `Location`.
    fn upload_path(&self) -> String {
        path_of(self.header("location").expect("a Location"))
    }
}

fn path_of(location: &str) -> String {
    let (_, rest) = location.split_once("/api/").expect("an /api/ URL");
    format!("/api/{rest}")
}

/// One connection that reads a head at a time and keeps the bytes it has not used.
struct Wire {
    tcp: TcpStream,
    bytes: Vec<u8>,
}

impl Wire {
    fn open(server: &Server) -> Wire {
        let tcp = TcpStream::connect(&server.addr).unwrap();
        tcp.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
        Wire { tcp, bytes: Vec::new() }
    }

    fn send(&mut self, bytes: &[u8]) {
        self.tcp.write_all(bytes).unwrap();
    }

    fn more(&mut self) {
        let mut chunk = [0u8; 16384];
        let n = self.tcp.read(&mut chunk).unwrap();
        assert!(n > 0, "the connection ended inside an answer");
        self.bytes.extend_from_slice(&chunk[..n]);
    }

    /// The next head. Every head of this file passes here, so no answer
    /// of any request is allowed to grant another site anything.
    fn head(&mut self) -> Head {
        let end = loop {
            if let Some(at) = self.bytes.windows(4).position(|w| w == b"\r\n\r\n") {
                break at;
            }
            self.more();
        };
        let text = String::from_utf8_lossy(&self.bytes[..end]).into_owned();
        self.bytes.drain(..end + 4);
        let mut lines = text.split("\r\n");
        let status = lines.next().unwrap().split(' ').nth(1).unwrap().parse().unwrap();
        let headers: Vec<(String, String)> = lines
            .filter_map(|l| l.split_once(':'))
            .map(|(n, v)| (n.to_ascii_lowercase(), v.trim().to_owned()))
            .collect();
        no_cors(&headers);
        Head { status, headers }
    }

    /// The answer after any interim ones, with its body as `Content-Length` says.
    fn answer(&mut self) -> Answer {
        self.answer_with(true)
    }

    /// As `answer`, for a request whose answer has no body (`HEAD`).
    fn answer_to_head(&mut self) -> Answer {
        self.answer_with(false)
    }

    fn answer_with(&mut self, body: bool) -> Answer {
        let mut interim = Vec::new();
        let mut head = self.head();
        while head.status == 104 {
            interim.push(head);
            head = self.head();
        }
        let length: usize = if body {
            head.header("content-length").map_or(0, |v| v.parse().unwrap())
        } else {
            0
        };
        while self.bytes.len() < length {
            self.more();
        }
        let body: Vec<u8> = self.bytes.drain(..length).collect();
        Answer { interim, head, body }
    }
}

fn no_cors(headers: &[(String, String)]) {
    for (name, _) in headers {
        assert!(!name.starts_with("access-control-"), "{name} grants another site something");
    }
}

/// How a request says who sends it.
enum Who<'a> {
    /// The own page without a session: what a browser sends when nobody is logged in.
    Page,
    /// A device, as an app sends it.
    Token(&'a str),
}

fn head_bytes(server: &Server, line: &str, who: &Who, extra: &[(&str, &str)], length: Option<usize>) -> Vec<u8> {
    let mut text = format!("{line} HTTP/1.1\r\nHost: {}\r\n", server.addr);
    match who {
        Who::Page => text.push_str(&format!("Origin: http://{}\r\nX-Fotela-Request: 1\r\n", server.addr)),
        Who::Token(token) => text.push_str(&format!("Authorization: Bearer {token}\r\n")),
    }
    for (name, value) in extra {
        text.push_str(&format!("{name}: {value}\r\n"));
    }
    if let Some(length) = length {
        text.push_str(&format!("Content-Length: {length}\r\n"));
    }
    text.push_str("\r\n");
    text.into_bytes()
}

/// Send one request, head and body in one write (a refusal comes before the body is read), and read its answer.
fn send(server: &Server, line: &str, who: &Who, extra: &[(&str, &str)], body: &[u8]) -> Answer {
    let mut wire = Wire::open(server);
    let mut request = head_bytes(server, line, who, extra, Some(body.len()));
    request.extend_from_slice(body);
    wire.send(&request);
    wire.answer()
}

fn percent(name: &str) -> String {
    let mut out = String::new();
    for b in name.bytes() {
        if b.is_ascii_alphanumeric() || b == b'.' || b == b'-' || b == b'_' {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn uploads(slug: &str) -> String {
    format!("POST /api/v1/libraries/{slug}/uploads")
}

/// `POST` a file in one request.
fn upload(server: &Server, slug: &str, who: &Who, name: &str, bytes: &[u8], extra: &[(&str, &str)]) -> Answer {
    let name = percent(name);
    let mut headers = vec![("Fotela-Name", name.as_str())];
    headers.extend_from_slice(extra);
    send(server, &uploads(slug), who, &headers, bytes)
}

/// `HEAD` an upload.
fn offset_of(server: &Server, path: &str, who: &Who) -> Answer {
    let mut wire = Wire::open(server);
    wire.send(&head_bytes(server, &format!("HEAD {path}"), who, &[], None));
    wire.answer_to_head()
}

/// `PATCH` the rest of an upload from `at`.
fn patch(server: &Server, path: &str, who: &Who, at: u64, rest: &[u8], extra: &[(&str, &str)]) -> Answer {
    let at = at.to_string();
    let mut headers = vec![("Upload-Offset", at.as_str()), ("Content-Type", "application/partial-upload")];
    headers.extend_from_slice(extra);
    send(server, &format!("PATCH {path}"), who, &headers, rest)
}

fn has(server: &Server, slug: &str, hashes: &[String]) -> Value {
    let reply = server.post(
        &format!("/api/v1/libraries/{slug}/has"),
        &json!({ "hashes": hashes }).to_string(),
        &[],
    );
    no_cors(&reply.headers);
    assert_eq!(reply.status, 200, "{}", String::from_utf8_lossy(&reply.body));
    reply.json()
}

fn photo(label: &str) -> Vec<u8> {
    let spec = JpegSpec {
        date_time_original: Some("2022:05:06 07:08:09"),
        payload: label.as_bytes(),
        ..Default::default()
    };
    photo_jpeg(&spec, 64, 32)
}

fn big_photo(label: &str) -> Vec<u8> {
    let spec = JpegSpec {
        date_time_original: Some("2022:05:06 07:08:09"),
        payload: label.as_bytes(),
        ..Default::default()
    };
    photo_jpeg(&spec, 480, 360)
}

fn clip(label: &str) -> Vec<u8> {
    mov(&MovSpec {
        duration_ms: 2500,
        payload: label.as_bytes(),
        ..Default::default()
    })
}

pub fn hash_of(bytes: &[u8]) -> String {
    blake3::hash(bytes).to_hex().to_string()
}

/// Every sidecar of the library, as JSON, in file order.
fn sidecars(cli: &Cli, slug: &str) -> Vec<Value> {
    let root = cli.data().join("meta").join(slug).join("assets");
    list(&root)
        .iter()
        .map(|rel| serde_json::from_slice(&std::fs::read(root.join(rel)).unwrap()).unwrap())
        .collect()
}

/// The files of an upload left in any library's staging folder.
fn upload_files(cli: &Cli) -> Vec<String> {
    cli.files("originals")
        .into_iter()
        .filter(|f| f.contains("/.staging/u-"))
        .collect()
}

/// Run a closure until it says yes, for at most 30 seconds.
fn until(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(30);
    while !done() {
        assert!(Instant::now() < deadline, "gave up waiting for {what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// A server whose upload times are the given `FOTELA_DEBUG_TUNING` keys.
fn serve_tuned(cli: &Cli, keys: &str) -> Server {
    let tuning = format!("{TUNING},{keys}");
    Server::start_plain(cli, &[("FOTELA_DEBUG_TUNING", OsStr::new(&tuning))]).0
}

fn password(login: &str) -> String {
    format!("{login}'s long password")
}

/// Set up the administrator `anna`; returns her cookie.
fn administrator(server: &Server) -> String {
    server.setup("anna", "Anna", &password("anna"))
}

/// Create an account with grants as the administrator does; returns its token.
fn member(server: &Server, anna: &str, login: &str, grants: Value) -> String {
    let body = json!({ "login": login, "name": login, "role": "member", "password": password(login) });
    let created = server.post("/api/v1/accounts", &body.to_string(), &[("Cookie", anna)]);
    assert_eq!(
        created.status,
        201,
        "creating {login}: {}",
        String::from_utf8_lossy(&created.body)
    );
    let id = created.json()["account"]["account_id"].as_str().unwrap().to_owned();
    let granted = server.post(
        &format!("/api/v1/accounts/{id}"),
        &json!({ "grants": grants }).to_string(),
        &[("Cookie", anna)],
    );
    assert_eq!(
        granted.status,
        200,
        "granting {login}: {}",
        String::from_utf8_lossy(&granted.body)
    );
    server.device_login(login, &password(login), "phone").0
}

fn asset_item_count(server: &Server, name: &str) -> usize {
    let timeline = server.get("/api/v1/libraries/family/timeline?limit=100").json();
    timeline["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|i| i["name"] == name)
        .count()
}

#[test]
fn the_preflight_names_the_limit_without_credentials() {
    let cli = Cli::new();
    let server = Server::start(&cli);
    // With an account every route wants somebody; the preflight does not.
    administrator(&server);
    let reply = server.bare("OPTIONS", "/api/v1/libraries/family/uploads", &[], None);
    no_cors(&reply.headers);
    assert_eq!(reply.status, 200);
    assert_eq!(reply.header("upload-limit"), Some("107374182400"));
}

#[test]
fn uploading_a_folder_gives_the_assets_importing_it_gives() {
    let cli = Cli::new();
    cli.run(&["library", "create", "copy"]).ok();
    cli.run(&["import", cli.src().to_str().unwrap(), "--library", "copy"]).ok();
    let server = Server::start(&cli);
    for rel in list(&cli.src()) {
        let name = rel.rsplit('/').next().unwrap();
        let bytes = std::fs::read(cli.src().join(&rel)).unwrap();
        let group: &[(&str, &str)] = if name.starts_with("IMG_1.") {
            &[("Fotela-Group", "live-1"), ("Fotela-Parts", "2")]
        } else {
            &[]
        };
        let answer = upload(&server, "family", &Who::Page, name, &bytes, group);
        assert_eq!(answer.status(), 201, "{rel}: {}", String::from_utf8_lossy(&answer.body));
        let expected = if name == "IMG_1.HEIC" { "held" } else { "imported" };
        assert_eq!(answer.outcome(), expected, "{rel}");
    }
    drop(server);

    let originals = |slug: &str| -> Vec<String> {
        cli.files(&format!("originals/{slug}"))
            .into_iter()
            .filter(|f| !f.starts_with(".staging"))
            .collect()
    };
    assert_eq!(originals("family"), originals("copy"));
    assert_eq!(originals("family").len(), 13);
    for rel in originals("family") {
        let one = std::fs::read(cli.data().join("originals/family").join(&rel)).unwrap();
        let two = std::fs::read(cli.data().join("originals/copy").join(&rel)).unwrap();
        assert_eq!(one, two, "{rel}");
    }
    let facts = |slug: &str| -> Vec<Value> {
        let mut out: Vec<Value> = sidecars(&cli, slug)
            .into_iter()
            .map(|mut v| {
                let o = v.as_object_mut().unwrap();
                for key in ["asset_id", "imported_at", "sources"] {
                    o.remove(key);
                }
                v
            })
            .collect();
        out.sort_by_key(|v| v.to_string());
        out
    };
    assert_eq!(facts("family"), facts("copy"));
    assert_eq!(facts("family").len(), 12);
    let kinds = |slug: &str| -> Vec<String> {
        sidecars(&cli, slug)
            .iter()
            .flat_map(|v| {
                v["sources"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|s| s["kind"].as_str().unwrap().to_owned())
            })
            .collect()
    };
    assert!(kinds("family").iter().all(|k| k == "upload"), "{:?}", kinds("family"));
    assert!(kinds("copy").iter().all(|k| k == "dir"), "{:?}", kinds("copy"));
    assert!(upload_files(&cli).is_empty(), "{:?}", upload_files(&cli));
}

#[test]
fn an_upload_gets_one_resumption_response_naming_it() {
    let cli = Cli::new();
    let server = Server::start(&cli);
    let answer = upload(
        &server,
        "family",
        &Who::Page,
        "one.jpg",
        &photo("one"),
        &[("Upload-Complete", "?1")],
    );
    assert_eq!(answer.status(), 201);
    assert_eq!(answer.interim.len(), 1, "one interim response");
    let interim = &answer.interim[0];
    assert_eq!(interim.status, 104);
    let location = interim.header("location").expect("a Location in the 104");
    assert_eq!(Some(location), answer.header("location"));
    let prefix = format!("http://{}/api/v1/uploads/", server.addr);
    let id = location.strip_prefix(&prefix).expect("this server's upload URL");
    assert_eq!(id.len(), 32);
    assert!(id.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c)), "{id}");
}

#[test]
fn an_upload_cut_at_sixty_percent_continues_from_where_it_stopped() {
    let cli = Cli::new();
    let server = Server::start(&cli);
    let bytes = big_photo("cut");
    let cut = bytes.len() * 6 / 10;
    let first = upload(
        &server,
        "family",
        &Who::Page,
        "cut.jpg",
        &bytes[..cut],
        &[("Upload-Complete", "?0")],
    );
    assert_eq!(first.status(), 201, "{}", String::from_utf8_lossy(&first.body));
    let path = first.upload_path();

    let seen = offset_of(&server, &path, &Who::Page);
    assert_eq!(seen.status(), 204);
    assert_eq!(seen.header("upload-complete"), Some("?0"));
    let at: u64 = seen.header("upload-offset").unwrap().parse().unwrap();
    assert!(at <= cut as u64, "{at} > {cut}");

    let done = patch(&server, &path, &Who::Page, at, &bytes[at as usize..], &[]);
    assert_eq!(done.status(), 200, "{}", String::from_utf8_lossy(&done.body));
    assert_eq!(done.outcome(), "imported");
    let asset = done.header("fotela-asset").expect("an asset").to_owned();
    let found: Vec<Value> = sidecars(&cli, "family");
    assert_eq!(found.len(), 1);
    assert_eq!(found[0]["asset_id"], asset);
    assert_eq!(found[0]["blobs"][0]["content_hash"], hash_of(&bytes));
}

#[test]
fn a_patch_at_the_wrong_offset_is_refused_with_the_right_one() {
    let cli = Cli::new();
    let server = Server::start(&cli);
    let first = upload(
        &server,
        "family",
        &Who::Page,
        "part.jpg",
        b"hello",
        &[("Upload-Complete", "?0")],
    );
    assert_eq!(first.status(), 201);
    let path = first.upload_path();
    let wrong = patch(&server, &path, &Who::Page, 3, b"xy", &[]);
    assert_eq!(wrong.status(), 409);
    assert_eq!(wrong.header("upload-offset"), Some("5"));
    let seen = offset_of(&server, &path, &Who::Page);
    assert_eq!(
        seen.header("upload-offset"),
        Some("5"),
        "nothing was written by the refused patch"
    );
}

/// The fields of an answer's JSON body and their kinds, after checking that none is `null`.
fn body_fields(answer: &Answer) -> Vec<(String, &'static str)> {
    let body: Value = serde_json::from_slice(&answer.body).expect("a JSON body");
    let object = body.as_object().expect("an object");
    let mut fields: Vec<_> = object
        .iter()
        .map(|(key, value)| {
            let kind = match value {
                Value::Null => panic!("{key} is null in {body}"),
                Value::String(_) => "string",
                Value::Number(_) => "number",
                Value::Bool(_) => "bool",
                _ => "other",
            };
            (key.clone(), kind)
        })
        .collect();
    fields.sort();
    fields
}

fn code_of(answer: &Answer) -> String {
    let body: Value = serde_json::from_slice(&answer.body).expect("a JSON body");
    body["code"].as_str().expect("a code").to_owned()
}

#[test]
fn every_upload_answer_leaves_out_what_is_not_known_and_an_error_names_its_code() {
    let cli = Cli::new();
    let server = Server::start(&cli);
    let expect = |answer: &Answer, status: u16, fields: &[(&str, &'static str)]| {
        assert_eq!(answer.status(), status, "{}", String::from_utf8_lossy(&answer.body));
        let want: Vec<(String, &str)> = fields.iter().map(|(k, v)| ((*k).to_owned(), *v)).collect();
        assert_eq!(body_fields(answer), want);
    };
    let found = [
        ("asset_id", "string"),
        ("location", "string"),
        ("offset", "number"),
        ("outcome", "string"),
    ];
    let refused = [
        ("code", "string"),
        ("error", "string"),
        ("location", "string"),
        ("offset", "number"),
        ("outcome", "string"),
    ];

    let bytes = photo("answers");
    let imported = upload(&server, "family", &Who::Page, "a.jpg", &bytes, &[]);
    expect(&imported, 201, &found);
    assert_eq!(imported.header("fotela-code"), None);
    let again = upload(&server, "family", &Who::Page, "a.jpg", &bytes, &[]);
    expect(&again, 201, &found);
    // A declared hash already there: answered at once, with no upload to name.
    let hash = hash_of(&bytes);
    let early = upload(
        &server,
        "family",
        &Who::Page,
        "a.jpg",
        &bytes,
        &[("Fotela-Content-Hash", &hash)],
    );
    expect(&early, 200, &[("asset_id", "string"), ("outcome", "string")]);

    let half = upload(
        &server,
        "family",
        &Who::Page,
        "IMG_9.HEIC",
        &photo("half"),
        &[("Fotela-Group", "answers"), ("Fotela-Parts", "2")],
    );
    expect(
        &half,
        201,
        &[("location", "string"), ("offset", "number"), ("outcome", "string")],
    );

    let text = upload(&server, "family", &Who::Page, "notes.txt", b"not a picture", &[]);
    expect(&text, 422, &refused);
    assert_eq!(code_of(&text), "skipped");
    assert_eq!(text.header("fotela-code"), Some("skipped"));

    let other = hash_of(b"other bytes");
    let mismatch = upload(
        &server,
        "family",
        &Who::Page,
        "b.jpg",
        &photo("mismatch"),
        &[("Fotela-Content-Hash", &other)],
    );
    expect(&mismatch, 400, &refused);
    assert_eq!(code_of(&mismatch), "hash_mismatch");
    assert_eq!(mismatch.header("fotela-code"), Some("hash_mismatch"));

    // A part that is not the last one has no body at all.
    let part = upload(&server, "family", &Who::Page, "c.jpg", b"hello", &[("Upload-Complete", "?0")]);
    assert_eq!(part.status(), 201);
    assert!(part.body.is_empty(), "{}", String::from_utf8_lossy(&part.body));
    let wrong = patch(&server, &part.upload_path(), &Who::Page, 3, b"xy", &[]);
    expect(&wrong, 409, &[("code", "string"), ("error", "string")]);
    assert_eq!(code_of(&wrong), "upload_offset");
    assert_eq!(wrong.header("fotela-code"), Some("upload_offset"));
}

#[test]
fn a_reader_nobody_and_an_external_library_are_refused_and_nothing_is_kept() {
    let cli = Cli::new();
    cli.run(&["library", "create", "trips", "--external", cli.src().to_str().unwrap()])
        .ok();
    let before = folder(&cli.src());
    let server = Server::start(&cli);
    let anna = administrator(&server);
    let ben = member(&server, &anna, "ben", json!([{ "library": "family", "level": "reader" }]));
    let anna_token = server.device_login("anna", &password("anna"), "phone").0;
    let bytes = photo("refused");

    let reader = upload(&server, "family", &Who::Token(&ben), "r.jpg", &bytes, &[]);
    assert_eq!(reader.status(), 403, "{}", String::from_utf8_lossy(&reader.body));
    let nobody = upload(&server, "family", &Who::Page, "n.jpg", &bytes, &[]);
    assert_eq!(nobody.status(), 401, "{}", String::from_utf8_lossy(&nobody.body));
    let external = upload(&server, "trips", &Who::Token(&anna_token), "e.jpg", &bytes, &[]);
    assert_eq!(external.status(), 400, "{}", String::from_utf8_lossy(&external.body));

    drop(server);
    assert!(upload_files(&cli).is_empty(), "{:?}", upload_files(&cli));
    assert!(sidecars(&cli, "family").is_empty());
    assert_eq!(folder(&cli.src()), before, "the external folder was written to");
}

/// Every file below `root` with its size, time and bytes.
fn folder(root: &Path) -> Vec<(String, u64, std::time::SystemTime, Vec<u8>)> {
    list(root)
        .into_iter()
        .map(|rel| {
            let path = root.join(&rel);
            let meta = std::fs::metadata(&path).unwrap();
            (rel, meta.len(), meta.modified().unwrap(), std::fs::read(&path).unwrap())
        })
        .collect()
}

#[test]
fn another_account_cannot_see_an_upload() {
    let cli = Cli::new();
    let server = Server::start(&cli);
    let anna = administrator(&server);
    let cleo = member(&server, &anna, "cleo", json!([{ "library": "family", "level": "writer" }]));
    let fay = member(&server, &anna, "fay", json!([{ "library": "family", "level": "writer" }]));
    let first = upload(
        &server,
        "family",
        &Who::Token(&cleo),
        "mine.jpg",
        b"half a photo",
        &[("Upload-Complete", "?0")],
    );
    assert_eq!(first.status(), 201, "{}", String::from_utf8_lossy(&first.body));
    let path = first.upload_path();
    assert_eq!(offset_of(&server, &path, &Who::Token(&cleo)).status(), 204);
    assert_eq!(offset_of(&server, &path, &Who::Token(&fay)).status(), 404);
}

#[test]
fn a_second_backup_uploads_nothing_and_learns_which_asset_holds_each_file() {
    let cli = Cli::new();
    let server = Server::start(&cli);
    let files: Vec<(String, Vec<u8>)> = (0..3).map(|n| (format!("b{n}.jpg"), photo(&format!("backup {n}")))).collect();
    let hashes: Vec<String> = files.iter().map(|(_, b)| hash_of(b)).collect();
    let before = has(&server, "family", &hashes);
    assert_eq!(before, json!({ "missing": hashes, "purged": [], "trashed": [], "found": {} }));
    let mut assets = Vec::new();
    for (name, bytes) in &files {
        let answer = upload(&server, "family", &Who::Page, name, bytes, &[]);
        assert_eq!(answer.outcome(), "imported");
        assets.push(answer.header("fotela-asset").unwrap().to_owned());
    }
    let found: serde_json::Map<String, Value> = hashes.iter().cloned().zip(assets.iter().map(|a| json!(a))).collect();
    assert_eq!(
        has(&server, "family", &hashes),
        json!({ "missing": [], "purged": [], "trashed": [], "found": found })
    );
    for ((name, bytes), asset) in files.iter().zip(&assets) {
        let again = upload(
            &server,
            "family",
            &Who::Page,
            name,
            bytes,
            &[("Fotela-Content-Hash", &hash_of(bytes))],
        );
        assert_eq!(again.status(), 200);
        assert_eq!(again.outcome(), "duplicate");
        assert_eq!(again.header("fotela-asset"), Some(asset.as_str()));
        assert!(again.interim.is_empty(), "no resumption for what is already there");
    }
    drop(server);
    assert_eq!(sidecars(&cli, "family").len(), 3);
}

#[test]
fn a_purged_photo_is_listed_as_purged_and_refused() {
    let cli = Cli::new();
    cli.import().ok();
    let shot = sidecars(&cli, "family")
        .into_iter()
        .find(|v| v["blobs"][0]["original_name"] == "shot.png")
        .unwrap();
    let asset = shot["asset_id"].as_str().unwrap().to_owned();
    let hash = shot["blobs"][0]["content_hash"].as_str().unwrap().to_owned();
    let args = format!("{{\"asset\":\"{asset}\"}}");
    cli.run(&["debug", "op", "--library", "family", "asset.purge", &args]).ok();
    let bytes = std::fs::read(cli.src().join("shot.png")).unwrap();
    assert_eq!(hash_of(&bytes), hash);

    let server = Server::start(&cli);
    assert_eq!(
        has(&server, "family", &[hash]),
        json!({ "missing": [], "purged": [hash_of(&bytes)], "trashed": [], "found": {} })
    );
    let refused = upload(&server, "family", &Who::Page, "shot.png", &bytes, &[]);
    assert_eq!(refused.status(), 422, "{}", String::from_utf8_lossy(&refused.body));
    assert_eq!(refused.outcome(), "skipped");
    drop(server);
    assert_eq!(sidecars(&cli, "family").len(), 11);
    assert!(upload_files(&cli).is_empty(), "{:?}", upload_files(&cli));
}

#[test]
fn a_wrong_stated_hash_is_refused_and_nothing_is_imported() {
    let cli = Cli::new();
    let server = Server::start(&cli);
    let stated = hash_of(&photo("another photo"));
    let answer = upload(
        &server,
        "family",
        &Who::Page,
        "w.jpg",
        &photo("this photo"),
        &[("Fotela-Content-Hash", &stated)],
    );
    assert_eq!(answer.status(), 400, "{}", String::from_utf8_lossy(&answer.body));
    drop(server);
    assert!(sidecars(&cli, "family").is_empty());
    assert!(
        cli.files("originals/family").iter().all(|f| f.starts_with(".staging")),
        "{:?}",
        cli.files("originals/family")
    );
    assert!(upload_files(&cli).is_empty(), "{:?}", upload_files(&cli));
}

#[test]
fn a_live_photo_uploaded_in_two_parts_is_one_asset() {
    let cli = Cli::new();
    let server = Server::start(&cli);
    let group = |key: &'static str| [("Fotela-Group", key), ("Fotela-Parts", "2")];
    // The picture first.
    let still = upload(&server, "family", &Who::Page, "A.HEIC", &photo("still a"), &group("pair-a"));
    assert_eq!((still.status(), still.outcome()), (201, "held"));
    assert_eq!(asset_item_count(&server, "A.HEIC"), 0);
    let video = upload(&server, "family", &Who::Page, "A.MOV", &clip("video a"), &group("pair-a"));
    assert_eq!((video.status(), video.outcome()), (201, "imported"));
    assert_eq!(item_named(&server, "A.HEIC")["live_video"], Value::Bool(true));
    // The video first.
    let video = upload(&server, "family", &Who::Page, "B.MOV", &clip("video b"), &group("pair-b"));
    assert_eq!((video.status(), video.outcome()), (201, "held"));
    let still = upload(&server, "family", &Who::Page, "B.HEIC", &photo("still b"), &group("pair-b"));
    assert_eq!((still.status(), still.outcome()), (201, "imported"));
    assert_eq!(item_named(&server, "B.HEIC")["live_video"], Value::Bool(true));
    drop(server);
    assert_eq!(sidecars(&cli, "family").len(), 2);
    assert!(upload_files(&cli).is_empty(), "{:?}", upload_files(&cli));
}

#[test]
fn a_half_sent_again_after_its_answer_was_lost_still_makes_one_live_photo() {
    let cli = Cli::new();
    let server = Server::start(&cli);
    let group = [("Fotela-Group", "pair"), ("Fotela-Parts", "2")];
    for _ in 0..2 {
        let still = upload(&server, "family", &Who::Page, "A.HEIC", &photo("still"), &group);
        assert_eq!((still.status(), still.outcome()), (201, "held"));
    }
    let video = upload(&server, "family", &Who::Page, "A.MOV", &clip("video"), &group);
    assert_eq!((video.status(), video.outcome()), (201, "imported"));
    assert_eq!(item_named(&server, "A.HEIC")["live_video"], Value::Bool(true));
    drop(server);
    assert_eq!(sidecars(&cli, "family").len(), 1);
    assert!(upload_files(&cli).is_empty(), "{:?}", upload_files(&cli));
}

#[test]
fn a_lonely_half_is_imported_alone_by_the_sweep() {
    let cli = Cli::new();
    let server = serve_tuned(&cli, "upload_pair_wait_ms=300,upload_sweep_every_ms=200,upload_recent_ms=100");
    let still = upload(
        &server,
        "family",
        &Who::Page,
        "LONELY.HEIC",
        &photo("lonely"),
        &[("Fotela-Group", "lonely"), ("Fotela-Parts", "2")],
    );
    assert_eq!(still.outcome(), "held");
    until("the sweep to import the lonely half", || {
        asset_item_count(&server, "LONELY.HEIC") == 1
    });
    assert!(item_named(&server, "LONELY.HEIC").get("live_video").is_none());
    until("its staging files to go", || upload_files(&cli).is_empty());
}

#[test]
fn an_abandoned_upload_is_removed() {
    let cli = Cli::new();
    let server = serve_tuned(&cli, "upload_abandon_ms=300,upload_sweep_every_ms=200");
    let first = upload(
        &server,
        "family",
        &Who::Page,
        "gone.jpg",
        b"never finished",
        &[("Upload-Complete", "?0")],
    );
    assert_eq!(first.status(), 201);
    let path = first.upload_path();
    until("the sweep to remove the upload", || {
        offset_of(&server, &path, &Who::Page).status() == 404
    });
    until("its staging files to go", || upload_files(&cli).is_empty());
    assert!(sidecars(&cli, "family").is_empty());
}

#[test]
fn a_complete_upload_left_behind_is_imported_at_the_next_start() {
    let cli = Cli::new();
    let bytes = big_photo("left behind");
    let mut first = Server::start(&cli);
    let begun = upload(
        &first,
        "family",
        &Who::Page,
        "left.jpg",
        &bytes[..1000],
        &[("Upload-Complete", "?0")],
    );
    assert_eq!(begun.status(), 201);
    let path = begun.upload_path();
    // The rest arrives, and the server dies before its answer is read.
    let mut wire = Wire::open(&first);
    let rest = &bytes[1000..];
    let mut request = head_bytes(
        &first,
        &format!("PATCH {path}"),
        &Who::Page,
        &[("Upload-Offset", "1000"), ("Content-Type", "application/partial-upload")],
        Some(rest.len()),
    );
    request.extend_from_slice(rest);
    wire.send(&request);
    // Killing at once could beat the server to the bytes; wait until they are all kept.
    let staging = cli.data().join("originals/family/.staging");
    until("the whole upload to be on disk", || {
        !sidecars(&cli, "family").is_empty()
            || list(&staging).iter().any(|f| {
                f.ends_with(".json")
                    && std::fs::read(staging.join(f))
                        .ok()
                        .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
                        .is_some_and(|v| v["complete"] == Value::Bool(true))
            })
    });
    first.child.kill().unwrap();
    first.child.wait().unwrap();
    drop(wire);
    drop(first);

    let second = Server::start(&cli);
    until("the asset to exist", || sidecars(&cli, "family").len() == 1);
    let found = sidecars(&cli, "family");
    assert_eq!(found.len(), 1, "once");
    assert_eq!(found[0]["blobs"][0]["content_hash"], hash_of(&bytes));
    assert_eq!(asset_item_count(&second, "left.jpg"), 1);
    until("its staging files to go", || upload_files(&cli).is_empty());
}

#[test]
fn routes_that_take_json_still_refuse_a_file() {
    let cli = Cli::new();
    let server = Server::start(&cli);
    let anna = administrator(&server);
    let token = server.device_login("anna", &password("anna"), "phone").0;
    drop(anna);
    for path in ["POST /api/v1/devices", "POST /api/v1/libraries/family/ops"] {
        let answer = send(
            &server,
            path,
            &Who::Token(&token),
            &[("Content-Type", "application/octet-stream")],
            &photo("not json"),
        );
        assert_eq!(answer.status(), 415, "{path}: {}", String::from_utf8_lossy(&answer.body));
    }
}

#[test]
fn nothing_in_the_answers_grants_another_site() {
    let cli = Cli::new();
    let server = Server::start(&cli);
    // `Wire` and `has` look at every head they read; this walks each route once.
    let bytes = photo("walk");
    let created = upload(
        &server,
        "family",
        &Who::Page,
        "walk.jpg",
        &bytes[..40],
        &[("Upload-Complete", "?0")],
    );
    assert_eq!(created.status(), 201);
    assert_eq!(created.interim.len(), 1);
    let path = created.upload_path();
    assert_eq!(offset_of(&server, &path, &Who::Page).status(), 204);
    let done = patch(&server, &path, &Who::Page, 40, &bytes[40..], &[]);
    assert_eq!(done.outcome(), "imported");
    has(&server, "family", &[hash_of(&bytes)]);
    let again = upload(
        &server,
        "family",
        &Who::Page,
        "walk.jpg",
        &bytes,
        &[("Fotela-Content-Hash", &hash_of(&bytes))],
    );
    assert_eq!(again.outcome(), "duplicate");
    let other = upload(
        &server,
        "family",
        &Who::Page,
        "other.jpg",
        b"half",
        &[("Upload-Complete", "?0")],
    );
    let deleted = send(&server, &format!("DELETE {}", other.upload_path()), &Who::Page, &[], b"");
    assert_eq!(deleted.status(), 204);
    // A browser's preflight from another site, and the preflight an app sends.
    let mut wire = Wire::open(&server);
    wire.send(
        format!(
            "OPTIONS /api/v1/libraries/family/uploads HTTP/1.1\r\nHost: {}\r\nOrigin: https://elsewhere.example\r\n\
             Access-Control-Request-Method: POST\r\nAccess-Control-Request-Headers: fotela-name\r\nContent-Length: 0\r\n\r\n",
            server.addr
        )
        .as_bytes(),
    );
    let preflight = wire.answer();
    assert!(preflight.status() >= 200);
    let app = server.bare("OPTIONS", "/api/v1/libraries/family/uploads", &[], None);
    no_cors(&app.headers);
    assert_eq!(app.status, 200);
    // A refusal.
    let refused = send(
        &server,
        "POST /api/v1/libraries/nosuch/uploads",
        &Who::Page,
        &[("Fotela-Name", "x.jpg")],
        &bytes,
    );
    assert_eq!(refused.status(), 404);
}

#[test]
fn a_client_that_does_not_speak_resumable_uploads_gets_no_interim_response() {
    // A proxy that does not know a 104 (nginx 1.31) takes it for the final
    // answer; a plain upload must not depend on the proxy knowing it.
    let cli = Cli::new();
    let server = Server::start(&cli);
    let answer = upload(&server, "family", &Who::Page, "plain.jpg", &photo("plain"), &[]);
    assert_eq!(answer.status(), 201);
    assert!(answer.interim.is_empty(), "no interim response");
    assert_eq!(answer.header("fotela-outcome"), Some("imported"));
}

#[test]
fn an_upload_too_large_or_without_a_length_is_refused_before_anything_is_kept() {
    let cli = Cli::new();
    let server = Server::start(&cli);
    // Declared larger than the limit: refused on its head.
    let too_large = upload(
        &server,
        "family",
        &Who::Page,
        "huge.mov",
        b"the first bytes",
        &[("Upload-Complete", "?0"), ("Upload-Length", "107374182401")],
    );
    assert_eq!(too_large.status(), 413, "{}", String::from_utf8_lossy(&too_large.body));
    assert!(too_large.interim.is_empty());

    // No Content-Length: a chunked body is refused.
    let mut wire = Wire::open(&server);
    let mut request = head_bytes(
        &server,
        &uploads("family"),
        &Who::Page,
        &[("Fotela-Name", "chunked.jpg"), ("Transfer-Encoding", "chunked")],
        None,
    );
    request.extend_from_slice(b"5\r\nhello\r\n0\r\n\r\n");
    wire.send(&request);
    let chunked = wire.answer();
    assert_eq!(chunked.status(), 411, "{}", String::from_utf8_lossy(&chunked.body));

    drop(server);
    assert!(upload_files(&cli).is_empty(), "{:?}", upload_files(&cli));
}

#[test]
fn a_patch_past_the_uploads_length_is_refused_and_the_upload_can_still_finish() {
    let cli = Cli::new();
    let server = Server::start(&cli);
    let bytes = photo("bounded");
    let half = bytes.len() / 2;
    let total = bytes.len().to_string();
    let first = upload(
        &server,
        "family",
        &Who::Page,
        "bounded.jpg",
        &bytes[..half],
        &[("Upload-Complete", "?0"), ("Upload-Length", total.as_str())],
    );
    assert_eq!(first.status(), 201);
    let path = first
        .header("location")
        .unwrap()
        .split_once("/api/")
        .map(|(_, p)| format!("/api/{p}"))
        .unwrap();
    let offset = half.to_string();
    let mut longer = bytes[half..].to_vec();
    longer.extend_from_slice(b"one byte too many");
    let refused = send(
        &server,
        &format!("PATCH {path}"),
        &Who::Page,
        &[
            ("Upload-Offset", offset.as_str()),
            ("Content-Type", "application/partial-upload"),
        ],
        &longer,
    );
    assert_eq!(refused.status(), 400, "{}", String::from_utf8_lossy(&refused.body));
    let rest = send(
        &server,
        &format!("PATCH {path}"),
        &Who::Page,
        &[
            ("Upload-Offset", offset.as_str()),
            ("Content-Type", "application/partial-upload"),
        ],
        &bytes[half..],
    );
    assert_eq!((rest.status(), rest.outcome()), (200, "imported"));
}

/// Every journal line of the library `family`, oldest first.
fn journal_lines(cli: &Cli) -> Vec<String> {
    cli.files("meta/family/journal")
        .iter()
        .flat_map(|rel| {
            let text = std::fs::read_to_string(cli.data().join("meta/family/journal").join(rel)).unwrap();
            text.lines()
                .filter(|l| !l.trim().is_empty())
                .map(str::to_owned)
                .collect::<Vec<_>>()
        })
        .collect()
}

/// Put `asset` in the trash through the ops route, as the holder of `cookie`.
fn trash_asset(server: &Server, asset: &str, op_id: &str, cookie: &[(&str, &str)]) {
    let body = json!({ "op_id": op_id, "op": "asset.trash", "args": { "assets": [asset] } });
    let reply = server.post("/api/v1/libraries/family/ops", &body.to_string(), cookie);
    assert_eq!(reply.status, 200, "{}", String::from_utf8_lossy(&reply.body));
}

fn trash_ids(server: &Server, cookie: &[(&str, &str)]) -> Vec<String> {
    let reply = server.request("/api/v1/libraries/family/trash", cookie);
    assert_eq!(reply.status, 200, "{}", String::from_utf8_lossy(&reply.body));
    reply.json()["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["id"].as_str().unwrap().to_owned())
        .collect()
}

#[test]
fn uploading_trashed_content_with_its_hash_restores_it_as_the_account_that_sent_it() {
    let cli = Cli::new();
    let server = Server::start(&cli);
    let anna = administrator(&server);
    let cookie = [("Cookie", anna.as_str())];
    let bytes = photo("to the trash and back");
    let hash = hash_of(&bytes);
    let first = upload(&server, "family", &Who::Page, "t.jpg", &bytes, &cookie);
    assert_eq!(first.outcome(), "imported");
    let asset = first.header("fotela-asset").unwrap().to_owned();
    trash_asset(&server, &asset, "01JDXN00000000000000000801", &cookie);
    assert_eq!(trash_ids(&server, &cookie), vec![asset.clone()]);
    let listed = server.post(
        "/api/v1/libraries/family/has",
        &json!({ "hashes": [hash] }).to_string(),
        &cookie,
    );
    assert_eq!(
        listed.json(),
        json!({ "missing": [], "purged": [], "trashed": [hash], "found": {} })
    );

    let account = server.request("/api/v1/session", &cookie).json()["account"]["account_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let again = upload(
        &server,
        "family",
        &Who::Page,
        "t.jpg",
        &bytes,
        &[("Cookie", anna.as_str()), ("Fotela-Content-Hash", &hash)],
    );
    assert_eq!(again.status(), 200, "{}", String::from_utf8_lossy(&again.body));
    assert_eq!(again.outcome(), "duplicate");
    assert_eq!(again.header("fotela-asset"), Some(asset.as_str()));
    assert!(trash_ids(&server, &cookie).is_empty());
    assert_eq!(asset_item_count_as(&server, "t.jpg", &cookie), 1);
    let listed = server.post(
        "/api/v1/libraries/family/has",
        &json!({ "hashes": [hash] }).to_string(),
        &cookie,
    );
    assert_eq!(
        listed.json(),
        json!({ "missing": [], "purged": [], "trashed": [], "found": { (hash.clone()): asset.clone() } })
    );
    drop(server);
    let lines = journal_lines(&cli);
    let last = lines.last().unwrap();
    assert!(last.contains("asset.restore"), "{last}");
    assert!(last.contains(&format!("\"actor\":\"user:{account}\"")), "{last}");
}

fn asset_item_count_as(server: &Server, name: &str, cookie: &[(&str, &str)]) -> usize {
    let timeline = server.request("/api/v1/libraries/family/timeline?limit=100", cookie).json();
    timeline["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|i| i["name"] == name)
        .count()
}

#[test]
fn uploading_trashed_content_without_its_hash_restores_it_and_answers_duplicate() {
    let cli = Cli::new();
    let server = Server::start(&cli);
    let bytes = photo("trashed and sent blind");
    let first = upload(&server, "family", &Who::Page, "b.jpg", &bytes, &[]);
    let asset = first.header("fotela-asset").unwrap().to_owned();
    trash_asset(&server, &asset, "01JDXN00000000000000000802", &[]);
    assert_eq!(trash_ids(&server, &[]), vec![asset.clone()]);
    let again = upload(&server, "family", &Who::Page, "b.jpg", &bytes, &[]);
    assert_eq!(again.outcome(), "duplicate");
    assert_eq!(again.header("fotela-asset"), Some(asset.as_str()));
    assert!(trash_ids(&server, &[]).is_empty());
    assert_eq!(asset_item_count(&server, "b.jpg"), 1);
}

#[test]
fn uploading_content_that_is_not_in_the_trash_adds_no_record() {
    let cli = Cli::new();
    let server = Server::start(&cli);
    let bytes = photo("never trashed");
    let first = upload(&server, "family", &Who::Page, "n.jpg", &bytes, &[]);
    assert_eq!(first.outcome(), "imported");
    let before = journal_lines(&cli);
    let again = upload(
        &server,
        "family",
        &Who::Page,
        "n.jpg",
        &bytes,
        &[("Fotela-Content-Hash", &hash_of(&bytes))],
    );
    assert_eq!(again.outcome(), "duplicate");
    drop(server);
    assert_eq!(journal_lines(&cli), before);
}

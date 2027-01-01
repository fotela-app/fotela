//! What was kept together, and clearing it, through the real program.

use crate::common::*;
use serde_json::{Value, json};
use std::ffi::OsStr;
use std::time::{Duration, Instant, SystemTime};

const PASSWORD: &str = "correct horse";
const LIST: &str = "/api/v1/libraries/family/similar";
const KEPT: &str = "/api/v1/libraries/family/similar/kept";
const CLEAR: &str = "/api/v1/libraries/family/similar/kept/clear";
const BATCH: &str = "/api/v1/libraries/family/batch";
const OPS: &str = "/api/v1/libraries/family/ops";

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

/// A library of exactly these photos.
fn library_of(photos: &[Vec<u8>]) -> Cli {
    let cli = Cli::new();
    // Without the usual files.
    std::fs::remove_dir_all(cli.src()).unwrap();
    for (i, bytes) in photos.iter().enumerate() {
        cli.write(&format!("{i}.png"), bytes);
    }
    cli.import().ok();
    cli
}

/// `count` pictures, each with a smaller copy.
fn pairs(count: u64) -> Vec<Vec<u8>> {
    (1..=count).flat_map(|i| [png(i, 640, 480), png(i, 320, 240)]).collect()
}

#[track_caller]
fn until(what: &str, mut done: impl FnMut() -> bool) {
    let began = Instant::now();
    while !done() {
        assert!(began.elapsed() < Duration::from_secs(120), "gave up waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// A server without search, so that plain copies are looked for, and its administrator, who
/// turned the looking on.
struct Looking {
    server: Server,
    cookie: String,
    _no_search: tempfile::TempDir,
}

impl Looking {
    fn new(cli: &Cli) -> Self {
        let none = tempfile::tempdir().unwrap();
        let env: [(&str, &OsStr); 1] = [("FOTELA_SEARCH_DIR", none.path().as_os_str())];
        let server = Server::start_plain(cli, &env).0;
        let cookie = server.setup("anna", "Anna", PASSWORD);
        let looking = Looking {
            server,
            cookie,
            _no_search: none,
        };
        looking.post("/api/admin/similar", json!({ "on": true, "speed": "full", "external": true }));
        looking
    }

    #[track_caller]
    fn get(&self, path: &str) -> Value {
        let reply = self.server.request(path, &[("Cookie", &self.cookie)]);
        assert_eq!(reply.status, 200, "{path}: {}", String::from_utf8_lossy(&reply.body));
        reply.json()
    }

    #[track_caller]
    fn post(&self, path: &str, body: Value) -> Value {
        let reply = self.server.post(path, &body.to_string(), &[("Cookie", &self.cookie)]);
        assert_eq!(reply.status, 200, "{body}: {}", String::from_utf8_lossy(&reply.body));
        reply.json()
    }

    /// The groups of the library, once there is nothing left to do there.
    #[track_caller]
    fn looked(&self) -> Vec<Value> {
        until("the library to be looked through", || {
            self.get(&format!("{LIST}/state"))["state"] == "done"
        });
        self.get(LIST)["groups"].as_array().unwrap().clone()
    }

    /// Settles one group and gives the decision it recorded.
    #[track_caller]
    fn keep(&self, group: &Value, n: u32, keep: usize) -> String {
        let answer = self.post(&format!("{LIST}/keep"), json!({ "groups": [settle(group, n, keep)] }));
        assert_eq!(answer["groups"][0]["kept"], true, "{answer}");
        answer["groups"][0]["distinct_id"].as_str().unwrap().to_owned()
    }

    /// Records a second decision about these photos, as `keep` never does.
    fn decide_again(&self, n: u32, distinct_id: &str, assets: &[String]) {
        let args = json!({ "distinct_id": distinct_id, "assets": assets, "value": true });
        self.post(OPS, json!({ "op_id": op_id(n), "op": "asset.distinct", "args": args }));
    }

    fn kept(&self) -> Vec<Value> {
        self.get(KEPT)["kept"].as_array().unwrap().clone()
    }

    fn clear(&self, ids: &[&str]) -> u64 {
        self.post(CLEAR, json!({ "ids": ids }))["cleared"].as_u64().unwrap()
    }

    fn clear_all(&self) -> u64 {
        self.post(CLEAR, json!({ "all": true }))["cleared"].as_u64().unwrap()
    }
}

fn ids(group: &Value) -> Vec<String> {
    let photos = group["photos"].as_array().unwrap();
    photos.iter().map(|p| p["asset_id"].as_str().unwrap().to_owned()).collect()
}

fn sorted(mut ids: Vec<String>) -> Vec<String> {
    ids.sort();
    ids
}

fn op_id(n: u32) -> String {
    format!("01JDXN{n:020}")
}

/// Keeps the first `keep` photos of the group as it was shown, and trashes the others.
fn settle(group: &Value, n: u32, keep: usize) -> Value {
    let ids = ids(group);
    json!({ "op_id": op_id(n), "keep": ids[..keep], "trash": ids[keep..], "merge": true, "decided": group["decided"] })
}

const SECOND: &str = "01JDXV00000000000000000002";

#[test]
fn a_kept_group_is_listed_with_when_and_by_whom() {
    let cli = library_of(&pairs(2));
    let looking = Looking::new(&cli);
    let groups = looking.looked();
    assert_eq!(looking.get(KEPT), json!({ "kept": [], "total": 0 }));
    let older = looking.keep(&groups[0], 1, 2);
    let newer = looking.keep(&groups[1], 2, 2);

    let page = looking.get(KEPT);
    assert_eq!(page["total"], 2);
    assert!(page.get("next").is_none(), "{page}");
    let kept = &page["kept"];
    assert_eq!(
        (&kept[0]["distinct_ids"], &kept[1]["distinct_ids"]),
        (&json!([newer]), &json!([older]))
    );
    for (entry, group) in [(&kept[0], &groups[1]), (&kept[1], &groups[0])] {
        let at = entry["at"].as_str().unwrap();
        assert!(at.len() == 20 && at.ends_with('Z'), "{at}");
        assert_eq!(entry["by"]["name"], "Anna");
        assert!(entry["by"]["account_id"].is_string(), "{entry}");
        assert_eq!(sorted(ids(entry)), sorted(ids(group)));
        for photo in entry["photos"].as_array().unwrap() {
            assert!(photo["v"].is_string() && photo.get("trashed").is_none(), "{photo}");
        }
    }

    let first = looking.get(&format!("{KEPT}?limit=1"));
    assert_eq!((&first["total"], &first["kept"][0]), (&json!(2), &kept[0]));
    let next = first["next"].as_str().unwrap();
    let second = looking.get(&format!("{KEPT}?limit=1&after={next}"));
    assert_eq!(second["kept"], json!([kept[1]]));
    assert!(second.get("next").is_none(), "{second}");
    let reply = looking
        .server
        .request(&format!("{KEPT}?after=x"), &[("Cookie", &looking.cookie)]);
    assert_eq!(reply.status, 400);

    let gone = ids(&groups[1])[0].clone();
    looking.post(
        BATCH,
        json!({ "op_id": op_id(3), "op": "asset.trash", "args": { "assets": [gone] } }),
    );
    let photos = looking.kept()[0]["photos"].as_array().unwrap().clone();
    assert_eq!(photos.len(), 2);
    for photo in photos {
        let trashed = (photo["asset_id"] == *gone).then_some(&Value::Bool(true));
        assert_eq!(photo.get("trashed"), trashed, "{photo}");
    }
}

#[test]
fn a_decision_of_an_account_that_is_gone_is_listed_without_a_name() {
    let cli = library_of(&pairs(1));
    let looking = Looking::new(&cli);
    let groups = looking.looked();
    let body = json!({ "login": "ben", "name": "Ben", "role": "member", "password": "ben's own word" });
    let created = looking
        .server
        .post("/api/v1/accounts", &body.to_string(), &[("Cookie", &looking.cookie)]);
    assert_eq!(created.status, 201, "{}", String::from_utf8_lossy(&created.body));
    let id = created.json()["account"]["account_id"].as_str().unwrap().to_owned();
    looking.post(
        &format!("/api/v1/accounts/{id}"),
        json!({ "grants": [{ "library": "family", "level": "writer" }] }),
    );
    let ben = looking.server.login("ben", "ben's own word");
    let keep = json!({ "groups": [settle(&groups[0], 1, 2)] });
    let reply = looking
        .server
        .post(&format!("{LIST}/keep"), &keep.to_string(), &[("Cookie", &ben)]);
    assert_eq!(reply.status, 200, "{}", String::from_utf8_lossy(&reply.body));
    assert_eq!(looking.kept()[0]["by"], json!({ "account_id": id, "name": "Ben" }));

    looking.post(&format!("/api/v1/accounts/{id}/remove"), json!({}));
    let kept = looking.kept();
    assert!(kept[0].get("by").is_none(), "{kept:?}");
}

#[test]
fn two_decisions_with_the_same_photos_are_listed_once() {
    let cli = library_of(&pairs(1));
    let looking = Looking::new(&cli);
    let groups = looking.looked();
    let first = looking.keep(&groups[0], 1, 2);
    let at = looking.kept()[0]["at"].clone();
    looking.decide_again(2, SECOND, &ids(&groups[0]));

    let page = looking.get(KEPT);
    assert_eq!(page["total"], 1, "{page}");
    assert_eq!(page["kept"][0]["distinct_ids"], json!([first, SECOND]));
    assert_eq!(page["kept"][0]["at"], at);
    // One of the two ids takes back both, and they count as the one group they were.
    assert_eq!(looking.clear(&[SECOND]), 1);
    assert_eq!(looking.get(KEPT)["total"], 0);
    assert_eq!(cli.journal_of("family").matches("\"value\":false").count(), 2);
}

/// Every file under `derived/` with the time it was written and its bytes.
fn derived(cli: &Cli) -> Vec<(String, SystemTime, Vec<u8>)> {
    let root = cli.data().join("derived");
    let mut files: Vec<_> = cli
        .files("derived")
        .into_iter()
        .map(|file| {
            let path = root.join(&file);
            let written = std::fs::metadata(&path).unwrap().modified().unwrap();
            (file, written, std::fs::read(path).unwrap())
        })
        .collect();
    files.sort();
    files
}

#[test]
fn a_cleared_group_is_a_duplicate_again_without_another_run() {
    let cli = library_of(&pairs(2));
    let looking = Looking::new(&cli);
    let groups = looking.looked();
    let decision = looking.keep(&groups[0], 1, 2);
    until("the groups to be made again", || {
        let state = looking.get(&format!("{LIST}/state"));
        state["state"] == "done" && state["found"]["copies"] == 1
    });
    let before = derived(&cli);
    assert!(!before.is_empty());

    assert_eq!(looking.clear(&[&decision]), 1);
    until("the group to come back", || looking.get(LIST)["total"] == 2);
    let back = looking.get(LIST)["groups"].as_array().unwrap().clone();
    assert!(back.iter().any(|g| sorted(ids(g)) == sorted(ids(&groups[0]))), "{back:?}");
    assert_eq!(derived(&cli), before);
}

#[test]
fn clearing_one_leaves_another_about_the_same_photos() {
    let cli = library_of(&[(640, 480), (400, 300), (200, 150)].map(|(w, h)| png(1, w, h)));
    let looking = Looking::new(&cli);
    let groups = looking.looked();
    let shown = ids(&groups[0]);
    let of_two = looking.keep(&groups[0], 1, 2);
    let restore = json!({ "op_id": op_id(2), "op": "asset.restore", "args": { "assets": [shown[2]] } });
    looking.post(BATCH, restore);
    until("the group to come back", || looking.get(LIST)["total"] == 1);
    let group = looking.get(LIST)["groups"][0].clone();
    let of_three = looking.keep(&group, 3, 3);
    assert_eq!(looking.get(KEPT)["total"], 2);

    assert_eq!(looking.clear(&[&of_two]), 1);
    let kept = looking.kept();
    assert_eq!(kept.len(), 1, "{kept:?}");
    assert_eq!(kept[0]["distinct_ids"], json!([of_three]));
    assert_eq!(sorted(ids(&kept[0])), sorted(shown));
}

#[test]
fn clearing_changes_no_photo() {
    let cli = library_of(&pairs(2));
    let looking = Looking::new(&cli);
    let groups = looking.looked();
    looking.keep(&groups[0], 1, 2);
    looking.keep(&groups[1], 2, 2);
    let trashed = ids(&groups[1])[0].clone();
    looking.post(
        BATCH,
        json!({ "op_id": op_id(3), "op": "asset.trash", "args": { "assets": [trashed] } }),
    );
    let photos = || {
        let each: Vec<Value> = groups
            .iter()
            .flat_map(ids)
            .map(|id| looking.get(&format!("/api/v1/assets/{id}")))
            .collect();
        (each, cli.originals())
    };
    let before = photos();
    let recorded = cli.journal_of("family").lines().count();

    assert_eq!(looking.clear_all(), 2);
    assert_eq!(photos(), before);
    let journal = cli.journal_of("family");
    let added: Vec<&str> = journal.lines().skip(recorded).collect();
    assert_eq!(added.len(), 2, "{added:?}");
    assert!(added.iter().all(|line| line.contains("\"asset.distinct\"")), "{added:?}");
}

#[test]
fn clearing_what_is_gone_is_no_error() {
    let cli = library_of(&pairs(1));
    let looking = Looking::new(&cli);
    let groups = looking.looked();
    assert_eq!(looking.clear_all(), 0);
    assert_eq!(looking.clear(&[SECOND]), 0);
    let decision = looking.keep(&groups[0], 1, 2);
    assert_eq!(looking.clear(&[SECOND, &decision]), 1);
    assert_eq!(looking.clear(&[&decision]), 0);
    assert_eq!(looking.clear_all(), 0);

    for body in [
        json!({}),
        json!({ "ids": [] }),
        json!({ "ids": ["x"] }),
        json!({ "ids": vec![SECOND; 1001] }),
        json!({ "all": false }),
        json!({ "all": true, "ids": [SECOND] }),
    ] {
        let reply = looking.server.post(CLEAR, &body.to_string(), &[("Cookie", &looking.cookie)]);
        assert_eq!(reply.status, 400, "{}", String::from_utf8_lossy(&reply.body));
    }
    // The writer goes on.
    until("the group to come back", || looking.get(LIST)["total"] == 1);
    looking.keep(&looking.get(LIST)["groups"][0], 2, 2);
}

#[test]
fn the_state_counts_the_kept_groups_as_the_list_does() {
    let cli = library_of(&pairs(3));
    let looking = Looking::new(&cli);
    let groups = looking.looked();
    let counted = || {
        let state = looking.get(&format!("{LIST}/state"))["kept"].as_u64().unwrap();
        assert_eq!(looking.get(KEPT)["total"], state);
        state
    };
    assert_eq!(counted(), 0);
    let first = looking.keep(&groups[0], 1, 2);
    looking.keep(&groups[1], 2, 2);
    looking.decide_again(3, SECOND, &ids(&groups[0]));
    assert_eq!(counted(), 2);
    assert_eq!(looking.clear(&[&first]), 1);
    assert_eq!(counted(), 1);
    assert_eq!(looking.clear_all(), 1);
    assert_eq!(counted(), 0);
}

#[test]
fn a_reader_can_neither_see_nor_clear_kept_groups() {
    let cli = library_of(&pairs(1));
    let looking = Looking::new(&cli);
    let groups = looking.looked();
    let decision = looking.keep(&groups[0], 1, 2);
    let body = json!({ "login": "ben", "name": "Ben", "role": "member", "password": "ben's own word" });
    let created = looking
        .server
        .post("/api/v1/accounts", &body.to_string(), &[("Cookie", &looking.cookie)]);
    assert_eq!(created.status, 201, "{}", String::from_utf8_lossy(&created.body));
    let id = created.json()["account"]["account_id"].as_str().unwrap().to_owned();
    looking.post(
        &format!("/api/v1/accounts/{id}"),
        json!({ "grants": [{ "library": "family", "level": "reader" }] }),
    );
    let ben = looking.server.login("ben", "ben's own word");

    let list = looking.server.request(KEPT, &[("Cookie", &ben)]);
    assert_eq!(list.status, 403, "{}", String::from_utf8_lossy(&list.body));
    assert!(list.json().get("kept").is_none());
    for body in [json!({ "ids": [decision] }), json!({ "all": true })] {
        let reply = looking.server.post(CLEAR, &body.to_string(), &[("Cookie", &ben)]);
        assert_eq!(reply.status, 403, "{}", String::from_utf8_lossy(&reply.body));
    }
    assert_eq!(looking.kept()[0]["distinct_ids"], json!([decision]));
}

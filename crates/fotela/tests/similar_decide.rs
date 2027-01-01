//! Deciding about groups of similar photos, through the real program: the list, and keeping.

use crate::common::*;
use serde_json::{Value, json};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

const PASSWORD: &str = "correct horse";
const LIST: &str = "/api/v1/libraries/family/similar";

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

    /// The whole list of a library, once there is nothing left to do there.
    #[track_caller]
    fn looked(&self, slug: &str) -> Value {
        until("the library to be looked through", || {
            self.get(&format!("/api/v1/libraries/{slug}/similar/state"))["state"] == "done"
        });
        self.get(&format!("/api/v1/libraries/{slug}/similar"))
    }

    fn keep(&self, groups: Vec<Value>) -> Vec<Value> {
        let answer = self.post(&format!("{LIST}/keep"), json!({ "groups": groups }));
        answer["groups"].as_array().unwrap().clone()
    }
}

fn ids(group: &Value) -> Vec<String> {
    let photos = group["photos"].as_array().unwrap();
    photos.iter().map(|p| p["asset_id"].as_str().unwrap().to_owned()).collect()
}

fn groups(page: &Value) -> &Vec<Value> {
    page["groups"].as_array().unwrap()
}

fn group_ids(page: &Value) -> Vec<String> {
    groups(page).iter().map(|g| g["id"].as_str().unwrap().to_owned()).collect()
}

fn op_id(n: u32) -> String {
    format!("01JDXN{n:020}")
}

/// Keeps the first `keep` photos of the group as it was shown, and trashes the others.
fn settle(group: &Value, n: u32, keep: usize) -> Value {
    let ids = ids(group);
    json!({ "op_id": op_id(n), "keep": ids[..keep], "trash": ids[keep..], "merge": true, "decided": group["decided"] })
}

#[test]
fn two_kept_of_five_are_not_asked_about_again() {
    let sizes = [(640, 480), (600, 450), (400, 300), (320, 240), (200, 150)];
    let cli = library_of(&sizes.map(|(w, h)| png(1, w, h)));
    let looking = Looking::new(&cli);
    let page = looking.looked("family");
    assert_eq!((page["total"].as_u64(), page["external"].as_bool()), (Some(1), Some(false)));
    assert_eq!(
        page["less_certain"],
        json!({ "lined_up": 0, "same_second": 0, "kept_before": 0, "raw_pair": 0, "not_measured": 0 })
    );
    assert!(page.get("next").is_none(), "{page}");
    let group = &groups(&page)[0];
    assert_eq!((group["kind"].as_str(), group["decided"].as_u64()), (Some("copies"), Some(0)));
    assert!(group.get("label").is_none(), "{group}");
    assert_eq!(group["less_certain"], json!([]));
    assert!(group["reason"].is_string() && group["choices"]["best"].is_string());
    let photos = group["photos"].as_array().unwrap();
    assert_eq!(photos.len(), 5);
    for photo in photos {
        assert!(photo["v"].is_string() && photo["name"].is_string(), "{photo}");
        assert!(photo["bytes"].as_u64().unwrap() > 0 && photo["width"].as_u64().unwrap() > 0);
        assert_eq!(photo["mime"], "image/png");
        assert_eq!(
            (&photo["position"], &photo["video"], &photo["named_faces"]),
            (&json!(false), &json!(false), &json!(0))
        );
        assert_eq!(photo["matches"][0]["how"], "fingerprint");
        assert!(photo.get("kept_with").is_none() && photo.get("camera").is_none());
    }

    let answer = looking.keep(vec![settle(group, 1, 2)]);
    assert_eq!(answer[0]["kept"], true, "{answer:?}");
    assert_eq!(looking.get(LIST)["total"], 0);
    // Also once the groups are made again from the two that are left.
    until("the groups to be made again", || {
        looking.get(&format!("{LIST}/state"))["found"]["copies"] == 0
    });
    assert_eq!(looking.get(LIST)["total"], 0);
    assert_eq!(looking.get(&format!("{LIST}?kind=shots"))["groups"], json!([]));
}

#[test]
fn a_photo_that_comes_to_two_kept_together_is_asked_about_as_less_certain() {
    let cli = library_of(&[(640, 480), (400, 300), (200, 150)].map(|(w, h)| png(1, w, h)));
    let looking = Looking::new(&cli);
    let page = looking.looked("family");
    let shown = ids(&groups(&page)[0]);
    looking.keep(vec![settle(&groups(&page)[0], 1, 2)]);
    assert_eq!(looking.get(LIST)["total"], 0);

    // As Undo takes it back out of the trash.
    let restore = json!({ "op_id": op_id(2), "op": "asset.restore", "args": { "assets": [shown[2]] } });
    looking.post("/api/v1/libraries/family/batch", restore);
    until("the group to come back", || looking.get(LIST)["total"] == 1);
    for narrowed in ["", "?only=kept_before"] {
        let page = looking.get(&format!("{LIST}{narrowed}"));
        assert_eq!(
            (&page["total"], &page["less_certain"]["kept_before"]),
            (&json!(1), &json!(1)),
            "{page}"
        );
        let group = &groups(&page)[0];
        assert_eq!(group["less_certain"], json!(["kept_before"]));
        assert!(group["decided"].as_u64().unwrap() > 0);
        let photo = |id: &str| {
            group["photos"]
                .as_array()
                .unwrap()
                .iter()
                .find(|p| p["asset_id"] == *id)
                .unwrap()
        };
        assert_eq!(photo(&shown[0])["kept_with"], json!([shown[1]]));
        assert!(photo(&shown[2]).get("kept_with").is_none());
    }
    assert_eq!(looking.get(&format!("{LIST}?only=raw_pair"))["total"], 0);
}

#[test]
fn the_answer_names_the_decision_it_recorded() {
    let cli = library_of(&pairs(2));
    let looking = Looking::new(&cli);
    let page = looking.looked("family");
    let request = vec![settle(&groups(&page)[0], 1, 2), settle(&groups(&page)[1], 2, 1)];
    let answer = looking.keep(request.clone());
    let named = answer[0]["distinct_id"].as_str().unwrap();
    assert!(cli.journal_of("family").contains(named));
    assert_eq!(answer[1], json!({ "op_id": op_id(2), "kept": true }));
    assert_eq!(looking.keep(request), answer);
}

#[test]
fn a_refused_group_does_not_stop_the_writer() {
    let cli = library_of(&pairs(2));
    let looking = Looking::new(&cli);
    let page = looking.looked("family");
    let unknown = json!({ "op_id": op_id(1), "keep": ["01JDXV0000000000000000ZZZZ"], "trash": [], "merge": true, "decided": 0 });
    let answer = looking.keep(vec![unknown, settle(&groups(&page)[0], 2, 1)]);
    assert_eq!(answer[0]["kept"], false);
    assert!(answer[0]["why"].is_string(), "{answer:?}");
    assert_eq!(answer[1]["kept"], true, "{answer:?}");
    assert_eq!(looking.keep(vec![settle(&groups(&page)[1], 3, 1)])[0]["kept"], true);

    let good = settle(&groups(&page)[0], 4, 1);
    let bad_id = json!({ "op_id": "x", "keep": [], "trash": [], "merge": true, "decided": 0 });
    for body in [
        json!({ "groups": [] }),
        json!({ "groups": [good.clone(), bad_id] }),
        json!({ "groups": vec![good; 201] }),
    ] {
        let reply = looking
            .server
            .post(&format!("{LIST}/keep"), &body.to_string(), &[("Cookie", &looking.cookie)]);
        assert_eq!(reply.status, 400, "{}", String::from_utf8_lossy(&reply.body));
    }
}

#[test]
fn a_reader_sees_no_groups() {
    let cli = library_of(&pairs(1));
    let looking = Looking::new(&cli);
    looking.looked("family");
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
    let list = looking.server.request(LIST, &[("Cookie", &ben)]);
    assert_eq!(list.status, 403, "{}", String::from_utf8_lossy(&list.body));
    assert!(list.json().get("groups").is_none());
}

/// Every file of a folder with its size, time and bytes.
fn snapshot(root: &Path) -> Vec<(PathBuf, u64, SystemTime, Vec<u8>)> {
    let mut files: Vec<_> = std::fs::read_dir(root)
        .unwrap()
        .map(|entry| {
            let path = entry.unwrap().path();
            let meta = std::fs::metadata(&path).unwrap();
            let bytes = std::fs::read(&path).unwrap();
            (path, meta.len(), meta.modified().unwrap(), bytes)
        })
        .collect();
    files.sort();
    files
}

/// The external library `trips` of one picture and its smaller copy, beside `family`.
fn with_external(family: &[Vec<u8>]) -> (Cli, PathBuf) {
    let cli = library_of(family);
    let folder = cli.dir.path().join("trips");
    std::fs::create_dir(&folder).unwrap();
    std::fs::write(folder.join("large.png"), png(9, 640, 480)).unwrap();
    std::fs::write(folder.join("small.png"), png(9, 320, 240)).unwrap();
    cli.run(&["library", "create", "trips", "--external", folder.to_str().unwrap()])
        .ok();
    cli.run(&["scan", "--library", "trips"]).ok();
    (cli, folder)
}

#[test]
fn a_file_of_an_external_library_is_untouched() {
    let (cli, folder) = with_external(&pairs(1));
    let before = snapshot(&folder);
    let looking = Looking::new(&cli);
    let page = looking.looked("trips");
    assert_eq!((page["total"].as_u64(), page["external"].as_bool()), (Some(1), Some(true)));
    let keep = json!({ "groups": [settle(&groups(&page)[0], 1, 1)] });
    let answer = looking.post("/api/v1/libraries/trips/similar/keep", keep);
    assert_eq!(answer["groups"][0]["kept"], true, "{answer}");
    assert_eq!(looking.get("/api/v1/libraries/trips/similar")["total"], 0);
    assert_eq!(snapshot(&folder), before);
}

#[test]
fn the_space_to_be_freed_leaves_external_files_out() {
    let (cli, _folder) = with_external(&pairs(1));
    let looking = Looking::new(&cli);
    for (slug, external) in [("family", false), ("trips", true)] {
        let page = looking.looked(slug);
        assert_eq!(page["external"], external);
        let found = looking.get(&format!("/api/v1/libraries/{slug}/similar/state"))["found"].clone();
        assert_eq!(found["copies"], 1, "{slug}: {found}");
        assert_eq!(found["bytes"].as_u64().unwrap() == 0, external, "{slug}: {found}");
    }
}

#[test]
fn a_settled_group_is_not_in_the_next_list() {
    let cli = library_of(&pairs(3));
    let looking = Looking::new(&cli);
    let page = looking.looked("family");
    assert_eq!(page["total"], 3);
    let settled = groups(&page)[1].clone();
    looking.keep(vec![settle(&settled, 1, 1)]);
    // At once: the groups the thread published may still hold it.
    let next = looking.get(LIST);
    assert_eq!(next["total"], 2);
    let mut left = group_ids(&page);
    left.remove(1);
    assert_eq!(group_ids(&next), left);
}

#[test]
fn pages_neither_repeat_nor_lose_a_group_while_others_are_settled() {
    let cli = library_of(&pairs(5));
    let looking = Looking::new(&cli);
    let all = group_ids(&looking.looked("family"));
    assert_eq!(all.len(), 5);

    let first = looking.get(&format!("{LIST}?limit=2"));
    assert_eq!((group_ids(&first), first["total"].as_u64()), (all[..2].to_vec(), Some(5)));
    // One of the page read, and the one the next page begins after.
    looking.keep(vec![settle(&groups(&first)[0], 1, 1), settle(&groups(&first)[1], 2, 2)]);
    let next = first["next"].as_str().unwrap();
    let second = looking.get(&format!("{LIST}?limit=2&after={next}"));
    assert_eq!((group_ids(&second), second["total"].as_u64()), (all[2..4].to_vec(), Some(3)));
    let next = second["next"].as_str().unwrap();
    let third = looking.get(&format!("{LIST}?limit=2&after={next}"));
    assert_eq!(group_ids(&third), all[4..].to_vec());
    assert!(third.get("next").is_none(), "{third}");

    assert_eq!(groups(&looking.get(&format!("{LIST}?limit=0"))).len(), 1);
    for query in ["kind=x", "only=x", "after=x"] {
        let reply = looking
            .server
            .request(&format!("{LIST}?{query}"), &[("Cookie", &looking.cookie)]);
        assert_eq!(reply.status, 400, "{query}");
    }
}

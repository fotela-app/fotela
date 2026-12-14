//! `GET /api/admin/folders`, the page's folder browser, asked of the real binary: what it lists,
//! and that only an administrator may ask.

use crate::common;

use common::*;
use serde_json::json;
use std::ffi::OsStr;

const PASSWORD: &str = "correct horse";
const TUNED: &str = "durable=0,password_memory_kib=64,password_passes=1";

fn query(path: &std::path::Path) -> String {
    let mut encoded = String::new();
    for byte in path.to_str().unwrap().bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'/' => encoded.push(byte as char),
            _ => encoded.push_str(&format!("%{byte:02X}")),
        }
    }
    format!("/api/admin/folders?path={encoded}")
}

#[test]
fn an_administrator_sees_the_subfolders_of_a_folder_on_the_server_and_no_one_else_does() {
    let cli = Cli::new();
    let place = cli.dir.path().join("Photo place");
    for sub in ["2024", "Ältere Fotos", ".cache"] {
        std::fs::create_dir_all(place.join(sub)).unwrap();
    }
    std::fs::write(place.join("note.txt"), b"x").unwrap();
    let server = Server::start_plain_args(&cli, &[], &[("FOTELA_DEBUG_TUNING", OsStr::new(TUNED))]).0;
    let admin = server.setup("anna", "Anna", PASSWORD);
    let cookie = [("Cookie", admin.as_str())];

    let listed = server.request(&query(&place), &cookie);
    assert_eq!(listed.status, 200, "{}", String::from_utf8_lossy(&listed.body));
    let listed = listed.json();
    assert_eq!(listed["path"], json!(place.to_str().unwrap()));
    assert_eq!(listed["parent"], json!(cli.dir.path().to_str().unwrap()));
    assert_eq!(
        listed["folders"],
        json!([
            { "name": "2024", "path": place.join("2024").to_str().unwrap() },
            { "name": "Ältere Fotos", "path": place.join("Ältere Fotos").to_str().unwrap() },
        ])
    );
    assert_eq!(
        (listed["truncated"].clone(), listed["problem"].clone()),
        (json!(false), json!(null))
    );
    assert!(!listed["roots"].as_array().unwrap().is_empty());

    // A folder that is not there: the nearest one above it.
    let gone = server.request(&query(&place.join("gone").join("deeper")), &cookie).json();
    assert_eq!(gone["path"], json!(place.to_str().unwrap()));
    // No path: somewhere to start.
    let start = server.request("/api/admin/folders", &cookie);
    assert_eq!(start.status, 200);
    assert!(std::path::Path::new(start.json()["path"].as_str().unwrap()).is_absolute());
    assert_eq!(server.request("/api/admin/folders?path=relative/folder", &cookie).status, 400);
    assert_eq!(server.request("/api/admin/folders?dir=/", &cookie).status, 400);

    let member = json!({ "login": "ben", "name": "Ben", "password": PASSWORD, "role": "member" }).to_string();
    assert_eq!(server.post("/api/v1/accounts", &member, &cookie).status, 201);
    let ben = server.login("ben", PASSWORD);
    assert_eq!(server.request(&query(&place), &[("Cookie", ben.as_str())]).status, 403);
    assert_eq!(server.request(&query(&place), &[]).status, 401);
}

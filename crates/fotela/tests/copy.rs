//! The full-size JPEG copy of a HEIC or DNG photo, as the server answers it.

use crate::common;
use common::*;
use fotela_media::testkit::{JpegSpec, display_p3_heic, raw_dng};

#[test]
fn a_jpeg_or_a_video_has_no_copy() {
    let cli = Cli::new();
    cli.import().ok();
    let server = Server::start(&cli);
    let timeline = server.get("/api/v1/libraries/family/timeline?limit=100").json();
    let items = timeline["items"].as_array().unwrap();
    let mut checked = 0;
    for item in items {
        let mime = item["mime"].as_str().unwrap();
        if mime != "image/jpeg" && !mime.starts_with("video/") {
            continue;
        }
        let id = item["id"].as_str().unwrap();
        let detail = server.get(&format!("/api/v1/assets/{id}")).json();
        assert!(detail.get("copy").is_none(), "{detail}");
        let reply = server.get(&format!("/api/v1/assets/{id}/jpeg"));
        assert_eq!(reply.status, 404, "{mime}");
        checked += 1;
    }
    assert!(checked > 0);
    assert!(cli.files("derived").is_empty());
}

#[test]
fn a_heic_copy_is_named_after_the_original() {
    let cli = Cli::new();
    cli.write("holiday.HEIC", display_p3_heic());
    cli.import().ok();
    let server = Server::start(&cli);
    let undated = server.get("/api/v1/libraries/family/timeline?undated=1").json();
    let found: Vec<&serde_json::Value> = undated["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|i| i["name"] == "holiday.HEIC")
        .collect();
    assert_eq!(found.len(), 1, "{undated}");
    let item = found[0];
    if item["thumb"].as_bool() != Some(true) {
        println!("no working HEIC decoder installed: NOT TESTED");
        return;
    }
    let id = item["id"].as_str().unwrap();
    let detail = server.get(&format!("/api/v1/assets/{id}")).json();
    assert_eq!(detail["copy"], true, "{detail}");
    let before = cli.files("derived");
    let reply = server.get(&format!("/api/v1/assets/{id}/jpeg"));
    assert_eq!(reply.status, 200);
    assert_eq!(reply.header("content-type"), Some("image/jpeg"));
    assert_eq!(reply.header("cache-control"), Some("no-store"));
    let disposition = reply.header("content-disposition").unwrap();
    assert!(disposition.starts_with("attachment;"), "{disposition}");
    assert!(disposition.contains("filename=\"holiday.jpg\""), "{disposition}");
    assert_eq!(&reply.body[..2], [0xFF, 0xD8]);
    assert_eq!(cli.files("derived"), before, "the copy was stored");
}

#[test]
fn a_dng_copy_is_served_upright_and_not_kept() {
    let cli = Cli::new();
    cli.write(
        "raw/turned.dng",
        &raw_dng(&JpegSpec {
            date_time_original: Some("2022:05:01 10:00:00"),
            orientation: Some(6),
            payload: b"turned dng",
            ..Default::default()
        }),
    );
    cli.import().ok();
    let server = Server::start(&cli);
    let item = item_named(&server, "turned.dng");
    let id = item["id"].as_str().unwrap();
    if item["thumb"].as_bool() != Some(true) {
        println!("no RAW helper beside the fotela binary: NOT TESTED");
        assert_ne!(
            std::env::var("FOTELA_TEST_RAW").as_deref(),
            Ok("works"),
            "FOTELA_TEST_RAW=works but there is no working RAW helper"
        );
        assert_eq!(server.get(&format!("/api/v1/assets/{id}/jpeg")).status, 404);
        return;
    }
    let reply = server.get(&format!("/api/v1/assets/{id}/jpeg"));
    assert_eq!(reply.status, 200);
    assert_eq!(jpeg_size(&reply.body), (80, 120));
    assert!(cli.files("derived").is_empty(), "{:?}", cli.files("derived"));
}

//! `GET /o/<asset_id>?role=`: a named file of an asset, under the rules the primary is served under.

use crate::common;
use common::*;
use fotela_media::testkit::{MovSpec, mov};

fn video_bytes() -> Vec<u8> {
    mov(&MovSpec {
        duration_ms: 2500,
        payload: b"live video",
        ..Default::default()
    })
}

fn live_photo() -> (Cli, String) {
    let cli = Cli::new();
    cli.import().ok();
    let server = Server::start(&cli);
    let id = item_named(&server, "IMG_1.HEIC")["id"].as_str().unwrap().to_owned();
    drop(server);
    (cli, id)
}

#[test]
fn the_video_half_of_a_live_photo_arrives_byte_for_byte() {
    let (cli, id) = live_photo();
    let server = Server::start(&cli);
    let bytes = video_bytes();
    let reply = server.get(&format!("/o/{id}?role=live_video"));
    assert_eq!(reply.status, 200);
    assert!(reply.body == bytes, "the bytes as stored");
    assert_eq!(reply.header("content-type"), Some("video/quicktime"));
    assert_eq!(reply.header("content-length"), Some(bytes.len().to_string().as_str()));
    assert_eq!(reply.header("accept-ranges"), Some("bytes"));
    assert_eq!(reply.header("cache-control"), Some("private, no-cache"));
    let expected = format!("\"{}\"", blake3::hash(&bytes).to_hex());
    assert_eq!(reply.header("etag"), Some(expected.as_str()));
    let primary = server.get(&format!("/o/{id}"));
    assert_ne!(reply.header("etag"), primary.header("etag"));
}

#[test]
fn a_byte_range_of_the_video_half_is_answered_with_those_bytes() {
    let (cli, id) = live_photo();
    let server = Server::start(&cli);
    let bytes = video_bytes();
    let reply = server.request(&format!("/o/{id}?role=live_video"), &[("Range", "bytes=10-19")]);
    assert_eq!(reply.status, 206);
    assert_eq!(
        reply.header("content-range"),
        Some(format!("bytes 10-19/{}", bytes.len()).as_str())
    );
    assert!(reply.body == bytes[10..20], "those ten bytes");
}

#[test]
fn asking_for_the_primary_by_name_is_the_same_as_not_asking() {
    let (cli, id) = live_photo();
    let server = Server::start(&cli);
    let plain = server.get(&format!("/o/{id}"));
    let named = server.get(&format!("/o/{id}?role=primary"));
    assert_eq!(named.status, 200);
    assert!(named.body == plain.body);
    assert_eq!(named.header("etag"), plain.header("etag"));
}

#[test]
fn a_role_the_asset_does_not_have_is_404_and_not_stored() {
    let (cli, id) = live_photo();
    let server = Server::start(&cli);
    let photo = item_named(&server, "p0.jpg")["id"].as_str().unwrap().to_owned();
    for path in [
        format!("/o/{photo}?role=live_video"),
        format!("/o/{id}?role=raw"),
        format!("/o/{id}?role="),
    ] {
        let reply = server.get(&path);
        assert_eq!(reply.status, 404, "{path}");
        assert_eq!(reply.header("cache-control"), Some("no-store"), "{path}");
    }
}

#[test]
fn the_video_half_keeps_the_name_it_was_imported_under() {
    let (cli, id) = live_photo();
    let server = Server::start(&cli);
    let reply = server.get(&format!("/o/{id}?role=live_video"));
    assert!(
        reply.header("content-disposition").is_some_and(|d| d.contains("IMG_1.MOV")),
        "{:?}",
        reply.header("content-disposition")
    );
}

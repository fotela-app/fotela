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

#[test]
fn a_file_of_an_asset_is_served_by_its_role_as_the_primary_is_and_a_role_it_does_not_have_is_404() {
    let cli = Cli::new();
    cli.import().ok();
    let server = Server::start(&cli);
    let id = item_named(&server, "IMG_1.HEIC")["id"].as_str().unwrap().to_owned();
    let bytes = video_bytes();
    let primary = server.get(&format!("/o/{id}"));

    // The video half of a Live Photo, byte for byte and under the name it was imported under.
    let path = format!("/o/{id}?role=live_video");
    let video = server.get(&path);
    assert_eq!(video.status, 200, "the video half");
    assert!(video.body == bytes, "the video half: the bytes as stored");
    assert_eq!(video.header("content-type"), Some("video/quicktime"), "the video half");
    assert_eq!(
        video.header("content-length"),
        Some(bytes.len().to_string().as_str()),
        "the video half"
    );
    assert_eq!(video.header("accept-ranges"), Some("bytes"), "the video half");
    assert_eq!(video.header("cache-control"), Some("private, no-cache"), "the video half");
    let expected = format!("\"{}\"", blake3::hash(&bytes).to_hex());
    assert_eq!(video.header("etag"), Some(expected.as_str()), "the video half");
    assert_ne!(
        video.header("etag"),
        primary.header("etag"),
        "the video half is not the primary"
    );
    let named = video.header("content-disposition");
    assert!(named.is_some_and(|d| d.contains("IMG_1.MOV")), "the video half: {named:?}");

    // Ten bytes of it.
    let part = server.request(&path, &[("Range", "bytes=10-19")]);
    assert_eq!(part.status, 206, "a range of the video half");
    assert_eq!(
        part.header("content-range"),
        Some(format!("bytes 10-19/{}", bytes.len()).as_str()),
        "a range of the video half"
    );
    assert!(part.body == bytes[10..20], "a range of the video half: those ten bytes");

    // Asking for the primary by name is the same as not asking.
    let by_name = server.get(&format!("/o/{id}?role=primary"));
    assert_eq!(by_name.status, 200, "the primary by name");
    assert!(by_name.body == primary.body, "the primary by name");
    assert_eq!(by_name.header("etag"), primary.header("etag"), "the primary by name");

    // A role the asset does not have is 404 and not stored.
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

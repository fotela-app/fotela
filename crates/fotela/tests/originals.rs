//! `GET /o/<asset_id>`: the original as stored, in whole or in part.

use crate::common;
use common::*;
use fotela_media::testkit::{CLIP_QUARTERS_SIDEWAYS, JpegSpec, photo_jpeg};

/// A photo with a name outside ASCII, a video, plus the standard twelve
/// assets of `Cli::new()`.
fn library() -> (Cli, Vec<u8>, Vec<u8>) {
    let cli = Cli::new();
    let photo = photo_jpeg(
        &JpegSpec {
            date_time_original: Some("2021:03:01 10:00:00"),
            payload: b"family",
            ..Default::default()
        },
        400,
        200,
    );
    let clip = CLIP_QUARTERS_SIDEWAYS.bytes.to_vec();
    cli.write("全家福 2019.jpg", &photo);
    cli.write("clip.mov", &clip);
    cli.import().ok();
    (cli, photo, clip)
}

/// The id of the asset called `name`; a clip without a date is on the
/// undated timeline, which `item_named` does not look at.
fn id_of(server: &Server, name: &str) -> String {
    if name == "clip.mov" {
        let undated = server.get("/api/v1/libraries/family/timeline?undated=1&limit=100").json();
        let found: Vec<&serde_json::Value> = undated["items"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|i| i["name"] == name)
            .collect();
        assert_eq!(found.len(), 1, "{name} in {undated}");
        return found[0]["id"].as_str().unwrap().to_owned();
    }
    item_named(server, name)["id"].as_str().unwrap().to_owned()
}

#[test]
fn an_original_arrives_byte_for_byte_with_its_type_and_length() {
    let (cli, photo, clip) = library();
    let server = Server::start(&cli);
    for (name, bytes, mime) in [
        ("全家福 2019.jpg", &photo, "image/jpeg"),
        ("clip.mov", &clip, "video/quicktime"),
    ] {
        let reply = server.get(&format!("/o/{}", id_of(&server, name)));
        assert_eq!(reply.status, 200, "{name}");
        assert!(&reply.body == bytes, "{name}: the bytes as stored");
        assert_eq!(reply.header("content-type"), Some(mime));
        assert_eq!(reply.header("content-length"), Some(bytes.len().to_string().as_str()));
        assert_eq!(reply.header("accept-ranges"), Some("bytes"));
        assert_eq!(reply.header("cache-control"), Some("private, no-cache"));
        let etag = reply.header("etag").expect("an etag");
        assert!(etag.len() > 2 && etag.starts_with('"') && etag.ends_with('"'), "{etag}");
    }
}

#[test]
fn a_byte_range_is_answered_with_exactly_those_bytes() {
    let (cli, _, clip) = library();
    let server = Server::start(&cli);
    let path = format!("/o/{}", id_of(&server, "clip.mov"));
    let l = clip.len();

    let part = server.request(&path, &[("Range", "bytes=100-199")]);
    assert_eq!(part.status, 206);
    assert_eq!(part.header("content-range"), Some(format!("bytes 100-199/{l}").as_str()));
    assert_eq!(part.header("content-length"), Some("100"));
    assert!(part.body == clip[100..200]);

    let tail = server.request(&path, &[("Range", &format!("bytes={}-", l - 100))]);
    assert_eq!(tail.status, 206);
    assert!(tail.body == clip[l - 100..]);

    let last = server.request(&path, &[("Range", "bytes=-50")]);
    assert_eq!(last.status, 206);
    assert_eq!(
        last.header("content-range"),
        Some(format!("bytes {}-{}/{l}", l - 50, l - 1).as_str())
    );
    assert!(last.body == clip[l - 50..]);

    let long = server.request(&path, &[("Range", "bytes=100-99999999")]);
    assert_eq!(long.status, 206);
    assert_eq!(
        long.header("content-range"),
        Some(format!("bytes 100-{}/{l}", l - 1).as_str())
    );
    assert!(long.body == clip[100..]);
}

#[test]
fn a_range_past_the_end_is_416_with_the_length() {
    let (cli, _, clip) = library();
    let server = Server::start(&cli);
    let path = format!("/o/{}", id_of(&server, "clip.mov"));
    let reply = server.request(&path, &[("Range", &format!("bytes={}-", clip.len()))]);
    assert_eq!(reply.status, 416);
    assert_eq!(
        reply.header("content-range"),
        Some(format!("bytes */{}", clip.len()).as_str())
    );
    assert!(reply.body.is_empty());
}

#[test]
fn a_range_that_is_not_understood_gets_the_whole_file() {
    let (cli, _, clip) = library();
    let server = Server::start(&cli);
    let path = format!("/o/{}", id_of(&server, "clip.mov"));
    for range in ["bytes=0-9,20-29", "lines=1-2", "bytes=abc"] {
        let reply = server.request(&path, &[("Range", range)]);
        assert_eq!(reply.status, 200, "{range}");
        assert!(reply.body == clip, "{range}");
    }
}

#[test]
fn a_matching_etag_is_answered_304() {
    let (cli, _, clip) = library();
    let server = Server::start(&cli);
    let path = format!("/o/{}", id_of(&server, "clip.mov"));
    let etag = server.get(&path).header("etag").unwrap().to_owned();

    let same = server.request(&path, &[("If-None-Match", &etag)]);
    assert_eq!(same.status, 304);
    assert!(same.body.is_empty());
    assert_eq!(same.header("etag"), Some(etag.as_str()));

    let other = server.request(&path, &[("If-None-Match", "\"other\"")]);
    assert_eq!(other.status, 200);
    assert!(other.body == clip);
}

#[test]
fn if_range_serves_a_part_only_for_the_same_content() {
    let (cli, _, clip) = library();
    let server = Server::start(&cli);
    let path = format!("/o/{}", id_of(&server, "clip.mov"));
    let etag = server.get(&path).header("etag").unwrap().to_owned();

    let same = server.request(&path, &[("Range", "bytes=0-9"), ("If-Range", &etag)]);
    assert_eq!(same.status, 206);
    assert!(same.body == clip[..10]);

    for validator in ["\"other\"", "Wed, 21 Oct 2015 07:28:00 GMT"] {
        let whole = server.request(&path, &[("Range", "bytes=0-9"), ("If-Range", validator)]);
        assert_eq!(whole.status, 200, "{validator}");
        assert!(whole.body == clip, "{validator}");
    }
}

#[test]
fn head_has_the_headers_and_no_body() {
    let (cli, _, clip) = library();
    let server = Server::start(&cli);
    let path = format!("/o/{}", id_of(&server, "clip.mov"));
    let get = server.get(&path);
    let head = server.head(&path, &[]);
    assert_eq!(head.status, 200);
    assert_eq!(head.header("content-length"), Some(clip.len().to_string().as_str()));
    assert_eq!(head.header("content-type"), get.header("content-type"));
    assert_eq!(head.header("etag"), get.header("etag"));
    assert!(head.body.is_empty());
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            out.push(u8::from_str_radix(&text[i + 1..i + 3], 16).unwrap());
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).unwrap()
}

#[test]
fn the_saved_name_is_the_imported_name_also_outside_ascii() {
    let (cli, _, _) = library();
    let server = Server::start(&cli);
    let reply = server.get(&format!("/o/{}", id_of(&server, "全家福 2019.jpg")));
    let value = reply.header("content-disposition").unwrap();
    assert_eq!(
        value,
        "inline; filename=\"___ 2019.jpg\"; filename*=UTF-8''%E5%85%A8%E5%AE%B6%E7%A6%8F%202019.jpg"
    );
    let encoded = value.split("filename*=UTF-8''").nth(1).unwrap();
    assert_eq!(percent_decode(encoded), "全家福 2019.jpg");
}

#[test]
fn an_unknown_or_trashed_asset_is_404_and_not_stored() {
    let (cli, _, _) = library();
    let id;
    {
        let server = Server::start(&cli);
        id = id_of(&server, "全家福 2019.jpg");
        for path in ["/o/01JNOTANASSET000000000000", "/o/..%2Fmeta"] {
            let reply = server.get(path);
            assert_eq!(reply.status, 404, "{path}");
            assert_eq!(reply.header("cache-control"), Some("no-store"), "{path}");
        }
        assert_eq!(server.get("/o/").status, 404);
    }
    cli.run(&[
        "debug",
        "op",
        "--library",
        "family",
        "asset.trash",
        &format!("{{\"assets\":[\"{id}\"]}}"),
    ])
    .ok();
    let server = Server::start(&cli);
    let reply = server.get(&format!("/o/{id}"));
    assert_eq!(reply.status, 404);
    assert_eq!(reply.header("cache-control"), Some("no-store"));
}

#[test]
fn an_original_is_refused_to_a_foreign_host() {
    let (cli, _, _) = library();
    let server = Server::start(&cli);
    let id = id_of(&server, "全家福 2019.jpg");
    let port = server.addr.rsplit(':').next().unwrap();
    let reply = server.request(&format!("/o/{id}"), &[("Host", &format!("photos.example:{port}"))]);
    assert_eq!(reply.status, 403);
    assert!(!reply.body.windows(6).any(|w| w == b"family"));
    assert!(reply.body.len() < 200);
}

#[test]
fn every_answer_carries_the_policy_with_media_from_this_server_only() {
    let (cli, _, _) = library();
    let server = Server::start(&cli);
    let path = format!("/o/{}", id_of(&server, "clip.mov"));
    let etag = server.get(&path).header("etag").unwrap().to_owned();
    let replies = [
        (200, server.get(&path)),
        (206, server.request(&path, &[("Range", "bytes=0-9")])),
        (304, server.request(&path, &[("If-None-Match", &etag)])),
        (404, server.get("/o/01JNOTANASSET000000000000")),
    ];
    for (status, reply) in replies {
        assert_eq!(reply.status, status);
        let policy = reply.header("content-security-policy").expect("a policy");
        assert!(
            policy.contains("media-src 'self'") && policy.contains("default-src 'none'"),
            "{status}: {policy}"
        );
        assert_eq!(reply.header("x-content-type-options"), Some("nosniff"), "{status}");
    }
}

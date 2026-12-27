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
fn an_original_is_served_as_stored_whole_or_in_part_under_its_imported_name_and_to_this_computer_only() {
    let (cli, photo, clip) = library();
    let server = Server::start(&cli);
    let photo_path = format!("/o/{}", id_of(&server, "全家福 2019.jpg"));
    let path = format!("/o/{}", id_of(&server, "clip.mov"));

    // Whole, with its type and length.
    for (name, path, bytes, mime) in [
        ("the photo", &photo_path, &photo, "image/jpeg"),
        ("the clip", &path, &clip, "video/quicktime"),
    ] {
        let reply = server.get(path);
        assert_eq!(reply.status, 200, "{name}");
        assert!(&reply.body == bytes, "{name}: the bytes as stored");
        assert_eq!(reply.header("content-type"), Some(mime), "{name}");
        assert_eq!(
            reply.header("content-length"),
            Some(bytes.len().to_string().as_str()),
            "{name}"
        );
        assert_eq!(reply.header("accept-ranges"), Some("bytes"), "{name}");
        assert_eq!(reply.header("cache-control"), Some("private, no-cache"), "{name}");
        let etag = reply.header("etag").expect("an etag");
        assert!(
            etag.len() > 2 && etag.starts_with('"') && etag.ends_with('"'),
            "{name}: {etag}"
        );
    }
    let l = clip.len();
    let whole = server.get(&path);
    let etag = whole.header("etag").unwrap().to_owned();

    // A range is answered with exactly those bytes.
    for (range, from, to) in [
        ("bytes=100-199".to_owned(), 100, 200),
        (format!("bytes={}-", l - 100), l - 100, l),
        ("bytes=-50".to_owned(), l - 50, l),
        ("bytes=100-99999999".to_owned(), 100, l),
    ] {
        let part = server.request(&path, &[("Range", &range)]);
        assert_eq!(part.status, 206, "{range}");
        let said = format!("bytes {from}-{}/{l}", to - 1);
        assert_eq!(part.header("content-range"), Some(said.as_str()), "{range}");
        assert_eq!(
            part.header("content-length"),
            Some((to - from).to_string().as_str()),
            "{range}"
        );
        assert!(part.body == clip[from..to], "{range}: other bytes");
    }

    // One past the end is 416 with the length.
    let past = server.request(&path, &[("Range", &format!("bytes={l}-"))]);
    assert_eq!(past.status, 416, "a range past the end");
    assert_eq!(
        past.header("content-range"),
        Some(format!("bytes */{l}").as_str()),
        "a range past the end"
    );
    assert!(past.body.is_empty(), "a range past the end");

    // One that is not understood gets the whole file.
    for range in ["bytes=0-9,20-29", "lines=1-2", "bytes=abc"] {
        let reply = server.request(&path, &[("Range", range)]);
        assert_eq!(reply.status, 200, "{range}");
        assert!(reply.body == clip, "{range}");
    }

    // A matching etag is answered 304.
    let same = server.request(&path, &[("If-None-Match", &etag)]);
    assert_eq!(same.status, 304, "the same etag");
    assert!(same.body.is_empty(), "the same etag");
    assert_eq!(same.header("etag"), Some(etag.as_str()), "the same etag");
    let other = server.request(&path, &[("If-None-Match", "\"other\"")]);
    assert_eq!(other.status, 200, "another etag");
    assert!(other.body == clip, "another etag");

    // `If-Range` gives a part of the same content only.
    let same = server.request(&path, &[("Range", "bytes=0-9"), ("If-Range", &etag)]);
    assert_eq!(same.status, 206, "If-Range with the same etag");
    assert!(same.body == clip[..10], "If-Range with the same etag");
    for validator in ["\"other\"", "Wed, 21 Oct 2015 07:28:00 GMT"] {
        let whole = server.request(&path, &[("Range", "bytes=0-9"), ("If-Range", validator)]);
        assert_eq!(whole.status, 200, "If-Range {validator}");
        assert!(whole.body == clip, "If-Range {validator}");
    }

    // HEAD has the headers and no body.
    let head = server.head(&path, &[]);
    assert_eq!(head.status, 200, "HEAD");
    assert_eq!(head.header("content-length"), Some(l.to_string().as_str()), "HEAD");
    assert_eq!(head.header("content-type"), whole.header("content-type"), "HEAD");
    assert_eq!(head.header("etag"), whole.header("etag"), "HEAD");
    assert!(head.body.is_empty(), "HEAD");

    // The name it is saved under is the imported one, also outside ASCII.
    let reply = server.get(&photo_path);
    let value = reply.header("content-disposition").unwrap();
    assert_eq!(
        value, "inline; filename=\"___ 2019.jpg\"; filename*=UTF-8''%E5%85%A8%E5%AE%B6%E7%A6%8F%202019.jpg",
        "the saved name"
    );
    let encoded = value.split("filename*=UTF-8''").nth(1).unwrap();
    assert_eq!(percent_decode(encoded), "全家福 2019.jpg", "the saved name");

    // Every answer carries the policy, with media from this server only.
    for (status, reply) in [
        (200, server.get(&path)),
        (206, server.request(&path, &[("Range", "bytes=0-9")])),
        (304, server.request(&path, &[("If-None-Match", &etag)])),
        (404, server.get("/o/01JNOTANASSET000000000000")),
    ] {
        assert_eq!(reply.status, status, "the policy");
        let policy = reply.header("content-security-policy").expect("a policy");
        assert!(
            policy.contains("media-src 'self'") && policy.contains("default-src 'none'"),
            "{status}: {policy}"
        );
        assert_eq!(reply.header("x-content-type-options"), Some("nosniff"), "{status}");
    }

    // A request that names another host gets nothing of it.
    let port = server.addr.rsplit(':').next().unwrap();
    let foreign = server.request(&photo_path, &[("Host", &format!("photos.example:{port}"))]);
    assert_eq!(foreign.status, 403, "a foreign host");
    assert!(!foreign.body.windows(6).any(|w| w == b"family"), "a foreign host");
    assert!(foreign.body.len() < 200, "a foreign host");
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

//! `fotela serve` as a browser meets it: the real binary, real sockets.

use crate::common;
use common::*;
use fotela_media::testkit::{JpegSpec, photo_jpeg, picture_png, raw_dng};

/// The standard twelve assets (none of which decode) plus three that do.
fn library() -> Cli {
    let cli = Cli::new();
    cli.write(
        "real/upright.jpg",
        &photo_jpeg(
            &JpegSpec {
                date_time_original: Some("2021:03:01 10:00:00"),
                payload: b"upright",
                ..Default::default()
            },
            400,
            200,
        ),
    );
    cli.write(
        "real/turned.jpg",
        &photo_jpeg(
            &JpegSpec {
                date_time_original: Some("2021:03:02 10:00:00"),
                orientation: Some(6),
                payload: b"turned",
                ..Default::default()
            },
            400,
            200,
        ),
    );
    cli.write("real/picture.png", &picture_png(b"picture", 300, 100));
    cli.import().ok();
    cli
}

#[test]
fn a_browser_session() {
    let cli = library();
    let server = Server::start(&cli);

    // The page; its files are in tests/page.rs.
    let page = server.get("/");
    assert_eq!(page.status, 200);
    assert_eq!(page.header("content-type"), Some("text/html; charset=utf-8"));
    let html = String::from_utf8(page.body.clone()).unwrap();
    assert!(
        !html.contains("<script>") && !html.contains("style="),
        "nothing inline: the policy forbids it"
    );
    let policy = page.header("content-security-policy").unwrap();
    assert!(
        policy.contains("default-src 'none'")
            && policy.contains("script-src 'self'")
            && policy.contains("media-src 'self'")
            && !policy.contains("unsafe-inline"),
        "{policy}"
    );
    assert_eq!(page.header("x-content-type-options"), Some("nosniff"));

    // Libraries.
    let libs = server.get("/api/v1/libraries");
    assert_eq!(libs.status, 200);
    assert_eq!(libs.header("cache-control"), Some("no-store"));
    let mut listed = libs.json();
    assert!(listed["libraries"][0].as_object_mut().unwrap().remove("library_id").is_some());
    assert_eq!(
        listed,
        serde_json::json!({ "libraries": [
            { "slug": "family", "name": "family", "level": "owner", "uploads": true, "dated": 13, "undated": 2, "trashed": 0 }
        ] })
    );

    // The timeline, page by page.
    let mut items = Vec::new();
    let mut path = "/api/v1/libraries/family/timeline?limit=5".to_owned();
    let mut pages = 0;
    loop {
        let page = server.get(&path).json();
        pages += 1;
        items.extend(page["items"].as_array().unwrap().iter().cloned());
        match page["next"].as_str() {
            Some(next) => path = format!("/api/v1/libraries/family/timeline?limit=5&after={next}"),
            None => break,
        }
    }
    assert_eq!((items.len(), pages), (13, 3));
    let captured: Vec<&str> = items.iter().map(|i| i["captured"].as_str().unwrap()).collect();
    assert_eq!(captured[0], "2021-03-02T10:00:00");
    assert!(captured.windows(2).all(|w| w[0] >= w[1]), "{captured:?}");
    let undated = server.get("/api/v1/libraries/family/timeline?undated=1").json();
    assert_eq!(undated["items"].as_array().unwrap().len(), 2);
    assert!(undated.get("next").is_none());

    // A thumbnail, at the address the timeline implies.
    let turned = &items[0];
    assert_eq!(
        (turned["name"].as_str(), turned["thumb"].as_bool()),
        (Some("turned.jpg"), Some(true))
    );
    let (id, version) = (turned["id"].as_str().unwrap(), turned["version"].as_str().unwrap());
    let thumb = server.get(&format!("/t/{id}/256?v={version}"));
    assert_eq!(thumb.status, 200);
    assert_eq!(thumb.header("content-type"), Some("image/jpeg"));
    assert_eq!(thumb.header("cache-control"), Some("private, max-age=31536000, immutable"));
    assert_eq!(jpeg_size(&thumb.body), (128, 256), "turned upright");
    let etag = thumb.header("etag").unwrap().to_owned();

    // Asked for again it is the same bytes, or nothing at all.
    let again = server.get(&format!("/t/{id}/256?v={version}"));
    assert!(again.body == thumb.body);
    let unchanged = server.request(&format!("/t/{id}/256?v={version}"), &[("If-None-Match", &etag)]);
    assert_eq!((unchanged.status, unchanged.body.len()), (304, 0));
    // Without the version in the address it must not be kept forever.
    assert_eq!(server.get(&format!("/t/{id}/256")).header("cache-control"), Some("no-cache"));
    assert_eq!(
        server.get(&format!("/t/{id}/256?v=stale")).header("cache-control"),
        Some("no-cache")
    );
    assert_eq!(jpeg_size(&server.get(&format!("/t/{id}/1440?v={version}")).body), (200, 400));

    // What has no thumbnail says so, and says not to remember that.
    let hollow = items.iter().find(|i| i["name"] == "p0.jpg").unwrap();
    for path in [
        format!("/t/{}/256", hollow["id"].as_str().unwrap()),
        format!("/t/{id}/999"),
        "/t/nobody/256".to_owned(),
    ] {
        let miss = server.get(&path);
        assert_eq!((miss.status, miss.header("cache-control")), (404, Some("no-store")), "{path}");
    }

    // Mistakes are the caller's, and nothing else is served.
    assert_eq!(server.get("/api/v1/libraries/nope/timeline").status, 400);
    assert_eq!(server.get("/api/v1/libraries/family/timeline?after=garbage").status, 400);
    for path in ["/nothing", "/t", "/originals/family", "/../instance.json", "/t/a/b/c"] {
        assert_eq!(server.get(path).status, 404, "{path}");
    }
}

#[test]
fn only_requests_addressed_to_localhost_are_answered() {
    let cli = library();
    let server = Server::start(&cli);
    let port = server.addr.rsplit(':').next().unwrap().to_owned();

    assert!(server.addr.starts_with("127.0.0.1:"), "{}", server.addr);
    for host in [format!("localhost:{port}"), format!("LOCALHOST:{port}"), server.addr.clone()] {
        assert_eq!(server.request("/api/v1/libraries", &[("Host", &host)]).status, 200, "{host}");
    }
    // A web page elsewhere that points its own name at 127.0.0.1.
    for host in [
        format!("photos.example:{port}"),
        "photos.example".to_owned(),
        "127.0.0.1".to_owned(),
        format!("127.0.0.1.example:{port}"),
        String::new(),
    ] {
        for path in ["/", "/api/v1/libraries", "/t/x/256"] {
            let reply = server.request(path, &[("Host", &host)]);
            assert_eq!(reply.status, 403, "{host:?} {path}");
            assert!(!String::from_utf8_lossy(&reply.body).contains("family"));
        }
    }
}

#[test]
fn serving_leaves_the_library_alone_and_keeps_writers_out() {
    let cli = library();
    let truth = |cli: &Cli| -> Vec<(String, Vec<u8>)> {
        ["originals", "meta"]
            .iter()
            .flat_map(|sub| {
                cli.files(sub)
                    .into_iter()
                    .map(move |f| (format!("{sub}/{f}"), std::fs::read(cli.data().join(sub).join(&f)).unwrap()))
            })
            .collect()
    };
    let before = truth(&cli);
    {
        let server = Server::start(&cli);
        for undated in [0, 1] {
            let page = server
                .get(&format!("/api/v1/libraries/family/timeline?undated={undated}"))
                .json();
            for item in page["items"].as_array().unwrap() {
                for edge in [256, 1440] {
                    server.get(&format!("/t/{}/{edge}", item["id"].as_str().unwrap()));
                }
            }
        }
        // Every other command is kept out, readers and writers alike.
        let status = cli.run(&["status"]);
        assert_eq!(status.code, 2, "{}", status.stderr);
        assert!(status.stderr.contains("in use"), "{}", status.stderr);
        let import = cli.import();
        assert_eq!(import.code, 2, "{}", import.stderr);
        assert!(import.stderr.contains("in use"), "{}", import.stderr);
    }
    assert!(truth(&cli) == before, "originals/ or meta/ changed");
    // Three pictures decode, at two sizes each.
    assert_eq!(cli.files("derived").len(), 6);
    let verify = cli.run(&["verify", "--full", "--json"]).ok().json();
    assert!(verify["errors"].as_array().unwrap().is_empty() && verify["warnings"].as_array().unwrap().is_empty());
    // Once the server is gone, writing works again.
    cli.import().ok();
}

#[test]
fn serve_rebuilds_a_missing_index_when_it_starts() {
    let cli = library();
    let count = |server: &Server| {
        server.get("/api/v1/libraries/family/timeline?limit=100").json()["items"]
            .as_array()
            .unwrap()
            .len()
    };
    let before = count(&Server::start(&cli));
    for f in cli.files("db") {
        std::fs::remove_file(cli.data().join("db").join(f)).unwrap();
    }
    let (server, lines) = Server::start_plain(&cli, &[]);
    assert!(lines.iter().any(|l| l.contains("rebuilding the index")), "{lines:?}");
    assert_eq!(count(&server), before);
}

#[test]
fn a_thumbnail_made_without_a_profile_capable_decoder_is_not_to_be_stored() {
    let cli = Cli::new();
    cli.write("p3.heic", fotela_media::testkit::display_p3_heic());
    cli.import().ok();
    let server = Server::start(&cli);

    let undated = server.get("/api/v1/libraries/family/timeline?undated=1").json();
    let items: Vec<&serde_json::Value> = undated["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|i| i["mime"] == "image/heic")
        .collect();
    assert_eq!(items.len(), 1);
    if items[0]["thumb"].as_bool() != Some(true) {
        println!("no working HEIC decoder installed: NOT TESTED");
        return;
    }
    let (id, version) = (items[0]["id"].as_str().unwrap(), items[0]["version"].as_str().unwrap());
    let path = format!("/t/{id}/256?v={version}");
    let thumb = server.get(&path);
    assert_eq!(thumb.status, 200);
    assert_eq!(thumb.header("content-type"), Some("image/jpeg"));
    // Which branch runs depends on the decoder the server found, and it may
    // find another one than this process would (one beside its own binary).
    // What holds either way: kept means cached and immutable, not kept means
    // neither.
    match thumb.header("cache-control") {
        Some("no-store") => {
            assert_eq!(thumb.header("etag"), None);
            let again = server.request(&path, &[("If-None-Match", &format!("\"{version}-256\""))]);
            assert_eq!(again.status, 200);
            assert!(again.body == thumb.body);
            assert!(cli.files("derived").is_empty(), "{:?}", cli.files("derived"));
            println!("exercised: provisional (no-store)");
        }
        Some("private, max-age=31536000, immutable") => {
            assert!(thumb.header("etag").is_some());
            assert!(!cli.files("derived").is_empty());
            println!("exercised: cached (immutable)");
        }
        other => panic!("unexpected cache-control {other:?}"),
    }
}

fn dng_library() -> Cli {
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
    let mut cut = raw_dng(&JpegSpec {
        date_time_original: Some("2022:05:02 10:00:00"),
        payload: b"cut dng",
        ..Default::default()
    });
    cut.truncate(cut.len() / 2);
    cli.write("raw/cut.dng", &cut);
    cli.write(
        "real/upright.jpg",
        &photo_jpeg(
            &JpegSpec {
                date_time_original: Some("2021:03:01 10:00:00"),
                payload: b"upright",
                ..Default::default()
            },
            400,
            200,
        ),
    );
    cli.import().ok();
    cli
}

/// `FOTELA_TEST_RAW=works` turns a missing helper from a skip into a failure.
fn raw_helper_missing(what: &str) {
    println!("{what}: NOT TESTED");
    assert_ne!(
        std::env::var("FOTELA_TEST_RAW").as_deref(),
        Ok("works"),
        "FOTELA_TEST_RAW=works but there is no working RAW helper"
    );
}

#[test]
fn a_dng_tile_is_served_as_a_cached_jpeg() {
    let cli = dng_library();
    let server = Server::start(&cli);
    let turned = item_named(&server, "turned.dng");
    if turned["thumb"].as_bool() != Some(true) {
        raw_helper_missing("no RAW helper beside the fotela binary");
        return;
    }
    let (id, version) = (turned["id"].as_str().unwrap(), turned["version"].as_str().unwrap());
    let small = server.get(&format!("/t/{id}/256?v={version}"));
    assert_eq!(small.status, 200);
    assert_eq!(small.header("content-type"), Some("image/jpeg"));
    assert_eq!(small.header("cache-control"), Some("private, max-age=31536000, immutable"));
    assert!(small.header("etag").is_some());
    assert_eq!(jpeg_size(&small.body), (80, 120));
    let large = server.get(&format!("/t/{id}/1440?v={version}"));
    assert_eq!(large.status, 200);
    assert_eq!(jpeg_size(&large.body), (80, 120));
    assert_eq!(cli.files("derived").len(), 2, "{:?}", cli.files("derived"));

    let again = server.get(&format!("/t/{id}/256?v={version}"));
    assert_eq!(again.status, 200);
    assert!(again.body == small.body);

    let cut = item_named(&server, "cut.dng");
    assert_eq!(cut["thumb"].as_bool(), Some(true));
    let missing = server.get(&format!("/t/{}/256", cut["id"].as_str().unwrap()));
    assert_eq!(missing.status, 404);
    assert_eq!(missing.header("cache-control"), Some("no-store"));
    assert_eq!(cli.files("derived").len(), 2, "{:?}", cli.files("derived"));

    let upright = item_named(&server, "upright.jpg");
    let ok = server.get(&format!("/t/{}/256", upright["id"].as_str().unwrap()));
    assert_eq!(ok.status, 200);
    println!("exercised: fotela-raw beside the binary");
}

#[test]
fn without_the_helper_a_dng_tile_is_404_and_not_stored_and_the_timeline_says_so() {
    let cli = dng_library();
    let empty = tempfile::tempdir().unwrap();
    let (server, lines) = Server::start_plain(&cli, &[("FOTELA_RAW_DIR", empty.path().as_os_str())]);
    assert!(
        lines.iter().any(|l| l.contains("DNG photos will show a placeholder")),
        "{lines:?}"
    );

    let turned = item_named(&server, "turned.dng");
    assert_eq!(turned["thumb"].as_bool(), Some(false));
    let id = turned["id"].as_str().unwrap();
    for size in [256, 1440] {
        let reply = server.get(&format!("/t/{id}/{size}"));
        assert_eq!(reply.status, 404, "{size}");
        assert_eq!(reply.header("cache-control"), Some("no-store"), "{size}");
    }
    assert!(cli.files("derived").is_empty(), "{:?}", cli.files("derived"));

    let upright = item_named(&server, "upright.jpg");
    let ok = server.get(&format!("/t/{}/256", upright["id"].as_str().unwrap()));
    assert_eq!(ok.status, 200);
    assert_eq!(cli.files("derived").len(), 1, "{:?}", cli.files("derived"));
}

#[test]
fn serve_says_at_start_which_raw_helper_it_uses() {
    let cli = dng_library();
    let (_server, lines) = Server::start_plain(&cli, &[]);
    if lines.iter().any(|l| l == "DNG photos are developed by fotela-raw (included)") {
        println!("exercised: included");
    } else {
        assert!(
            lines.iter().any(|l| l.contains("DNG photos will show a placeholder")),
            "{lines:?}"
        );
        raw_helper_missing("no RAW helper beside the fotela binary");
    }
    assert_eq!(lines.iter().filter(|l| l.starts_with("DNG photos")).count(), 1, "{lines:?}");
    assert_eq!(lines.iter().filter(|l| l.starts_with("HEIC photos")).count(), 1, "{lines:?}");
}

/// install.sh links `fotela` into a folder on `PATH`; macOS then reports the
/// link as the executable, and the helpers beside the real file must still be
/// found. The RAW helper is the one to ask: it is never looked for on `PATH`.
#[cfg(unix)]
#[test]
fn a_fotela_started_through_a_symbolic_link_finds_the_helper_beside_the_real_file() {
    use std::io::BufRead;
    let cli = dng_library();
    let real = std::path::Path::new(env!("CARGO_BIN_EXE_fotela"));
    if !real.with_file_name("fotela-raw").is_file() {
        raw_helper_missing("no RAW helper beside the fotela binary");
        return;
    }
    let link = cli.data().with_file_name("linked-fotela");
    std::os::unix::fs::symlink(real, &link).unwrap();
    let mut child = std::process::Command::new(&link)
        .args(["serve", "--port", "0"])
        .env("FOTELA_DATA", cli.data())
        .env_remove("FOTELA_RAW_DIR")
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let mut lines = Vec::new();
    for line in std::io::BufReader::new(child.stdout.take().unwrap()).lines() {
        let line = line.unwrap();
        if line.starts_with("serving at ") {
            break;
        }
        lines.push(line);
    }
    child.kill().unwrap();
    child.wait().unwrap();
    assert!(
        lines.iter().any(|l| l == "DNG photos are developed by fotela-raw (included)"),
        "{lines:?}"
    );
}

/// The id of the item called `name` on the undated timeline, where clips
/// without a capture date are; `item_named` only reads the dated one.
fn undated_item(server: &Server, name: &str) -> serde_json::Value {
    let undated = server.get("/api/v1/libraries/family/timeline?undated=1&limit=500").json();
    let found: Vec<&serde_json::Value> = undated["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|i| i["name"] == name)
        .collect();
    assert_eq!(found.len(), 1, "{name} in {undated}");
    found[0].clone()
}

/// `FOTELA_TEST_VIDEO=...=works` turns a missing decoder from a skip into a failure.
fn video_decoder_missing(what: &str) {
    println!("{what}: NOT TESTED");
    assert!(
        !std::env::var("FOTELA_TEST_VIDEO").unwrap_or_default().contains("=works"),
        "FOTELA_TEST_VIDEO says a decoder works but there is no working video decoder"
    );
}

fn video_library() -> (Cli, &'static [u8]) {
    let cli = Cli::new();
    let clip = fotela_media::testkit::CLIP_QUARTERS_SIDEWAYS.bytes;
    cli.write("clip.mov", clip);
    cli.write("hdr.mp4", fotela_media::testkit::CLIP_HLG.bytes);
    cli.import().ok();
    (cli, clip)
}

#[test]
fn a_video_tile_is_served_as_a_cached_jpeg() {
    let (cli, clip_bytes) = video_library();
    let server = Server::start(&cli);
    let clip = undated_item(&server, "clip.mov");
    if clip["thumb"].as_bool() != Some(true) {
        video_decoder_missing("no video decoder for the server");
        return;
    }
    let (id, version) = (clip["id"].as_str().unwrap(), clip["version"].as_str().unwrap());
    let small = server.get(&format!("/t/{id}/256?v={version}"));
    assert_eq!(small.status, 200);
    assert_eq!(small.header("content-type"), Some("image/jpeg"));
    assert_eq!(small.header("cache-control"), Some("private, max-age=31536000, immutable"));
    assert!(small.header("etag").is_some());
    assert_eq!(jpeg_size(&small.body), (64, 96));
    let large = server.get(&format!("/t/{id}/1440?v={version}"));
    assert_eq!(large.status, 200);
    assert_eq!(jpeg_size(&large.body), (64, 96));

    let again = server.get(&format!("/t/{id}/256?v={version}"));
    assert_eq!(again.status, 200);
    assert!(again.body == small.body);

    let hdr = undated_item(&server, "hdr.mp4");
    let refused = server.get(&format!("/t/{}/256", hdr["id"].as_str().unwrap()));
    assert_eq!(refused.status, 404);
    assert_eq!(refused.header("cache-control"), Some("no-store"));

    let original = server.get(&format!("/o/{id}"));
    assert_eq!(original.status, 200);
    assert!(original.body == clip_bytes);
    assert_eq!(cli.files("derived").len(), 2, "{:?}", cli.files("derived"));
    println!("exercised: a video decoder for the server");
}

#[test]
fn without_a_decoder_a_video_tile_is_404_and_not_stored_and_the_video_still_plays() {
    let (cli, clip_bytes) = video_library();
    let empty = tempfile::tempdir().unwrap();
    let (server, lines) = Server::start_plain(&cli, &[("FOTELA_VIDEO_DIR", empty.path().as_os_str())]);
    assert!(
        lines.iter().any(|l| l.contains("Video tiles will show a placeholder")),
        "{lines:?}"
    );

    let clip = undated_item(&server, "clip.mov");
    assert_eq!(clip["thumb"].as_bool(), Some(false));
    let id = clip["id"].as_str().unwrap();
    for size in [256, 1440] {
        let reply = server.get(&format!("/t/{id}/{size}"));
        assert_eq!(reply.status, 404, "{size}");
        assert_eq!(reply.header("cache-control"), Some("no-store"), "{size}");
    }
    assert!(cli.files("derived").is_empty(), "{:?}", cli.files("derived"));

    let part = server.request(&format!("/o/{id}"), &[("Range", "bytes=0-99")]);
    assert_eq!(part.status, 206);
    assert!(part.body == clip_bytes[..100]);
}

#[test]
fn serve_says_at_start_which_video_decoder_it_uses() {
    let (cli, _) = video_library();
    let (_server, lines) = Server::start_plain(&cli, &[]);
    let video: Vec<&String> = lines
        .iter()
        .filter(|l| l.starts_with("Video thumbnails are made by ") || l.starts_with("Video tiles will show a placeholder"))
        .collect();
    assert_eq!(video.len(), 1, "{lines:?}");
    println!("{}", video[0]);
    if video[0].starts_with("Video tiles") {
        video_decoder_missing("no video decoder for the server");
    }
    assert_eq!(lines.iter().filter(|l| l.starts_with("HEIC photos")).count(), 1, "{lines:?}");
    assert_eq!(lines.iter().filter(|l| l.starts_with("DNG photos")).count(), 1, "{lines:?}");
}

//! The first use of a freshly built binary, start to finish. CI runs this on
//! every platform, and once more against the release build.

mod common;
use common::*;
use fotela_media::testkit::{JpegSpec, photo_jpeg};

#[test]
fn the_built_binary_imports_verifies_rebuilds_and_serves() {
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
    let import = cli.import().ok();
    assert!(import.stdout.contains("14 files scanned: 13 new assets"), "{}", import.stdout);

    cli.run(&["verify", "--full"]).ok();
    let before = cli.run(&["debug", "dump"]).ok().stdout;
    for f in cli.files("db") {
        std::fs::remove_file(cli.data().join("db").join(f)).unwrap();
    }
    let rebuild = cli.run(&["rebuild"]).ok();
    assert!(rebuild.stdout.contains("family: 13 assets"), "{}", rebuild.stdout);
    assert_eq!(
        cli.run(&["debug", "dump"]).ok().stdout,
        before,
        "the rebuilt index equals the one import made"
    );
    cli.run(&["verify", "--full"]).ok();

    let server = Server::start(&cli);
    let libs = server.get("/api/v1/libraries");
    assert_eq!(libs.status, 200);
    assert_eq!(libs.json()["libraries"][0]["slug"], "family");

    let page = server.get("/api/v1/libraries/family/timeline?limit=5").json();
    let items = page["items"].as_array().unwrap();
    assert_eq!(items.len(), 5);
    assert_eq!(items[0]["name"], "upright.jpg");
    assert_eq!(items[0]["thumb"], true);

    let id = items[0]["id"].as_str().unwrap();
    let version = items[0]["version"].as_str().unwrap();
    let thumb = server.get(&format!("/t/{id}/256?v={version}"));
    assert_eq!(thumb.status, 200);
    assert_eq!(thumb.header("content-type"), Some("image/jpeg"));
    assert_eq!(jpeg_size(&thumb.body), (256, 128));

    drop(server);
    cli.run(&["verify", "--full"]).ok();
}

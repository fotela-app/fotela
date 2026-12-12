//! The folder `sample_photos` writes, imported and walked through the real binary and `fotela serve`:
//! every kind of file the page must show is on the timeline.

#[path = "../examples/sample_photos.rs"]
#[allow(dead_code, reason = "an example's `main` is not called from here")]
mod example;

use crate::common;
use common::*;

use std::collections::BTreeSet;

/// A data directory with the library `samples`, holding the samples imported as the page is walked over them:
/// `family` and `flagged` imported, then `takeout` applied.
fn samples_library() -> Cli {
    let cli = Cli {
        dir: tempfile::tempdir().unwrap(),
    };
    let samples = cli.dir.path().join("samples");
    example::write_all(&samples).unwrap();
    cli.run(&["init", cli.data().to_str().unwrap()]).ok();
    cli.run(&["library", "create", "samples"]).ok();
    for folder in ["family", "flagged"] {
        let path = samples.join(folder);
        let report = cli
            .run(&["import", path.to_str().unwrap(), "--library", "samples", "--json"])
            .ok()
            .json();
        assert!(report["failed"].as_array().unwrap().is_empty(), "{folder}: {report}");
    }
    cli.run(&[
        "takeout",
        samples.join("takeout").to_str().unwrap(),
        "--library",
        "samples",
        "--apply",
    ])
    .ok();
    cli
}

/// Every item of one whole timeline, page by page.
fn timeline(server: &Server, undated: bool) -> Vec<serde_json::Value> {
    let mut items = Vec::new();
    let mut after = String::new();
    loop {
        let page = server
            .get(&format!(
                "/api/v1/libraries/samples/timeline?undated={}&limit=500{after}",
                u8::from(undated)
            ))
            .json();
        items.extend(page["items"].as_array().unwrap().iter().cloned());
        match page["next"].as_str() {
            Some(next) => after = format!("&after={next}"),
            None => return items,
        }
    }
}

fn names(items: &[serde_json::Value]) -> BTreeSet<String> {
    items.iter().map(|i| i["name"].as_str().unwrap().to_owned()).collect()
}

#[test]
fn the_sample_library_shows_every_kind_of_file_on_the_timeline() {
    let cli = samples_library();
    let server = Server::start(&cli);

    // 600 many, wide, tall, turned, IMG_1 (one Live Photo), broken, names, t1, t2.
    let dated = timeline(&server, false);
    assert_eq!(dated.len(), 608, "{dated:?}");
    let dated_names = names(&dated);
    // The same name as the example writes it on each platform.
    let quoted = if cfg!(windows) {
        "Ünïcode — été & fun.jpg"
    } else {
        "Ünïcode — été & \"fun\".jpg"
    };
    for name in [
        "wide.jpg",
        "tall.jpg",
        "turned.jpg",
        "IMG_1.JPG",
        "broken.jpg",
        quoted,
        "t1.jpg",
        "t2.jpg",
        "p000.jpg",
        "p599.jpg",
    ] {
        assert!(dated_names.contains(name), "{name} is not on the dated timeline");
    }

    // Exactly one picture has a video half, and it is the Live Photo.
    let live: Vec<&serde_json::Value> = dated.iter().filter(|i| i["live_video"] == true).collect();
    assert_eq!(live.len(), 1, "{live:?}");
    assert_eq!(live[0]["name"], "IMG_1.JPG");

    // Clips have no date: the undated timeline has the two PNGs and the three videos.
    let undated = timeline(&server, true);
    assert_eq!(
        names(&undated),
        BTreeSet::from(["undated-a.png", "undated-b.png", "one-second.mp4", "vp9.webm", "h263.3gp"].map(String::from)),
        "{undated:?}"
    );

    // Takeout dated the two flagged photos in two months, one each.
    assert_eq!(
        server.get("/api/libraries/samples/time-zone").json()["months"],
        serde_json::json!([{ "month": "2015-07", "count": 1 }, { "month": "2015-08", "count": 1 }])
    );
}

#[test]
fn writing_the_samples_twice_gives_the_same_bytes() {
    let first = tempfile::tempdir().unwrap();
    let second = tempfile::tempdir().unwrap();
    let counts = example::write_all(first.path()).unwrap();
    example::write_all(second.path()).unwrap();
    assert_eq!(counts, example::Counts { family: 612, flagged: 2 });
    let files = list(first.path());
    assert_eq!(files, list(second.path()));
    for rel in files {
        assert_eq!(
            std::fs::read(first.path().join(&rel)).unwrap(),
            std::fs::read(second.path().join(&rel)).unwrap(),
            "{rel}"
        );
    }
}

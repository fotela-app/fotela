//! The page can play the video half of a Live Photo.

use crate::common;
use common::*;

#[test]
fn the_timeline_says_which_asset_has_a_video_half() {
    let cli = Cli::new();
    cli.import().ok();
    let server = Server::start(&cli);
    let mut flagged = Vec::new();
    let mut seen = 0;
    for path in [
        "/api/v1/libraries/family/timeline?limit=100",
        "/api/v1/libraries/family/timeline?limit=100&undated=1",
    ] {
        let timeline = server.get(path).json();
        for item in timeline["items"].as_array().unwrap() {
            seen += 1;
            if let Some(v) = item.get("live_video") {
                assert_eq!(v, &serde_json::Value::Bool(true), "{item}");
                flagged.push(item["name"].clone());
            }
        }
    }
    assert_eq!(seen, 12, "every asset is on one of the two timelines");
    assert_eq!(flagged, [serde_json::json!("IMG_1.HEIC")]);
}

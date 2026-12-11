//! An asset that lost its file (tagged `original missing`) is never answered
//! with a file's bytes, and an external library whose folder is away shows
//! only what is cached.

use crate::common;
use common::*;
use fotela_core::{Instance, MergePair, ScanOptions, ThumbSize, Viewer};
use fotela_media::testkit::{JpegSpec, photo_jpeg};
use fotela_protocol::Op;
use std::fs;
use std::io::Read;

const ACTOR: &str = "scan";

/// A photo that decodes: 400 x 200 as stored, red on the left.
fn real_photo(n: u32, orientation: Option<u16>) -> Vec<u8> {
    let date = format!("2021:03:{:02} 10:00:00", 1 + n);
    photo_jpeg(
        &JpegSpec {
            date_time_original: Some(&date),
            orientation,
            payload: format!("real {n}").as_bytes(),
            ..Default::default()
        },
        400,
        200,
    )
}

/// Two photos that decode in the external library, scanned.
fn library() -> Sandbox {
    let sb = Sandbox::with_external();
    fs::write(sb.external().join("a.jpg"), real_photo(0, None)).unwrap();
    fs::write(sb.external().join("b.jpg"), real_photo(1, None)).unwrap();
    let report = sb.open().scan("shared", ScanOptions::default()).unwrap();
    assert_eq!(report.assets, 2, "{report:?}");
    sb
}

/// The id of the asset of `library` whose file was found under this name.
fn asset_named(sb: &Sandbox, library: &str, name: &str) -> String {
    let dir = sb.data().join("meta").join(library).join("assets");
    for rel in list(&dir) {
        let v: serde_json::Value = serde_json::from_str(&fs::read_to_string(dir.join(rel)).unwrap()).unwrap();
        if v["blobs"][0]["original_name"] == name {
            return v["asset_id"].as_str().unwrap().to_owned();
        }
    }
    panic!("no asset for {name}");
}

fn tag(inst: &Instance, id: &str, name: &str) {
    let op = Op::TagAdd {
        assets: vec![id.to_owned()],
        tag: name.into(),
    };
    inst.submit("shared", op, None, ACTOR).unwrap();
}

fn untag(inst: &Instance, id: &str, name: &str) {
    let op = Op::TagRemove {
        assets: vec![id.to_owned()],
        tag: name.into(),
    };
    inst.submit("shared", op, None, ACTOR).unwrap();
}

fn bytes_of(viewer: &Viewer, id: &str) -> Option<Vec<u8>> {
    let mut original = viewer.original(id).unwrap()?;
    let mut bytes = Vec::new();
    original.reader.read_to_end(&mut bytes).unwrap();
    Some(bytes)
}

#[test]
fn an_asset_tagged_original_missing_serves_no_original() {
    let sb = library();
    let inst = sb.open();
    let (a, b) = (asset_named(&sb, "shared", "a.jpg"), asset_named(&sb, "shared", "b.jpg"));
    tag(&inst, &a, "original missing");
    let viewer = Viewer::beside(&inst).unwrap();
    assert!(viewer.original(&a).unwrap().is_none());
    assert_eq!(bytes_of(&viewer, &b), Some(real_photo(1, None)));
}

#[test]
fn removing_the_tag_serves_the_original_again() {
    let sb = library();
    let inst = sb.open();
    let a = asset_named(&sb, "shared", "a.jpg");
    tag(&inst, &a, "original missing");
    let viewer = Viewer::beside(&inst).unwrap();
    assert!(viewer.original(&a).unwrap().is_none());
    untag(&inst, &a, "original missing");
    assert_eq!(bytes_of(&viewer, &a), Some(real_photo(0, None)));
}

#[test]
fn a_thumbnail_made_before_the_loss_is_still_shown() {
    let sb = library();
    let inst = sb.open();
    let a = asset_named(&sb, "shared", "a.jpg");
    let viewer = Viewer::beside(&inst).unwrap();
    let before = viewer.thumbnail(&a, ThumbSize::Tile).unwrap().unwrap();
    tag(&inst, &a, "original missing");
    let after = viewer.thumbnail(&a, ThumbSize::Tile).unwrap().unwrap();
    assert_eq!(before.bytes, after.bytes);
}

#[test]
fn no_thumbnail_is_made_for_an_asset_tagged_original_missing() {
    let sb = library();
    let inst = sb.open();
    let a = asset_named(&sb, "shared", "a.jpg");
    tag(&inst, &a, "original missing");
    let viewer = Viewer::beside(&inst).unwrap();
    assert!(viewer.thumbnail(&a, ThumbSize::Tile).unwrap().is_none());
    untag(&inst, &a, "original missing");
    assert!(viewer.thumbnail(&a, ThumbSize::Tile).unwrap().is_some());
}

#[test]
fn the_tag_in_another_spelling_counts_the_same() {
    let sb = library();
    let inst = sb.open();
    let a = asset_named(&sb, "shared", "a.jpg");
    tag(&inst, &a, "Original Missing");
    let viewer = Viewer::beside(&inst).unwrap();
    assert!(viewer.original(&a).unwrap().is_none());
    assert!(viewer.thumbnail(&a, ThumbSize::Tile).unwrap().is_none());
}

#[test]
fn with_the_folder_gone_an_external_asset_has_no_original_and_only_its_cached_thumbnail() {
    let sb = library();
    let inst = sb.open();
    let a = asset_named(&sb, "shared", "a.jpg");
    let viewer = Viewer::beside(&inst).unwrap();
    assert!(viewer.thumbnail(&a, ThumbSize::Tile).unwrap().is_some());
    let away = sb.dir.path().join("away");
    fs::rename(sb.external(), &away).unwrap();
    assert!(viewer.original(&a).unwrap().is_none());
    assert!(viewer.thumbnail(&a, ThumbSize::Tile).unwrap().is_some());
    assert!(viewer.thumbnail(&a, ThumbSize::Preview).unwrap().is_none());
    fs::rename(&away, sb.external()).unwrap();
    assert!(viewer.original(&a).unwrap().is_some());
}

#[test]
fn a_missing_original_of_an_internal_library_is_still_an_error() {
    let sb = Sandbox::with_external();
    sb.write("a.jpg", &real_photo(0, None));
    let inst = sb.open();
    inst.import("family", &sb.src()).unwrap();
    let id = asset_named(&sb, "family", "a.jpg");
    let root = sb.data().join("originals/family");
    for rel in list(&root) {
        fs::remove_file(root.join(rel)).unwrap();
    }
    let viewer = Viewer::beside(&inst).unwrap();
    assert!(viewer.original(&id).is_err());
}

#[test]
fn the_id_of_an_asset_merged_into_a_tagged_one_serves_no_original_either() {
    let sb = Sandbox::with_external();
    sb.write("a.jpg", &real_photo(0, None));
    sb.write("b.mov", &live_video(1));
    let mut inst = sb.open();
    inst.import("family", &sb.src()).unwrap();
    let (kept, absorbed) = (asset_named(&sb, "family", "a.jpg"), asset_named(&sb, "family", "b.mov"));
    let pairs = [MergePair {
        kept: kept.clone(),
        absorbed: absorbed.clone(),
    }];
    inst.merge("family", &pairs, true).unwrap();
    let op = Op::TagAdd {
        assets: vec![kept.clone()],
        tag: "original missing".into(),
    };
    inst.submit("family", op, None, ACTOR).unwrap();
    let viewer = Viewer::beside(&inst).unwrap();
    assert!(viewer.original(&absorbed).unwrap().is_none());
    assert!(viewer.original_of(&kept, "live_video").unwrap().is_none());
}

/// Between two scans the index still names the old file. A file that has
/// plainly become another one is not shown as the asset it used to be, and
/// no thumbnail of it is cached under the old content.
#[test]
fn a_file_changed_since_the_scan_is_not_served_as_the_asset_it_was() {
    let sb = library();
    let inst = sb.open();
    let a = asset_named(&sb, "shared", "a.jpg");
    let viewer = Viewer::beside(&inst).unwrap();
    let path = sb.external().join("a.jpg");
    let mut longer = fs::read(&path).unwrap();
    longer.extend_from_slice(b"edited");
    fs::write(&path, &longer).unwrap();
    assert!(viewer.original(&a).unwrap().is_none());
    assert!(viewer.thumbnail(&a, ThumbSize::Tile).unwrap().is_none());
    // The scan then sorts it out: the edited file is an asset of its own.
    let report = inst.scan("shared", ScanOptions::default()).unwrap();
    assert_eq!((report.assets, report.missing), (1, 1), "{report:?}");
    assert!(viewer.original(&a).unwrap().is_none(), "the old asset lost its original");
}

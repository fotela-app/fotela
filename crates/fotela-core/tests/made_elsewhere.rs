//! Photos whose thumbnails, faces and vectors are made on another computer: which come first, and
//! what is kept of what comes back.

use crate::common;
use common::*;
use fotela_core::faces::{LibraryFaces, Looked};
use fotela_core::photo::{Chosen, Opened};
use fotela_core::{Instance, ThumbSize, Viewer, trash};
use fotela_media::Source;
use fotela_media::faces::FaceModel;
use fotela_media::testkit::{JpegSpec, photo_jpeg};

/// Imports a photo taken in `year` and returns its asset id.
fn import(sb: &Sandbox, inst: &Instance, year: u32) -> String {
    let before = sb.asset_ids();
    let taken = format!("{year}:05:06 07:08:09");
    let spec = JpegSpec {
        date_time_original: Some(&taken),
        ..Default::default()
    };
    sb.write(&format!("{year}.jpg"), &photo_jpeg(&spec, 400, 300));
    inst.import("family", &sb.src()).unwrap();
    sb.asset_ids().into_iter().find(|id| !before.contains(id)).unwrap()
}

#[test]
fn the_photos_come_in_the_order_they_arrived_in_and_not_in_the_one_they_were_taken_in() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let mut arrived = Vec::new();
    for year in [2024, 1998, 2011] {
        arrived.push(import(&sb, &inst, year));
        // `imported_at` is in whole seconds or finer: another one for each.
        std::thread::sleep(std::time::Duration::from_millis(1100));
    }
    let lib = inst.libraries()[0].library_id.clone();
    let viewer = Viewer::beside(&inst).unwrap();
    let photos = viewer.photos_by_arrival(&viewer.reader().unwrap(), &lib).unwrap();
    let ids: Vec<&String> = photos.iter().map(|p| &p.asset_id).collect();
    assert_eq!(ids, arrived.iter().rev().collect::<Vec<_>>());
    assert!(photos.iter().all(|p| p.mime == "image/jpeg" && p.bytes > 0));
}

#[test]
fn a_thumbnail_made_elsewhere_is_served_as_it_came_and_none_is_kept_of_a_photo_turned_or_purged() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let id = import(&sb, &inst, 2024);
    let lib = inst.libraries()[0].library_id.clone();
    let viewer = Viewer::beside(&inst).unwrap();
    let reader = viewer.reader().unwrap();
    let photo = viewer.photos_by_arrival(&reader, &lib).unwrap().pop().unwrap();
    let chosen = Chosen {
        asset_id: &photo.asset_id,
        content_hash: &photo.content_hash,
        orientation: photo.orientation,
    };
    let lacks = || viewer.lacks_thumbnails(&lib, &photo.content_hash, photo.orientation).unwrap();
    assert_eq!(lacks(), [ThumbSize::Tile, ThumbSize::Preview]);
    assert!(
        viewer
            .keep_thumbnail(&reader, &lib, chosen, ThumbSize::Tile, b"made elsewhere")
            .unwrap()
    );
    assert_eq!(lacks(), [ThumbSize::Preview]);
    let served = viewer.thumbnail(&id, ThumbSize::Tile).unwrap().unwrap();
    assert_eq!(served.bytes, b"made elsewhere", "not made here");

    // Turned otherwise than when it was sent.
    let turned = Chosen {
        orientation: Some(6),
        ..chosen
    };
    let keep = |photo| {
        viewer
            .keep_thumbnail(&reader, &lib, photo, ThumbSize::Preview, b"late")
            .unwrap()
    };
    assert!(!keep(turned));
    assert!(matches!(viewer.open_photo(&reader, turned).unwrap(), Opened::Gone));
    let Opened::Original(original) = viewer.open_photo(&reader, chosen).unwrap() else {
        panic!("it is there");
    };
    assert_eq!(original.bytes, photo.bytes);
    // A decoder gets the open file itself, unless its bytes are not the photo's.
    assert_eq!(original.reader.opened().is_some(), !encrypted());

    trash::trash(&inst, "family", std::slice::from_ref(&id), "user:test").unwrap();
    trash::empty(&inst, "family", 0, "user:test").unwrap().unwrap();
    assert!(!keep(chosen), "purged while it was away");
    assert_eq!(lacks(), [ThumbSize::Tile, ThumbSize::Preview], "nothing is left of it");
}

#[test]
fn faces_found_elsewhere_are_kept_whichever_photo_they_are_of_and_it_is_left_to_do_until_then() {
    let sb = Sandbox::new();
    let inst = sb.open();
    for year in [2001, 2002, 2003] {
        import(&sb, &inst, year);
    }
    let lib = inst.libraries()[0].library_id.clone();
    let viewer = Viewer::beside(&inst).unwrap();
    let reader = viewer.reader().unwrap();
    let mut faces = LibraryFaces::new(lib, FaceModel::SFace, "sface-00000000");
    faces.refresh(&viewer, &reader).unwrap();
    let waiting: Vec<_> = faces.waiting().cloned().collect();
    assert_eq!(waiting.len(), 3);
    let last = faces.take(&waiting[2].content_hash, waiting[2].orientation).unwrap();
    assert_eq!(last, waiting[2]);
    assert!(faces.take(&last.content_hash, last.orientation).is_none(), "it is out");
    assert_eq!(faces.store(&viewer, &reader, &last, Vec::new()).unwrap(), Looked::Stored(0));
    assert_eq!(faces.progress(), (1, 3));
    assert!(faces.take(&waiting[0].content_hash, Some(6)).is_none(), "turned otherwise");
    let left: Vec<_> = faces.waiting().cloned().collect();
    assert_eq!(left, waiting[..2]);
}

#[test]
fn a_photo_whose_file_is_missing_does_not_stop_the_others_from_being_looked_at() {
    let sb = Sandbox::new();
    let inst = sb.open();
    import(&sb, &inst, 2024);
    let lib = inst.libraries()[0].library_id.clone();
    let viewer = Viewer::beside(&inst).unwrap();
    let reader = viewer.reader().unwrap();
    let mut faces = LibraryFaces::new(lib, FaceModel::SFace, "sface-00000000");
    faces.refresh(&viewer, &reader).unwrap();
    let c = faces.begin().unwrap();
    std::fs::remove_dir_all(sb.data().join("originals")).unwrap();
    assert!(matches!(faces.open(&viewer, &reader, &c).unwrap(), Opened::Unreadable(_)));
}

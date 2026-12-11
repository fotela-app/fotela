//! `Instance::import_units`: importing chosen files and learning what became
//! of each.

use crate::common;

use common::*;
use fotela_core::{Error, FileOutcome};
use fotela_media::testkit::{JpegSpec, MovSpec, jpeg, mov};
use std::path::PathBuf;

fn family(sandbox: &Sandbox) -> fotela_protocol::LibraryId {
    sandbox.open().library("family").unwrap().library_id.clone()
}

fn live_pair(sandbox: &Sandbox) -> (PathBuf, PathBuf) {
    let still = sandbox.write(
        "IMG_1.HEIC",
        &jpeg(&JpegSpec {
            date_time_original: Some("2020:01:01 10:00:00"),
            payload: b"live still",
            ..Default::default()
        }),
    );
    let video = sandbox.write(
        "IMG_1.MOV",
        &mov(&MovSpec {
            duration_ms: 2500,
            payload: b"live video",
            ..Default::default()
        }),
    );
    (still, video)
}

#[test]
fn importing_chosen_files_gives_the_assets_a_folder_import_gives() {
    let chosen = Sandbox::new();
    let whole = Sandbox::new();
    let mut units = Vec::new();
    for n in 0..9 {
        units.push(vec![chosen.write(&format!("d{}/p{n}.jpg", n % 2), &photo(n))]);
        whole.write(&format!("d{}/p{n}.jpg", n % 2), &photo(n));
    }
    let (still, video) = live_pair(&chosen);
    units.push(vec![still, video]);
    live_pair(&whole);

    let lib = family(&chosen);
    let files = chosen.open().import_units(&lib, units).unwrap();
    whole.open().import("family", &whole.src()).unwrap();

    assert_eq!(files.len(), 11);
    assert!(files.iter().all(|f| f.outcome == FileOutcome::Imported));
    assert_eq!(chosen.originals(), whole.originals());
    assert_eq!(chosen.sidecars().len(), 10);
    assert_eq!(chosen.sidecars().len(), whole.sidecars().len());
}

#[test]
fn a_unit_of_a_picture_and_its_video_is_one_asset() {
    let together = Sandbox::new();
    let (still, video) = live_pair(&together);
    let lib = family(&together);
    together.open().import_units(&lib, vec![vec![still, video]]).unwrap();
    assert_eq!(together.sidecars().len(), 1);
    assert_eq!(together.originals().len(), 2);

    let apart = Sandbox::new();
    let (still, video) = live_pair(&apart);
    let lib = family(&apart);
    apart.open().import_units(&lib, vec![vec![still], vec![video]]).unwrap();
    assert_eq!(apart.sidecars().len(), 2);
}

#[test]
fn each_file_is_told_what_became_of_it() {
    let sandbox = Sandbox::new();
    let picture = sandbox.write("a.jpg", &photo(1));
    let twin = sandbox.write("b.jpg", &photo(1));
    let notes = sandbox.write("notes.txt", b"not a picture");
    let empty = sandbox.write("empty.jpg", b"");
    let missing = sandbox.src().join("gone.jpg");
    let lib = family(&sandbox);
    let files = sandbox
        .open()
        .import_units(
            &lib,
            vec![
                vec![picture.clone()],
                vec![twin.clone()],
                vec![notes.clone()],
                vec![empty.clone()],
                vec![missing.clone()],
            ],
        )
        .unwrap();

    let paths: Vec<&PathBuf> = files.iter().map(|f| &f.path).collect();
    assert_eq!(
        paths,
        [&picture, &twin, &notes, &empty, &missing],
        "one answer per file, in the order given"
    );
    assert_eq!(files[0].outcome, FileOutcome::Imported);
    assert_eq!(files[1].outcome, FileOutcome::Duplicate, "the same bytes twice in one batch");
    assert_eq!(files[0].content_hash, files[1].content_hash);
    assert!(files[0].content_hash.is_some());
    assert_eq!(files[2].outcome, FileOutcome::Skipped("not a photo or video".into()));
    assert_eq!(files[3].outcome, FileOutcome::Skipped("empty file".into()));
    assert!(matches!(&files[4].outcome, FileOutcome::Failed(why) if why.starts_with("cannot be opened")));
    assert!(files[2..].iter().all(|f| f.content_hash.is_none()));
    assert_eq!(sandbox.sidecars().len(), 1);
}

#[test]
fn a_file_the_library_has_is_reported_as_a_duplicate_with_its_hash() {
    let sandbox = Sandbox::new();
    let picture = sandbox.write("a.jpg", &photo(1));
    let lib = family(&sandbox);
    let first = sandbox.open().import_units(&lib, vec![vec![picture.clone()]]).unwrap();
    let again = sandbox.open().import_units(&lib, vec![vec![picture]]).unwrap();
    assert_eq!(first[0].outcome, FileOutcome::Imported);
    assert_eq!(again[0].outcome, FileOutcome::Duplicate);
    assert_eq!(again[0].content_hash, first[0].content_hash);
    assert_eq!(sandbox.sidecars().len(), 1);
}

#[test]
fn a_blob_that_went_missing_is_put_back_and_reported_as_a_duplicate() {
    let sandbox = Sandbox::new();
    let picture = sandbox.write("a.jpg", &photo(1));
    let lib = family(&sandbox);
    sandbox.open().import_units(&lib, vec![vec![picture.clone()]]).unwrap();
    let stored = sandbox.data().join("originals/family").join(&sandbox.originals()[0]);
    std::fs::remove_file(&stored).unwrap();

    let again = sandbox.open().import_units(&lib, vec![vec![picture]]).unwrap();
    assert_eq!(again[0].outcome, FileOutcome::Duplicate);
    assert_eq!(std::fs::read(&stored).unwrap(), photo(1));
}

#[test]
fn an_external_library_and_an_unknown_library_are_refused() {
    let sandbox = Sandbox::with_external();
    let picture = sandbox.write("a.jpg", &photo(1));
    let inst = sandbox.open();
    let shared = inst.library("shared").unwrap().library_id.clone();
    assert!(matches!(
        inst.import_units(&shared, vec![vec![picture.clone()]]),
        Err(Error::Rejected(_))
    ));
    let unknown = fotela_protocol::LibraryId::from_u128(12345);
    assert!(matches!(
        inst.import_units(&unknown, vec![vec![picture]]),
        Err(Error::Rejected(_))
    ));
    assert_eq!(sandbox.sidecars().len(), 0);
}

#[test]
fn nothing_to_import_leaves_no_marker_behind() {
    let sandbox = Sandbox::new();
    let lib = family(&sandbox);
    assert!(sandbox.open().import_units(&lib, vec![vec![], vec![]]).unwrap().is_empty());
    assert!(!sandbox.data().join("meta/family/.importing").exists());
    let picture = sandbox.write("a.jpg", &photo(1));
    sandbox.open().import_units(&lib, vec![vec![picture]]).unwrap();
    assert!(!sandbox.data().join("meta/family/.importing").exists());
}

#[test]
fn chosen_files_leave_the_trash_as_it_is() {
    let sandbox = Sandbox::new();
    let lib = family(&sandbox);
    let picture = sandbox.write("a.jpg", &photo(1));
    let inst = sandbox.open();
    inst.import_units(&lib, vec![vec![picture.clone()]]).unwrap();
    let assets = sandbox.asset_ids();
    let op = fotela_protocol::Op::AssetTrash { assets };
    inst.submit("family", op, None, "user:test").unwrap();
    let files = inst.import_units(&lib, vec![vec![picture]]).unwrap();
    assert_eq!((files[0].outcome.clone(), files[0].restored), (FileOutcome::Duplicate, false));
    assert_eq!(inst.status().unwrap().libraries[0].trashed, 1);
}

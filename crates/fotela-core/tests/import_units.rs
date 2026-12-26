//! `Instance::import_units`: importing chosen files and learning what became
//! of each.

use crate::common;

use common::*;
use fotela_core::{Error, FileOutcome, StagedFile};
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

/// What an importer beside the writer does: it stages without the instance.
fn stage(sandbox: &Sandbox, lib: &fotela_protocol::LibraryId, name: &str, bytes: &[u8]) -> StagedFile {
    let stores = fotela_store::Stores::open_with(sandbox.data(), fotela_store::Durability::Skip).unwrap();
    StagedFile {
        name: name.to_owned(),
        staged: stores.upload_area().stage(lib, &mut &bytes[..]).unwrap(),
    }
}

fn in_staging(sandbox: &Sandbox) -> usize {
    std::fs::read_dir(sandbox.data().join("originals/family/.staging")).map_or(0, |d| d.count())
}

const PURGED: &str = "this content was purged; delete the file by hand if it should be gone";

/// A sidecar without what differs from run to run: the id and the times.
fn facts(sidecar: &serde_json::Value) -> serde_json::Value {
    let mut s = sidecar.clone();
    let o = s.as_object_mut().unwrap();
    o.remove("asset_id");
    o.remove("imported_at");
    for source in o["sources"].as_array_mut().unwrap() {
        source.as_object_mut().unwrap().remove("at");
    }
    s
}

fn all_facts(sandbox: &Sandbox) -> Vec<String> {
    let mut all: Vec<String> = sandbox
        .sidecars()
        .iter()
        .map(|name| {
            let bytes = std::fs::read(sandbox.data().join("meta/family/assets").join(name)).unwrap();
            facts(&serde_json::from_slice(&bytes).unwrap()).to_string()
        })
        .collect();
    all.sort();
    all
}

#[test]
fn staged_files_become_the_originals_and_sidecars_the_same_files_would() {
    let from_files = Sandbox::new();
    let from_staging = Sandbox::new();
    let (still, video) = live_pair(&from_files);
    let picture = from_files.write("a.jpg", &photo(1));
    let units = [vec![still, video], vec![picture]];

    let lib = family(&from_staging);
    let inst = from_staging.open();
    let staged = units
        .iter()
        .map(|unit| {
            unit.iter()
                .map(|p| {
                    let name = p.file_name().unwrap().to_str().unwrap();
                    stage(&from_staging, &lib, name, &std::fs::read(p).unwrap())
                })
                .collect()
        })
        .collect();
    let answers = inst.import_staged(&lib, staged).unwrap();
    drop(inst);

    let lib = family(&from_files);
    let expected = from_files.open().import_units(&lib, units.to_vec()).unwrap();
    let told = |files: &[fotela_core::UnitFile]| -> Vec<_> {
        files
            .iter()
            .map(|f| {
                (
                    f.path.file_name().unwrap().to_owned(),
                    f.outcome.clone(),
                    f.content_hash.clone(),
                )
            })
            .collect()
    };
    assert_eq!(told(&answers), told(&expected));
    assert!(answers[0].asset_id.is_some());
    assert_eq!(answers[0].asset_id, answers[1].asset_id, "a Live Photo is one asset");
    assert_eq!(from_staging.originals(), from_files.originals());
    assert_eq!(all_facts(&from_staging), all_facts(&from_files));
    assert_eq!(in_staging(&from_staging), 0);
}

#[test]
fn a_staged_file_that_is_not_imported_leaves_nothing_in_staging() {
    let sandbox = Sandbox::new();
    let lib = family(&sandbox);
    let inst = sandbox.open();
    let one = |name: &str, bytes: &[u8]| {
        inst.import_staged(&lib, vec![vec![stage(&sandbox, &lib, name, bytes)]])
            .unwrap()
    };

    assert_eq!(one("a.jpg", &photo(1))[0].outcome, FileOutcome::Imported);
    assert_eq!(one("copy.jpg", &photo(1))[0].outcome, FileOutcome::Duplicate);
    assert_eq!(
        one("notes.txt", b"words")[0].outcome,
        FileOutcome::Skipped("not a photo or video".into())
    );
    assert_eq!(one("empty.jpg", b"")[0].outcome, FileOutcome::Skipped("empty file".into()));
    let asset = sandbox.asset_ids().remove(0);
    inst.submit(
        "family",
        fotela_protocol::Op::AssetTrash {
            assets: vec![asset.clone()],
        },
        None,
        "user:test",
    )
    .unwrap();
    let trashed = one("a.jpg", &photo(1));
    assert_eq!((&trashed[0].outcome, trashed[0].restored), (&FileOutcome::Duplicate, false));
    assert_eq!(trashed[0].asset_id.as_ref(), Some(&asset));
    assert_eq!(inst.status().unwrap().libraries[0].trashed, 1);
    let purge = fotela_protocol::Op::parse("asset.purge", &serde_json::json!({ "asset": asset }));
    inst.submit("family", purge.unwrap().unwrap(), None, "user:test").unwrap();
    assert_eq!(one("a.jpg", &photo(1))[0].outcome, FileOutcome::Skipped(PURGED.into()));
    assert_eq!(in_staging(&sandbox), 0);
    assert_eq!(sandbox.originals().len(), 0);
}

#[test]
fn a_file_staged_by_a_killed_importer_is_gone_after_the_next_open() {
    let sandbox = Sandbox::new();
    let lib = family(&sandbox);
    let left = stage(&sandbox, &lib, "a.jpg", &photo(1));
    std::mem::forget(left);
    assert_eq!(in_staging(&sandbox), 1);
    drop(sandbox.open());
    assert_eq!(in_staging(&sandbox), 0);
}

#[test]
fn staged_files_are_refused_for_an_external_library() {
    let sandbox = Sandbox::with_external();
    let inst = sandbox.open();
    let shared = inst.library("shared").unwrap().library_id.clone();
    let stores = fotela_store::Stores::open_with(sandbox.data(), fotela_store::Durability::Skip).unwrap();
    assert!(stores.upload_area().stage(&shared, &mut &b"x"[..]).is_err());
    let lib = inst.library("family").unwrap().library_id.clone();
    let staged = stage(&sandbox, &lib, "a.jpg", &photo(1));
    assert_eq!(in_staging(&sandbox), 1);
    assert!(matches!(
        inst.import_staged(&shared, vec![vec![staged]]),
        Err(Error::Rejected(_))
    ));
    assert_eq!(in_staging(&sandbox), 0, "a refused call keeps nothing");
}

#[test]
fn the_same_content_staged_twice_in_one_call_is_imported_once() {
    let sandbox = Sandbox::new();
    let lib = family(&sandbox);
    let inst = sandbox.open();
    let units = ["a.jpg", "b.jpg"]
        .map(|name| vec![stage(&sandbox, &lib, name, &photo(1))])
        .into();
    let files = inst.import_staged(&lib, units).unwrap();
    assert_eq!(files[0].outcome, FileOutcome::Imported);
    assert_eq!(files[1].outcome, FileOutcome::Duplicate);
    assert_eq!(sandbox.originals().len(), 1);
    assert_eq!(in_staging(&sandbox), 0);
}

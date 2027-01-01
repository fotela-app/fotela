//! Importing uploads (OpenSpec `upload-api`, brief 02).

use crate::common;

use common::*;
use fotela_core::Instance;
use fotela_core::upload::{UploadId, UploadOutcome, UploadState};
use fotela_protocol::{ContentHash, LibraryId, Op};
use std::io::Write;
use std::path::PathBuf;

fn hash_of(bytes: &[u8]) -> ContentHash {
    ContentHash::from_bytes(blake3::hash(bytes).as_bytes())
}

fn family(inst: &Instance) -> LibraryId {
    inst.upload_desk().library("family").unwrap().unwrap().library_id
}

fn state(name: &str, len: u64) -> UploadState {
    UploadState {
        owner: None,
        name: name.to_owned(),
        length: Some(len),
        stated_hash: None,
        group: None,
        parts: 1,
        created_ms: 1,
        updated_ms: 1,
        offset: 0,
        complete: false,
        hash: None,
        guest: None,
    }
}

/// An upload whose bytes have all arrived, as the server leaves it before
/// asking the writer to import it.
fn arrive(inst: &Instance, n: u8, name: &str, bytes: &[u8], edit: impl FnOnce(&mut UploadState)) -> UploadId {
    let desk = inst.upload_desk();
    let lib = family(inst);
    let id = UploadId::from_bytes(&[n; 16]);
    let mut st = state(name, bytes.len() as u64);
    edit(&mut st);
    desk.create(&lib, &id, &st).unwrap();
    let mut w = desk.open_append(&lib, &id, 0).unwrap();
    w.write_all(bytes).unwrap();
    st.offset = w.sync().unwrap();
    st.complete = true;
    desk.put_state(&lib, &id, &st).unwrap();
    id
}

/// Each sidecar as JSON, without what differs between two imports of the same file.
fn sidecar_facts(sb: &Sandbox) -> Vec<serde_json::Value> {
    let mut out: Vec<serde_json::Value> = sb
        .sidecars()
        .iter()
        .map(|rel| {
            let text = sb.sidecar(rel);
            let mut v: serde_json::Value = serde_json::from_str(&text).unwrap();
            let o = v.as_object_mut().unwrap();
            o.remove("asset_id");
            o.remove("imported_at");
            o.remove("sources");
            v
        })
        .collect();
    out.sort_by_key(|v| v.to_string());
    out
}

fn sources_kinds(sb: &Sandbox) -> Vec<String> {
    sb.sidecars()
        .iter()
        .map(|rel| {
            let text = sb.sidecar(rel);
            let v: serde_json::Value = serde_json::from_str(&text).unwrap();
            v["sources"][0]["kind"].as_str().unwrap().to_owned()
        })
        .collect()
}

fn staging(sb: &Sandbox) -> Vec<String> {
    let dir = sb.data().join("originals/family/.staging");
    let mut names: Vec<String> = std::fs::read_dir(&dir)
        .map(|it| it.map(|e| e.unwrap().file_name().into_string().unwrap()).collect())
        .unwrap_or_default();
    names.sort();
    names
}

#[test]
fn an_uploaded_file_is_the_asset_importing_it_gives() {
    let uploaded = Sandbox::new();
    let inst = uploaded.open();
    let lib = family(&inst);
    let a = arrive(&inst, 1, "IMG_0001.JPG", &photo(1), |_| {});
    let b = arrive(&inst, 2, "IMG_0002.JPG", &photo(2), |_| {});
    for id in [&a, &b] {
        assert!(matches!(
            inst.complete_upload(&lib, id).unwrap(),
            UploadOutcome::Imported { .. }
        ));
    }
    assert!(staging(&uploaded).is_empty(), "{:?}", staging(&uploaded));

    let imported = Sandbox::new();
    imported.write("IMG_0001.JPG", &photo(1));
    imported.write("IMG_0002.JPG", &photo(2));
    imported.open().import("family", &imported.src()).unwrap();

    assert_eq!(uploaded.originals(), imported.originals());
    for rel in uploaded.originals() {
        let one = std::fs::read(uploaded.data().join("originals/family").join(&rel)).unwrap();
        let two = std::fs::read(imported.data().join("originals/family").join(&rel)).unwrap();
        assert_eq!(one, two, "{rel}");
    }
    assert_eq!(sidecar_facts(&uploaded), sidecar_facts(&imported));
    assert_eq!(sources_kinds(&uploaded), vec!["upload", "upload"]);
    assert_eq!(sources_kinds(&imported), vec!["dir", "dir"]);
}

#[test]
fn the_outcome_names_the_asset_and_a_second_upload_is_a_duplicate_of_it() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let lib = family(&inst);
    let first = arrive(&inst, 1, "a.jpg", &photo(1), |_| {});
    let UploadOutcome::Imported { asset_id } = inst.complete_upload(&lib, &first).unwrap() else {
        panic!("not imported")
    };
    assert_eq!(sb.asset_ids(), vec![asset_id.clone()]);
    let again = arrive(&inst, 2, "copy.jpg", &photo(1), |_| {});
    assert_eq!(
        inst.complete_upload(&lib, &again).unwrap(),
        UploadOutcome::Duplicate { asset_id }
    );
    assert!(staging(&sb).is_empty());
}

#[test]
fn a_held_pair_becomes_one_asset_with_its_live_video() {
    for picture_first in [true, false] {
        let sb = Sandbox::new();
        let inst = sb.open();
        let lib = family(&inst);
        let group = |s: &mut UploadState| {
            s.group = Some("live-1".into());
            s.parts = 2;
        };
        let (first, second) = if picture_first {
            (
                arrive(&inst, 1, "IMG_0001.HEIC.jpg", &photo(1), group),
                arrive(&inst, 2, "IMG_0001.MOV", &live_video(1), group),
            )
        } else {
            (
                arrive(&inst, 2, "IMG_0001.MOV", &live_video(1), group),
                arrive(&inst, 1, "IMG_0001.HEIC.jpg", &photo(1), group),
            )
        };
        // Only the first has completed when it is asked about.
        let lone = sb.data().join("originals/family/.staging");
        let hide = lone.join(format!("u-{second}.json"));
        let kept = std::fs::read(&hide).unwrap();
        std::fs::remove_file(&hide).unwrap();
        assert_eq!(inst.complete_upload(&lib, &first).unwrap(), UploadOutcome::Held);
        std::fs::write(&hide, kept).unwrap();

        let UploadOutcome::Imported { asset_id } = inst.complete_upload(&lib, &second).unwrap() else {
            panic!("not imported")
        };
        assert_eq!(sb.asset_ids(), vec![asset_id], "picture first: {picture_first}");
        let facts = sidecar_facts(&sb);
        let roles: Vec<&str> = facts[0]["blobs"]
            .as_array()
            .unwrap()
            .iter()
            .map(|b| b["role"].as_str().unwrap())
            .collect();
        assert_eq!(roles, vec!["primary", "live_video"], "picture first: {picture_first}");
        assert!(staging(&sb).is_empty(), "{:?}", staging(&sb));
    }
}

#[test]
fn a_half_sent_twice_is_held_once_and_the_pair_is_still_one_live_photo() {
    let group = |created_ms: i64| {
        move |s: &mut UploadState| {
            s.group = Some("live-1".into());
            s.parts = 2;
            s.created_ms = created_ms;
        }
    };
    for picture_first in [true, false] {
        // The ids are random in life: the second may sort before the first.
        for (first_id, second_id) in [(1, 2), (2, 1)] {
            let sb = Sandbox::new();
            let inst = sb.open();
            let lib = family(&inst);
            let (picture, video) = (photo(1), live_video(1));
            let (half, name, rest, rest_name) = if picture_first {
                (&picture, "IMG_0001.JPG", &video, "IMG_0001.MOV")
            } else {
                (&video, "IMG_0001.MOV", &picture, "IMG_0001.JPG")
            };
            let first = arrive(&inst, first_id, name, half, group(1));
            assert_eq!(inst.complete_upload(&lib, &first).unwrap(), UploadOutcome::Held);
            let second = arrive(&inst, second_id, name, half, group(2));
            assert_eq!(inst.complete_upload(&lib, &second).unwrap(), UploadOutcome::Held);
            assert!(sb.asset_ids().is_empty());
            assert_eq!(staging(&sb), vec![format!("u-{second}.json"), format!("u-{second}.upload")]);
            let last = arrive(&inst, 3, rest_name, rest, group(3));
            assert!(matches!(
                inst.complete_upload(&lib, &last).unwrap(),
                UploadOutcome::Imported { .. }
            ));
            assert_eq!(sb.asset_ids().len(), 1, "picture first: {picture_first}");
            assert_eq!(sidecar_facts(&sb)[0]["blobs"].as_array().unwrap().len(), 2);
            assert!(staging(&sb).is_empty(), "{:?}", staging(&sb));
        }
    }
}

#[test]
fn a_half_whose_second_sending_arrived_before_the_first_was_looked_at_is_held_once() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let lib = family(&inst);
    let group = |created_ms: i64| {
        move |s: &mut UploadState| {
            s.group = Some("live-1".into());
            s.parts = 2;
            s.created_ms = created_ms;
        }
    };
    let first = arrive(&inst, 1, "a.jpg", &photo(1), group(1));
    let second = arrive(&inst, 2, "a.jpg", &photo(1), group(2));
    // Each request is answered, and the one its client still waits for finds its upload.
    assert_eq!(inst.complete_upload(&lib, &first).unwrap(), UploadOutcome::Held);
    assert_eq!(inst.complete_upload(&lib, &second).unwrap(), UploadOutcome::Held);
    assert_eq!(staging(&sb), vec![format!("u-{second}.json"), format!("u-{second}.upload")]);
}

#[test]
fn two_halves_that_arrive_together_are_both_answered_with_their_photo() {
    for picture_first in [true, false] {
        let sb = Sandbox::new();
        let inst = sb.open();
        let lib = family(&inst);
        let group = |s: &mut UploadState| {
            s.group = Some("live-1".into());
            s.parts = 2;
        };
        // Both are complete before the writer looks at either.
        let picture = arrive(&inst, 1, "IMG_0001.JPG", &photo(1), group);
        let video = arrive(&inst, 2, "IMG_0001.MOV", &live_video(1), group);
        let (first, second) = if picture_first { (picture, video) } else { (video, picture) };
        let UploadOutcome::Imported { asset_id } = inst.complete_upload(&lib, &first).unwrap() else {
            panic!("not imported")
        };
        assert_eq!(
            inst.complete_upload(&lib, &second).unwrap(),
            UploadOutcome::Imported {
                asset_id: asset_id.clone()
            },
            "picture first: {picture_first}"
        );
        assert_eq!(sb.asset_ids(), vec![asset_id]);
        assert_eq!(sidecar_facts(&sb)[0]["blobs"].as_array().unwrap().len(), 2);
        assert!(staging(&sb).is_empty(), "{:?}", staging(&sb));
        // Answered once: an upload nobody waits for is gone.
        assert!(matches!(
            inst.complete_upload(&lib, &second).unwrap(),
            UploadOutcome::Failed(_)
        ));
    }
}

#[test]
fn a_half_whose_second_sending_was_looked_at_first_is_answered_held_too() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let lib = family(&inst);
    let group = |created_ms: i64| {
        move |s: &mut UploadState| {
            s.group = Some("live-1".into());
            s.parts = 2;
            s.created_ms = created_ms;
        }
    };
    let first = arrive(&inst, 1, "a.jpg", &photo(1), group(1));
    let second = arrive(&inst, 2, "a.jpg", &photo(1), group(2));
    assert_eq!(inst.complete_upload(&lib, &second).unwrap(), UploadOutcome::Held);
    assert_eq!(inst.complete_upload(&lib, &first).unwrap(), UploadOutcome::Held);
    assert_eq!(staging(&sb), vec![format!("u-{second}.json"), format!("u-{second}.upload")]);
}

#[test]
fn a_half_sent_again_after_its_photo_was_imported_waits_and_then_goes_without_a_second_photo() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let lib = family(&inst);
    let group = |s: &mut UploadState| {
        s.group = Some("live-1".into());
        s.parts = 2;
    };
    let picture = arrive(&inst, 1, "IMG_0001.JPG", &photo(1), group);
    let video = arrive(&inst, 2, "IMG_0001.MOV", &live_video(1), group);
    inst.complete_upload(&lib, &picture).unwrap();
    inst.complete_upload(&lib, &video).unwrap();
    let (assets, facts) = (sb.asset_ids(), sidecar_facts(&sb));
    let again = arrive(&inst, 3, "IMG_0001.MOV", &live_video(1), group);
    assert_eq!(inst.complete_upload(&lib, &again).unwrap(), UploadOutcome::Held);
    let report = inst.sweep_uploads(2 * 24 * 3600 * 1000, false).unwrap();
    assert!(report.problems.is_empty(), "{report:?}");
    assert_eq!((sb.asset_ids(), sidecar_facts(&sb)), (assets, facts));
    assert!(staging(&sb).is_empty(), "{:?}", staging(&sb));
}

#[test]
fn halves_of_the_same_group_key_from_two_accounts_are_not_paired() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let lib = family(&inst);
    let picture = arrive(&inst, 1, "a.jpg", &photo(1), |s| {
        s.group = Some("g".into());
        s.parts = 2;
        s.owner = Some("anna".into());
    });
    let video = arrive(&inst, 2, "a.mov", &live_video(1), |s| {
        s.group = Some("g".into());
        s.parts = 2;
        s.owner = Some("ben".into());
    });
    assert_eq!(inst.complete_upload(&lib, &picture).unwrap(), UploadOutcome::Held);
    assert_eq!(inst.complete_upload(&lib, &video).unwrap(), UploadOutcome::Held);
    assert!(sb.asset_ids().is_empty());
}

#[test]
fn a_purged_photo_is_skipped_when_uploaded() {
    let sb = Sandbox::new();
    sb.write("a.jpg", &photo(1));
    let inst = sb.open();
    inst.import("family", &sb.src()).unwrap();
    let asset = sb.asset_ids().remove(0);
    let purge = Op::parse("asset.purge", &serde_json::json!({ "asset": asset }))
        .unwrap()
        .unwrap();
    inst.submit("family", purge, None, "test").unwrap();
    let lib = family(&inst);
    let id = arrive(&inst, 1, "a.jpg", &photo(1), |_| {});
    assert!(matches!(inst.complete_upload(&lib, &id).unwrap(), UploadOutcome::Skipped(_)));
    assert!(sb.asset_ids().is_empty());
    assert!(staging(&sb).is_empty());
}

#[test]
fn a_wrong_stated_hash_removes_the_upload() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let lib = family(&inst);
    let id = arrive(&inst, 1, "a.jpg", &photo(1), |s| s.stated_hash = Some(hash_of(&photo(2))));
    assert_eq!(inst.complete_upload(&lib, &id).unwrap(), UploadOutcome::HashMismatch);
    assert!(sb.asset_ids().is_empty());
    assert!(staging(&sb).is_empty());
    assert!(inst.upload_desk().state(&lib, &id).unwrap().is_none());
}

#[test]
fn an_upload_that_is_not_a_photo_is_skipped_and_removed() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let lib = family(&inst);
    let id = arrive(&inst, 1, "notes.txt", b"just some text", |_| {});
    assert!(matches!(inst.complete_upload(&lib, &id).unwrap(), UploadOutcome::Skipped(_)));
    assert!(staging(&sb).is_empty());
}

#[test]
fn an_original_whose_sidecar_was_not_written_is_adopted() {
    let sb = Sandbox::new();
    let state_file: PathBuf;
    let id;
    {
        let inst = sb.open();
        let lib = family(&inst);
        id = arrive(&inst, 1, "IMG_0001.JPG", &photo(1), |s| s.hash = Some(hash_of(&photo(1))));
        state_file = sb.data().join(format!("originals/family/.staging/u-{id}.json"));
        let kept = std::fs::read(&state_file).unwrap();
        assert!(matches!(
            inst.complete_upload(&lib, &id).unwrap(),
            UploadOutcome::Imported { .. }
        ));
        // As if the process had died after `commit` and before the sidecar:
        // the original is in place, the sidecar and its index rows are not,
        // and the state file is still there.
        for rel in sb.sidecars() {
            std::fs::remove_file(sb.data().join("meta/family/assets").join(rel)).unwrap();
        }
        std::fs::write(&state_file, kept).unwrap();
    }
    for name in ["index.db", "index.db-wal", "index.db-shm"] {
        let _ = std::fs::remove_file(sb.data().join("db").join(name));
    }
    let inst = sb.open();
    let lib = family(&inst);
    assert!(sb.asset_ids().is_empty());
    let adopted = inst.adopt_upload(&lib, &id).unwrap();
    let Some(UploadOutcome::Imported { asset_id }) = adopted else {
        panic!("not adopted: {adopted:?}")
    };
    assert_eq!(sb.asset_ids(), vec![asset_id]);
    assert_eq!(sources_kinds(&sb), vec!["upload"]);
    assert!(!state_file.exists());
    // Asked again, there is nothing left to adopt.
    assert_eq!(inst.adopt_upload(&lib, &id).unwrap(), None);
}

#[test]
fn an_upload_to_an_external_library_is_refused() {
    let sb = Sandbox::with_external();
    let before = folder_snapshot(&sb.external());
    let inst = sb.open();
    let desk = inst.upload_desk();
    let refused = desk.library("shared").unwrap_err().to_string();
    assert!(refused.contains("external library"), "{refused}");
    assert!(desk.library("nonesuch").unwrap().is_none());
    assert!(desk.library("family").unwrap().is_some());
    assert_eq!(folder_snapshot(&sb.external()), before);
}

#[test]
fn an_upload_of_what_is_in_the_trash_restores_it_and_is_a_duplicate() {
    let sb = Sandbox::new();
    sb.write("a.jpg", &photo(1));
    let inst = sb.open();
    inst.import("family", &sb.src()).unwrap();
    let asset = sb.asset_ids().remove(0);
    let op = Op::AssetTrash {
        assets: vec![asset.clone()],
    };
    inst.submit("family", op, None, "test").unwrap();
    let lib = family(&inst);
    let id = arrive(&inst, 1, "a.jpg", &photo(1), |_| {});
    assert_eq!(
        inst.complete_upload(&lib, &id).unwrap(),
        UploadOutcome::Duplicate { asset_id: asset }
    );
    assert_eq!(inst.status().unwrap().libraries[0].trashed, 0);
    assert!(staging(&sb).is_empty());
}

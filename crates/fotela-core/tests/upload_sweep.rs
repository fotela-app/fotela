//! Sweeping uploads left in staging (OpenSpec `upload-api`, brief 03).

use crate::common;

use common::*;
use fotela_core::Instance;
use fotela_core::upload::{UploadId, UploadState};
use fotela_protocol::LibraryId;
use std::io::Write;

const DAY: i64 = 24 * 3600 * 1000;
/// Late enough that a complete upload is no longer its request's to import.
const LATER: i64 = 60_000;

fn family(inst: &Instance) -> LibraryId {
    inst.upload_desk().library("family").unwrap().unwrap().library_id
}

fn state(name: &str, len: u64, updated_ms: i64) -> UploadState {
    UploadState {
        owner: None,
        name: name.to_owned(),
        length: Some(len),
        stated_hash: None,
        group: None,
        parts: 1,
        created_ms: updated_ms,
        updated_ms,
        offset: 0,
        complete: false,
        hash: None,
        guest: None,
    }
}

/// An upload with `bytes` on disk; `complete` marks it finished.
fn stage(
    inst: &Instance,
    n: u8,
    name: &str,
    bytes: &[u8],
    updated_ms: i64,
    complete: bool,
    edit: impl FnOnce(&mut UploadState),
) -> UploadId {
    let desk = inst.upload_desk();
    let lib = family(inst);
    let id = UploadId::from_bytes(&[n; 16]);
    let mut st = state(name, bytes.len() as u64, updated_ms);
    edit(&mut st);
    desk.create(&lib, &id, &st).unwrap();
    let mut w = desk.open_append(&lib, &id, 0).unwrap();
    w.write_all(bytes).unwrap();
    st.offset = w.sync().unwrap();
    st.complete = complete;
    desk.put_state(&lib, &id, &st).unwrap();
    id
}

fn staging(sb: &Sandbox) -> Vec<String> {
    let dir = sb.data().join("originals/family/.staging");
    let mut names: Vec<String> = std::fs::read_dir(&dir)
        .map(|it| it.map(|e| e.unwrap().file_name().into_string().unwrap()).collect())
        .unwrap_or_default();
    names.sort();
    names
}

fn group(s: &mut UploadState) {
    s.group = Some("live-1".into());
    s.parts = 2;
}

#[test]
fn a_complete_upload_that_was_never_imported_is_imported() {
    let sb = Sandbox::new();
    let inst = sb.open();
    stage(&inst, 1, "a.jpg", &photo(1), 0, true, |_| {});
    let report = inst.sweep_uploads(LATER, false).unwrap();
    assert_eq!((report.imported, report.alone, report.removed), (1, 0, 0));
    assert!(report.problems.is_empty(), "{:?}", report.problems);
    assert_eq!(sb.asset_ids().len(), 1);
    assert!(staging(&sb).is_empty());
}

#[test]
fn a_lonely_half_waits_a_day_and_is_then_imported_alone() {
    let sb = Sandbox::new();
    let inst = sb.open();
    stage(&inst, 1, "a.jpg", &photo(1), 0, true, group);
    let early = inst.sweep_uploads(DAY - 1, false).unwrap();
    assert_eq!(early, Default::default());
    assert!(sb.asset_ids().is_empty());
    let late = inst.sweep_uploads(DAY, false).unwrap();
    assert_eq!((late.imported, late.alone), (1, 1));
    assert_eq!(sb.asset_ids().len(), 1);
    assert!(staging(&sb).is_empty());
}

#[test]
fn two_complete_halves_are_imported_as_one_asset_once() {
    let sb = Sandbox::new();
    let inst = sb.open();
    stage(&inst, 1, "a.jpg", &photo(1), 0, true, group);
    stage(&inst, 2, "a.mov", &live_video(1), 0, true, group);
    let report = inst.sweep_uploads(LATER, false).unwrap();
    assert_eq!((report.imported, report.alone), (2, 0));
    assert!(report.problems.is_empty(), "{:?}", report.problems);
    assert_eq!(sb.asset_ids().len(), 1);
    assert!(staging(&sb).is_empty());
}

#[test]
fn a_half_sent_twice_is_no_pair_for_the_sweep_and_waits_on_for_the_other() {
    let sb = Sandbox::new();
    let inst = sb.open();
    stage(&inst, 1, "a.jpg", &photo(1), 0, true, group);
    let later = stage(&inst, 2, "a.jpg", &photo(1), 1, true, group);
    let report = inst.sweep_uploads(LATER + 1, false).unwrap();
    assert_eq!((report.imported, report.removed), (0, 1));
    assert!(report.problems.is_empty(), "{:?}", report.problems);
    assert!(sb.asset_ids().is_empty());
    assert_eq!(staging(&sb), vec![format!("u-{later}.json"), format!("u-{later}.upload")]);
    // With the video there too, all three are one Live Photo.
    stage(&inst, 3, "a.jpg", &photo(1), 2, true, group);
    stage(&inst, 4, "a.mov", &live_video(1), 2, true, group);
    let report = inst.sweep_uploads(LATER + 2, false).unwrap();
    assert_eq!((report.imported, report.removed, report.alone), (2, 1, 0));
    assert_eq!(sb.asset_ids().len(), 1);
    assert!(staging(&sb).is_empty());
}

#[test]
fn an_abandoned_upload_is_removed_after_a_week_and_not_before() {
    let sb = Sandbox::new();
    let inst = sb.open();
    stage(&inst, 1, "a.jpg", &photo(1), 0, false, |_| {});
    let early = inst.sweep_uploads(7 * DAY - 1, false).unwrap();
    assert_eq!(early.removed, 0);
    assert_eq!(staging(&sb).len(), 2);
    let late = inst.sweep_uploads(7 * DAY, false).unwrap();
    assert_eq!(late.removed, 1);
    assert!(staging(&sb).is_empty());
}

#[test]
fn bytes_without_a_state_file_are_removed_at_start_and_left_to_a_new_upload_after_it() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let id = stage(&inst, 1, "a.jpg", &photo(1), 0, false, |_| {});
    std::fs::remove_file(sb.data().join(format!("originals/family/.staging/u-{id}.json"))).unwrap();
    assert_eq!(staging(&sb).len(), 1);
    // An upload that begins makes its bytes first, and its state a moment later.
    assert_eq!(inst.sweep_uploads(7 * DAY, false).unwrap(), Default::default());
    assert_eq!(staging(&sb).len(), 1);
    let report = inst.sweep_uploads(10, true).unwrap();
    assert_eq!(report.removed, 1);
    assert!(staging(&sb).is_empty());
}

#[test]
fn at_start_the_bytes_are_cut_back_to_the_recorded_offset() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let desk = inst.upload_desk();
    let lib = family(&inst);
    let id = UploadId::from_bytes(&[1; 16]);
    let mut st = state("a.jpg", 100, 0);
    desk.create(&lib, &id, &st).unwrap();
    let mut w = desk.open_append(&lib, &id, 0).unwrap();
    w.write_all(&[7u8; 10]).unwrap();
    st.offset = 6;
    desk.put_state(&lib, &id, &st).unwrap();
    drop(w);
    let bytes = sb.data().join(format!("originals/family/.staging/u-{id}.upload"));
    inst.sweep_uploads(10, false).unwrap();
    assert_eq!(std::fs::metadata(&bytes).unwrap().len(), 10);
    inst.sweep_uploads(10, true).unwrap();
    assert_eq!(std::fs::metadata(&bytes).unwrap().len(), 6);
}

#[test]
fn a_problem_with_one_upload_does_not_stop_the_others() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let bad = stage(&inst, 1, "a.jpg", &photo(1), 0, true, |_| {});
    stage(&inst, 2, "b.jpg", &photo(2), 0, true, |_| {});
    std::fs::write(sb.data().join(format!("originals/family/.staging/u-{bad}.json")), b"not json").unwrap();
    let report = inst.sweep_uploads(LATER, false).unwrap();
    assert_eq!(report.imported, 1);
    assert_eq!(report.problems.len(), 1, "{:?}", report.problems);
    assert_eq!(sb.asset_ids().len(), 1);
}

#[test]
fn a_complete_upload_changed_a_moment_ago_is_left_to_its_request() {
    let sb = Sandbox::new();
    let inst = sb.open();
    stage(&inst, 1, "a.jpg", &photo(1), 0, true, |_| {});
    let report = inst.sweep_uploads(LATER - 1, false).unwrap();
    assert_eq!(report, Default::default());
    assert!(sb.asset_ids().is_empty());
    assert_eq!(staging(&sb).len(), 2);
}

#[test]
fn at_start_a_complete_upload_is_imported_however_recent() {
    let sb = Sandbox::new();
    let inst = sb.open();
    stage(&inst, 1, "a.jpg", &photo(1), 0, true, |_| {});
    let report = inst.sweep_uploads(1, true).unwrap();
    assert_eq!(report.imported, 1);
    assert_eq!(sb.asset_ids().len(), 1);
}

#[test]
fn an_old_half_whose_partner_was_just_completed_is_left_to_that_partners_request() {
    let sb = Sandbox::new();
    let inst = sb.open();
    stage(&inst, 1, "a.jpg", &photo(1), 0, true, group);
    stage(&inst, 2, "a.mov", &live_video(1), DAY, true, group);
    let report = inst.sweep_uploads(DAY + 1, false).unwrap();
    assert_eq!(report, Default::default());
    assert!(sb.asset_ids().is_empty());
    assert_eq!(staging(&sb).len(), 4);
    // A minute later the pair is the sweep's.
    let later = inst.sweep_uploads(DAY + LATER, false).unwrap();
    assert_eq!((later.imported, later.alone), (2, 0));
    assert_eq!(sb.asset_ids().len(), 1);
}

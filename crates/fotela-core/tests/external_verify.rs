//! `verify` of an external library: what the user did to the folder is
//! reported as that, and verify writes nothing, in the folder or outside it.

use crate::common;
use common::*;
use fotela_core::{ScanOptions, VerifyOptions, VerifyReport};
use std::fs;
use std::path::PathBuf;

const FULL: VerifyOptions = VerifyOptions { full: true };

/// Three scanned photos in an external library.
fn scanned() -> Sandbox {
    let sb = Sandbox::with_external();
    for n in 0..3 {
        fs::write(sb.external().join(format!("{n}.jpg")), photo(n)).unwrap();
    }
    sb.open().scan("shared", ScanOptions::default()).unwrap();
    sb
}

fn data_snapshot(sb: &Sandbox) -> Vec<(String, Vec<u8>)> {
    let root = sb.data();
    list(&root)
        .into_iter()
        .filter(|p| p != "LOCK" && !p.ends_with("-wal") && !p.ends_with("-shm"))
        .map(|p| {
            let bytes = fs::read(root.join(&p)).unwrap();
            (p, bytes)
        })
        .collect()
}

/// Both flavours of verify on the library `shared`; nothing on disk moves.
fn verify(sb: &Sandbox) -> (VerifyReport, VerifyReport) {
    let folder = sb.external().exists().then(|| folder_snapshot(&sb.external()));
    let data = data_snapshot(sb);
    let inst = sb.open_read_only();
    let quick = inst.verify(Some("shared"), VerifyOptions::default()).unwrap();
    let full = inst.verify(Some("shared"), FULL).unwrap();
    drop(inst);
    assert_eq!(data_snapshot(sb), data, "verify writes nothing to the data directory");
    if let Some(folder) = folder {
        assert_eq!(folder_snapshot(&sb.external()), folder, "verify leaves the folder alone");
    }
    (quick, full)
}

fn kinds(report: &VerifyReport) -> Vec<&'static str> {
    let mut k: Vec<&str> = report.errors.iter().map(|e| e.kind).collect();
    k.sort();
    k.dedup();
    k
}

fn first_file(sb: &Sandbox) -> PathBuf {
    sb.external().join("0.jpg")
}

#[test]
fn a_scanned_external_library_verifies_clean_quick_and_full() {
    let sb = scanned();
    let (quick, full) = verify(&sb);
    for report in [&quick, &full] {
        assert!(report.ok() && report.warnings.is_empty(), "{report:#?}");
    }
    assert_eq!(full.blobs_hashed, 3);
}

#[test]
fn a_file_removed_from_the_folder_is_external_missing() {
    let sb = scanned();
    fs::remove_file(first_file(&sb)).unwrap();
    let (quick, full) = verify(&sb);
    assert_eq!(kinds(&quick), ["external-missing"]);
    assert_eq!(kinds(&full), ["external-missing"]);
    assert!(quick.errors[0].detail.contains("run `fotela scan`"), "{:?}", quick.errors[0]);
}

#[test]
fn a_file_cut_short_is_external_changed() {
    let sb = scanned();
    let data = fs::read(first_file(&sb)).unwrap();
    fs::write(first_file(&sb), &data[..data.len() - 1]).unwrap();
    let (quick, full) = verify(&sb);
    assert_eq!(kinds(&quick), ["external-changed"]);
    assert_eq!(kinds(&full), ["external-changed"]);
    assert!(
        quick.errors[0].detail.contains("bytes in the folder"),
        "{:?}",
        quick.errors[0]
    );
}

#[test]
fn a_file_with_other_bytes_of_the_same_length_is_external_changed_only_in_a_full_verify() {
    let sb = scanned();
    let mut data = fs::read(first_file(&sb)).unwrap();
    let last = data.len() - 3;
    data[last] ^= 0x01;
    fs::write(first_file(&sb), &data).unwrap();
    let (_, full) = verify(&sb);
    assert_eq!(kinds(&full), ["external-changed"]);
    assert!(full.errors[0].detail.contains("fotela scan --full"), "{:?}", full.errors[0]);
}

#[test]
fn a_file_not_scanned_yet_is_not_reported() {
    let sb = scanned();
    fs::write(sb.external().join("new.jpg"), photo(50)).unwrap();
    let (quick, full) = verify(&sb);
    for report in [&quick, &full] {
        assert!(report.ok() && report.warnings.is_empty(), "{report:#?}");
    }
}

#[test]
fn a_folder_that_is_gone_is_one_library_offline_warning_and_no_error() {
    let sb = scanned();
    fs::rename(sb.external(), sb.dir.path().join("unmounted")).unwrap();
    let (quick, full) = verify(&sb);
    for report in [&quick, &full] {
        assert!(report.ok(), "{report:#?}");
        assert_eq!(report.warnings.len(), 1, "{report:#?}");
        assert_eq!(report.warnings[0].kind, "library-offline");
        assert_eq!(report.warnings[0].subject, "shared");
        assert_eq!(report.sidecars, 3);
    }
}

#[test]
fn verify_leaves_the_folder_and_the_data_directory_exactly_as_they_were() {
    let sb = scanned();
    fs::remove_file(sb.external().join("1.jpg")).unwrap();
    fs::write(sb.external().join("new.jpg"), photo(50)).unwrap();
    // `verify` itself compares both snapshots before and after.
    let (_, full) = verify(&sb);
    assert_eq!(kinds(&full), ["external-missing"]);
}

#[test]
fn an_internal_library_still_reports_missing_blob_and_orphan_original() {
    let sb = Sandbox::new();
    for n in 0..3 {
        sb.write(&format!("{n}.jpg"), &photo(n));
    }
    sb.open().import("family", &sb.src()).unwrap();
    let originals = sb.originals();
    let root = sb.data().join("originals/family");
    fs::remove_file(root.join(&originals[0])).unwrap();
    let stray = root.join(&originals[1]).with_file_name("stray.jpg");
    fs::write(&stray, photo(77)).unwrap();
    let report = sb.open_read_only().verify(Some("family"), FULL).unwrap();
    let mut k: Vec<&str> = report.errors.iter().map(|e| e.kind).collect();
    k.sort();
    assert_eq!(k, ["missing-blob", "orphan-original"], "{report:#?}");
}

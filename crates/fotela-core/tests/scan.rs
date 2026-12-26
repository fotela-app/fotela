//! `scan`, the importer of an external library: what it makes of a folder,
//! and that it leaves the folder exactly as it was.

use crate::common;
use common::*;
use fotela_core::{Error, Instance, ScanOptions, ScanReport, ThumbSize, Viewer};
use fotela_media::testkit::{JpegSpec, photo_jpeg};
use std::fs;
use std::path::PathBuf;

fn put(sb: &Sandbox, rel: &str, bytes: &[u8]) -> PathBuf {
    let path = sb.external().join(rel);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, bytes).unwrap();
    path
}

/// A photo that decodes.
fn real_photo(n: u32) -> Vec<u8> {
    let date = format!("2021:03:{:02} 10:00:00", 1 + n);
    photo_jpeg(
        &JpegSpec {
            date_time_original: Some(&date),
            payload: format!("real {n}").as_bytes(),
            ..Default::default()
        },
        400,
        200,
    )
}

/// Four photos in folders, a video, a picture without a date, a dot-file
/// and a file that is not a photo.
fn folder() -> Sandbox {
    let sb = Sandbox::with_external();
    put(&sb, "a.jpg", &photo(1));
    put(&sb, "2019/trip/b.jpg", &photo(2));
    put(&sb, "2019/trip/c.jpg", &photo(3));
    put(&sb, "2019/d.jpg", &real_photo(0));
    put(&sb, "2019/clip.mov", &long_video(1));
    put(&sb, "shots/one.png", &screenshot(1));
    put(&sb, ".DS_Store", b"finder");
    put(&sb, "notes.txt", b"not a photo");
    sb
}

const MEDIA: u64 = 6;
const FILES: u64 = 7;

fn scan(inst: &Instance) -> ScanReport {
    inst.scan("shared", ScanOptions::default()).unwrap()
}

fn sidecars(sb: &Sandbox) -> Vec<(String, String)> {
    sb.sidecars_of("shared")
}

fn half_done(sb: &Sandbox) -> bool {
    sb.data()
        .join("meta")
        .join(sb.folder_of("shared"))
        .join(".importing")
        .exists()
}

fn assets(inst: &Instance) -> u64 {
    let status = inst.status().unwrap();
    status.libraries.iter().find(|l| l.slug == "shared").unwrap().assets
}

#[test]
fn a_scan_leaves_every_file_in_the_folder_exactly_as_it_was() {
    let sb = folder();
    let before = folder_snapshot(&sb.external());
    let inst = sb.open();
    let report = scan(&inst);
    assert_eq!(report.assets, MEDIA, "{report:?}");
    scan(&inst);
    inst.scan(
        "shared",
        ScanOptions {
            full: true,
            accept_empty: false,
            from_page: false,
        },
    )
    .unwrap();
    assert_eq!(
        folder_snapshot(&sb.external()),
        before,
        "names, sizes, times and bytes; nothing new, dot-files included"
    );
}

#[test]
fn every_photo_and_video_becomes_one_asset_whose_sidecar_is_keyed_by_its_id() {
    let sb = folder();
    let inst = sb.open();
    let report = scan(&inst);
    assert_eq!(
        (report.scanned, report.hashed, report.assets, report.duplicates),
        (FILES, FILES, MEDIA, 0),
        "{report:?}"
    );
    assert_eq!(report.failed, []);
    assert_eq!(assets(&inst), MEDIA);
    let sidecars = sidecars(&sb);
    assert_eq!(sidecars.len() as u64, MEDIA);
    let mut names = Vec::new();
    for (rel, text) in &sidecars {
        let v: serde_json::Value = serde_json::from_str(text).unwrap();
        let id = v["asset_id"].as_str().unwrap();
        // Encrypted, the name is made from the id with a key.
        match encrypted() {
            true => assert!(rel.len() == 64 && !rel.contains(id), "{rel}"),
            false => assert_eq!(rel, &format!("by-id/{id}.json")),
        }
        let blobs = v["blobs"].as_array().unwrap();
        assert_eq!(blobs.len(), 1, "one file, one asset: nothing is paired");
        assert_eq!(blobs[0]["role"], "primary");
        assert!(blobs[0]["locator"].as_str().unwrap().starts_with("x:"));
        assert_eq!(v["sources"][0]["kind"], "scan");
        names.push(blobs[0]["original_name"].as_str().unwrap().to_owned());
    }
    names.sort();
    assert_eq!(names, ["a.jpg", "b.jpg", "c.jpg", "clip.mov", "d.jpg", "one.png"]);
    assert!(
        !sb.data().join("originals").join(sb.folder_of("shared")).exists(),
        "nothing was copied in"
    );
    assert!(!half_done(&sb));
}

#[test]
fn scanning_twice_changes_nothing_and_hashes_nothing() {
    let sb = folder();
    let inst = sb.open();
    scan(&inst);
    let (sidecars_before, dump) = (sidecars(&sb), inst.dump().unwrap());
    let data_before = list(&sb.data().join("meta"));
    let again = scan(&inst);
    assert_eq!(
        (again.scanned, again.hashed, again.assets, again.duplicates),
        (FILES, 0, 0, MEDIA),
        "{again:?}"
    );
    assert_eq!((again.moved, again.missing, again.found), (0, 0, 0));
    assert_eq!(again.skipped.len(), 1, "the text file is still listed: {again:?}");
    assert_eq!(sidecars(&sb), sidecars_before);
    assert_eq!(inst.dump().unwrap(), dump);
    assert_eq!(list(&sb.data().join("meta")), data_before);
    // Another process, later: the same.
    drop(inst);
    assert_eq!(scan(&sb.open()).hashed, 0);
}

#[test]
fn a_full_scan_hashes_every_file_again() {
    let sb = folder();
    let inst = sb.open();
    scan(&inst);
    let dump = inst.dump().unwrap();
    let full = inst
        .scan(
            "shared",
            ScanOptions {
                full: true,
                accept_empty: false,
                from_page: false,
            },
        )
        .unwrap();
    assert_eq!((full.hashed, full.assets, full.duplicates), (FILES, 0, MEDIA), "{full:?}");
    assert_eq!(inst.dump().unwrap(), dump);
}

#[test]
fn a_file_that_changed_size_or_time_is_read_again_and_no_other() {
    let sb = folder();
    let inst = sb.open();
    scan(&inst);
    // The same bytes written again: a new time, the same content.
    put(&sb, "a.jpg", &photo(1));
    let file = fs::File::options().write(true).open(sb.external().join("a.jpg")).unwrap();
    file.set_modified(std::time::SystemTime::now() + std::time::Duration::from_secs(5))
        .unwrap();
    drop(file);
    let again = scan(&inst);
    assert_eq!((again.hashed, again.assets, again.duplicates), (1, 0, MEDIA), "{again:?}");
    assert_eq!(scan(&inst).hashed, 0, "and the new time is remembered");
}

#[test]
fn two_copies_of_a_file_are_one_asset() {
    let sb = folder();
    put(&sb, "copies/a again.jpg", &photo(1));
    let inst = sb.open();
    let report = scan(&inst);
    assert_eq!((report.assets, report.duplicates), (MEDIA, 1), "{report:?}");
    assert_eq!(assets(&inst), MEDIA);
    let again = scan(&inst);
    assert_eq!((again.assets, again.duplicates, again.moved), (0, MEDIA + 1, 0), "{again:?}");
}

#[test]
fn files_that_are_not_photos_are_listed_and_left_out() {
    let sb = folder();
    put(&sb, "empty.jpg", b"");
    let report = scan(&sb.open());
    let mut skipped: Vec<(String, String)> = report.skipped.into_iter().map(|s| (s.path, s.reason)).collect();
    skipped.sort();
    assert_eq!(skipped.len(), 2, "{skipped:?}");
    assert!(
        skipped[0].0.ends_with("empty.jpg") && skipped[0].1 == "empty file",
        "{skipped:?}"
    );
    assert!(
        skipped[1].0.ends_with("notes.txt") && skipped[1].1 == "not a photo or video",
        "{skipped:?}"
    );
    assert!(
        !skipped.iter().any(|(path, _)| path.contains(".DS_Store")),
        "dot-files are not looked at"
    );
    assert_eq!(report.failed, []);
}

#[test]
fn a_scan_of_an_internal_library_is_refused() {
    let sb = folder();
    match sb.open().scan("family", ScanOptions::default()) {
        Err(Error::Rejected(why)) => assert!(why.contains("fotela import"), "{why}"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_missing_folder_stops_the_scan_and_changes_nothing() {
    let sb = folder();
    let inst = sb.open();
    scan(&inst);
    let (meta, dump) = (list(&sb.data().join("meta")), inst.dump().unwrap());
    let sidecars_before = sidecars(&sb);
    let away = sb.dir.path().join("unmounted");
    fs::rename(sb.external(), &away).unwrap();
    for options in [
        ScanOptions::default(),
        ScanOptions {
            full: true,
            accept_empty: true,
            from_page: false,
        },
    ] {
        match inst.scan("shared", options) {
            Err(Error::Environment(why)) => assert!(why.contains("offline"), "{why}"),
            other => panic!("{other:?}"),
        }
    }
    assert_eq!(
        list(&sb.data().join("meta")),
        meta,
        "no sidecar or journal file appeared or went"
    );
    assert_eq!(sidecars(&sb), sidecars_before);
    assert_eq!(inst.dump().unwrap(), dump, "nothing is tagged as missing");
    assert!(!sb.external().exists(), "and the folder is not created");
    // Back again: as if nothing had happened, and nothing is read.
    fs::rename(&away, sb.external()).unwrap();
    let back = scan(&inst);
    assert_eq!((back.hashed, back.missing, back.assets), (0, 0, 0), "{back:?}");
}

#[test]
fn an_emptied_folder_stops_the_scan_unless_accepted() {
    let sb = folder();
    let inst = sb.open();
    scan(&inst);
    let dump = inst.dump().unwrap();
    // What an unmounted disk leaves behind: the mount point, empty.
    fs::rename(sb.external(), sb.dir.path().join("elsewhere")).unwrap();
    fs::create_dir(sb.external()).unwrap();
    match inst.scan("shared", ScanOptions::default()) {
        Err(Error::Environment(why)) => assert!(why.contains("offline") && why.contains("--accept-empty"), "{why}"),
        other => panic!("{other:?}"),
    }
    assert_eq!(inst.dump().unwrap(), dump);
    let accepted = inst
        .scan(
            "shared",
            ScanOptions {
                full: false,
                accept_empty: true,
                from_page: false,
            },
        )
        .unwrap();
    assert_eq!((accepted.scanned, accepted.missing), (0, MEDIA), "{accepted:?}");
    // A library that has nothing yet may well have an empty folder.
    let fresh = Sandbox::with_external();
    assert_eq!(scan(&fresh.open()), ScanReport::default());
}

#[test]
fn the_rebuilt_index_equals_the_live_one_after_a_scan() {
    let sb = folder();
    let mut inst = sb.open();
    scan(&inst);
    let dump = inst.dump().unwrap();
    inst.rebuild_index().unwrap();
    assert_eq!(inst.dump().unwrap(), dump);
    // The rebuilt index has forgotten what the scan read: one more reading,
    // and the same library.
    let after = scan(&inst);
    assert_eq!((after.hashed, after.assets, after.duplicates), (FILES, 0, MEDIA), "{after:?}");
    assert_eq!(inst.dump().unwrap(), dump);
    assert_eq!(scan(&inst).hashed, 0);
}

#[test]
fn an_external_asset_has_a_thumbnail_and_serves_its_original() {
    let sb = folder();
    let inst = sb.open();
    scan(&inst);
    let before = folder_snapshot(&sb.external());
    let viewer = Viewer::beside(&inst).unwrap();
    let page = viewer.timeline("shared", false, None, 50).unwrap();
    assert_eq!(page.items.len(), 5, "the dated ones");
    let item = page.items.iter().find(|i| i.name.as_deref() == Some("d.jpg")).unwrap();
    let thumb = viewer.thumbnail(&item.id, ThumbSize::Tile).unwrap().expect("a thumbnail");
    assert!(thumb.bytes.starts_with(&[0xFF, 0xD8]));
    let mut original = viewer.original(&item.id).unwrap().expect("an original");
    let mut bytes = Vec::new();
    std::io::Read::read_to_end(&mut original.reader, &mut bytes).unwrap();
    assert_eq!(bytes, real_photo(0));
    assert_eq!(original.name.as_deref(), Some("d.jpg"));
    assert_eq!(folder_snapshot(&sb.external()), before, "viewing writes nothing there");
    assert!(
        sb.data().join("derived").exists(),
        "the thumbnail is cached in the data directory"
    );
}

/// The steps a server takes one at a time (OpenSpec `admin-console`, D5):
/// reading touches nothing of fotela's, a step writes one part at most
/// (`batch_files` is 4 here), and a folder that goes away between two parts
/// ends the scan with a message naming it, keeping what was done.
#[test]
fn a_scan_in_steps_reads_without_writing_records_a_part_at_a_time_and_ends_when_the_folder_goes_away() {
    let sb = folder();
    let mut inst = sb.open();
    let meta = || list(&sb.data().join("meta"));
    let mut run = inst.scan_begin("shared", ScanOptions::default()).unwrap();
    let untouched = meta();
    run.read().unwrap();
    assert_eq!(meta(), untouched, "listing the folder writes nothing");
    assert_eq!(run.progress(), (0, FILES));
    assert!(run.step(&inst).unwrap(), "the first part is planned");
    run.read().unwrap();
    assert_eq!(meta(), untouched, "reading the files writes nothing");
    assert!(run.step(&inst).unwrap());
    // The walk's first four: 2019/clip.mov, 2019/d.jpg, 2019/trip/b.jpg and c.jpg.
    assert_eq!(sidecars(&sb).len(), 4, "one part, and one part only, is recorded");
    assert_eq!(run.progress(), (4, FILES));

    // As recorded: on Windows the temporary folder's short name is expanded.
    let named = sb.external().canonicalize().unwrap();
    let away = sb.dir.path().join("unmounted");
    fs::rename(sb.external(), &away).unwrap();
    let why = match run.read() {
        Err(Error::Environment(why)) => why,
        other => panic!("{other:?}"),
    };
    assert!(why.contains("went offline"), "{why}");
    assert!(why.contains(named.to_str().unwrap()), "the folder is named: {why}");
    let report = run.finish(&inst).unwrap();
    assert_eq!(report.assets, 4, "{report:?}");
    assert!(!half_done(&sb), "what was written is in the index");
    assert_eq!(assets(&inst), 4);
    let dump = inst.dump().unwrap();
    inst.rebuild_index().unwrap();
    assert_eq!(inst.dump().unwrap(), dump, "the live index is the rebuilt one");

    fs::rename(&away, sb.external()).unwrap();
    // The rebuild forgot what was read: the four made before are read again, and are known.
    let rest = scan(&inst);
    assert_eq!((rest.assets, rest.duplicates), (MEDIA - 4, 4), "{rest:?}");
    assert_eq!(assets(&inst), MEDIA);
}

use crate::common;
use common::*;
use fotela_core::{Instance, VerifyOptions};
use std::fs;

const FULL: VerifyOptions = VerifyOptions { full: true };

#[test]
fn import_writes_the_documented_layout() {
    let sb = Sandbox::new();
    sb.write("trip/IMG_0001.HEIC.jpg", &photo(1));
    sb.write("shot.PNG", &screenshot(1));
    sb.write("notes.txt", b"not a photo");
    sb.write(".hidden.jpg", &photo(2));
    sb.write("empty.jpg", b"");
    let inst = sb.open();
    let report = inst.import("family", &sb.src()).unwrap();
    assert_eq!((report.scanned, report.assets, report.blobs, report.duplicates), (4, 2, 2, 0));
    assert_eq!(report.skipped.len(), 2, "{:?}", report.skipped);
    assert!(report.failed.is_empty());

    let originals = sb.originals();
    assert_eq!(originals.len(), 2);
    // Named by content: capture time and hash, canonical extension.
    assert!(
        originals[0].starts_with("2019/06/20190602-080001-") && originals[0].ends_with(".jpg"),
        "{originals:?}"
    );
    assert!(
        originals[1].starts_with("undated/") && originals[1].ends_with(".png"),
        "{originals:?}"
    );
    // The original is stored byte for byte.
    assert_eq!(
        fs::read(sb.data().join("originals/family").join(&originals[0])).unwrap(),
        photo(1)
    );
    // One sidecar per asset, mirroring the original's path.
    assert_eq!(
        sb.sidecars(),
        originals.iter().map(|o| format!("{o}.json")).collect::<Vec<_>>()
    );

    let report = inst.verify(None, FULL).unwrap();
    assert!(report.ok() && report.warnings.is_empty(), "{report:#?}");
    assert_eq!((report.sidecars, report.blobs, report.blobs_hashed), (2, 2, 2));
}

#[test]
fn importing_three_times_changes_nothing() {
    let sb = Sandbox::new();
    for n in 0..10 {
        sb.write(&format!("a/{n}.jpg"), &photo(n));
    }
    sb.write("a/dup-of-3.jpg", &photo(3));
    sb.write("IMG_7.HEIC", &photo(100));
    sb.write("IMG_7.MOV", &live_video(100));

    let first = sb.open().import("family", &sb.src()).unwrap();
    assert_eq!((first.assets, first.blobs, first.duplicates), (11, 12, 1));
    let snapshot = |sb: &Sandbox| -> Vec<(String, String)> {
        let root = sb.data();
        list(&root)
            .into_iter()
            .filter(|p| p.starts_with("meta/") || p.starts_with("originals/"))
            .map(|p| {
                (
                    p.clone(),
                    blake3::hash(&fs::read(root.join(&p)).unwrap()).to_hex().to_string(),
                )
            })
            .collect()
    };
    let before = snapshot(&sb);
    let dump = sb.open_read_only().dump().unwrap();

    for _ in 0..2 {
        // A new process each time: new clock readings, new id range.
        let again = sb.open().import("family", &sb.src()).unwrap();
        assert_eq!((again.assets, again.blobs, again.duplicates), (0, 0, 13));
        assert_eq!(snapshot(&sb), before, "truth files are byte-identical");
        assert_eq!(sb.open_read_only().dump().unwrap(), dump);
    }
    assert!(sb.open_read_only().verify(None, FULL).unwrap().ok());
}

#[test]
fn the_same_file_gets_the_same_name_wherever_it_comes_from() {
    let name_of = |rel: &str, mtime_shift: u64| -> Vec<String> {
        let sb = Sandbox::new();
        let path = sb.write(rel, &photo(7));
        let when = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000 + mtime_shift);
        fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(when)
            .unwrap();
        sb.write("x/also.png", &screenshot(7));
        sb.open().import("family", &sb.src()).unwrap();
        sb.originals()
    };
    let a = name_of("IMG_0007.JPG", 0);
    let b = name_of("deep/down/renamed copy (2).jpeg", 86_400 * 365);
    assert_eq!(a, b);
    assert_eq!(a.len(), 2);
}

#[test]
fn live_photos_pair_by_name_and_duration() {
    let sb = Sandbox::new();
    sb.write("IMG_1.HEIC", &photo(1));
    sb.write("IMG_1.MOV", &live_video(1));
    // Same stem, but a minute long: an ordinary video that happens to share a name.
    sb.write("IMG_2.JPG", &photo(2));
    sb.write("IMG_2.MOV", &long_video(2));
    // Same stem in another directory: not a pair.
    sb.write("a/IMG_3.JPG", &photo(3));
    sb.write("b/IMG_3.MOV", &live_video(3));
    // Three files share a stem: ambiguous, left separate.
    sb.write("IMG_4.JPG", &photo(4));
    sb.write("IMG_4.PNG", &screenshot(4));
    sb.write("IMG_4.MOV", &live_video(4));

    let inst = sb.open();
    let report = inst.import("family", &sb.src()).unwrap();
    assert_eq!((report.assets, report.blobs), (8, 9));

    let originals = sb.originals();
    let movs: Vec<&String> = originals.iter().filter(|o| o.ends_with(".mov")).collect();
    assert_eq!(movs.len(), 4);
    // Exactly one video borrows a still's name.
    let borrowed: Vec<&&String> = movs
        .iter()
        .filter(|m| originals.contains(&m.replace(".mov", ".jpg")))
        .collect();
    assert_eq!(borrowed.len(), 1, "{originals:?}");
    let sidecar = fs::read_to_string(
        sb.data()
            .join("meta/family/assets")
            .join(borrowed[0].replace(".mov", ".jpg.json")),
    )
    .unwrap();
    assert!(
        sidecar.contains("\"role\": \"live_video\"") && sidecar.contains("\"original_name\": \"IMG_1.MOV\""),
        "{sidecar}"
    );
    assert!(
        !sb.sidecars().contains(&format!("{}.json", borrowed[0])),
        "the paired video has no sidecar of its own"
    );
    assert!(inst.verify(None, FULL).unwrap().ok());
}

#[test]
fn a_missing_or_damaged_original_is_healed_by_importing_it_again() {
    let sb = Sandbox::new();
    sb.write("a.jpg", &photo(1));
    sb.write("b.jpg", &photo(2));
    sb.open().import("family", &sb.src()).unwrap();
    let originals = sb.originals();
    let root = sb.data().join("originals/family");
    fs::remove_file(root.join(&originals[0])).unwrap();
    fs::write(root.join(&originals[1]), b"truncated").unwrap();

    let report = sb.open_read_only().verify(None, FULL).unwrap();
    let kinds: Vec<&str> = report.errors.iter().map(|e| e.kind).collect();
    assert_eq!(kinds, ["missing-blob", "size-mismatch"], "{report:#?}");

    let sidecars_before: Vec<Vec<u8>> = sb
        .sidecars()
        .iter()
        .map(|s| fs::read(sb.data().join("meta/family/assets").join(s)).unwrap())
        .collect();
    let healed = sb.open().import("family", &sb.src()).unwrap();
    assert_eq!((healed.healed, healed.assets, healed.duplicates), (2, 0, 0));
    assert_eq!(sb.originals(), originals);
    let sidecars_after: Vec<Vec<u8>> = sb
        .sidecars()
        .iter()
        .map(|s| fs::read(sb.data().join("meta/family/assets").join(s)).unwrap())
        .collect();
    assert_eq!(sidecars_before, sidecars_after, "healing does not touch sidecars");
    assert!(sb.open_read_only().verify(None, FULL).unwrap().ok());
}

#[test]
fn an_index_that_forgot_an_asset_does_not_give_it_a_new_id() {
    let sb = Sandbox::new();
    sb.write("a.jpg", &photo(1));
    // Keep a copy of the index from before the import...
    let db = sb.data().join("db/index.db");
    drop(sb.open());
    let old_index = fs::read(&db).unwrap();
    sb.open().import("family", &sb.src()).unwrap();
    let ids = sb.asset_ids();
    // ...and put it back, as restoring an old backup of db/ would.
    for suffix in ["-wal", "-shm"] {
        let _ = fs::remove_file(format!("{}{suffix}", db.display()));
    }
    fs::write(&db, old_index).unwrap();

    let report = sb.open().import("family", &sb.src()).unwrap();
    assert_eq!(report.assets, 0);
    assert_eq!(sb.asset_ids(), ids, "the existing sidecar stays the truth");
    assert!(sb.open_read_only().verify(None, FULL).unwrap().ok());
}

#[test]
fn refuses_what_it_should() {
    let sb = Sandbox::new();
    sb.write("a.jpg", &photo(1));
    let inst = sb.open();
    assert!(inst.import("nope", &sb.src()).is_err(), "unknown library");
    assert!(
        inst.import("family", &sb.data()).is_err(),
        "importing the data directory into itself"
    );
    assert!(
        inst.import("family", sb.dir.path()).is_err(),
        "source containing the data directory"
    );
    assert!(inst.import("family", &sb.src().join("missing")).is_err());
    assert!(Instance::open(&sb.data(), env(50)).is_err(), "a second writer is locked out");
    assert!(
        Instance::open_read_only(&sb.data(), env(51)).is_err(),
        "and so is a reader, while a writer is active"
    );
    drop(inst);
    assert!(Instance::init(&sb.data(), &env(52)).is_err(), "init never overwrites");
    assert!(Instance::open(&sb.src(), env(53)).is_err(), "not a data directory");

    // A data directory written by a newer format is not touched.
    let doc = sb.data().join("instance.json");
    let newer = fs::read_to_string(&doc)
        .unwrap()
        .replace("\"format_version\": 1", "\"format_version\": 2");
    fs::write(&doc, newer).unwrap();
    assert!(Instance::open(&sb.data(), env(54)).is_err());
    assert!(Instance::open_read_only(&sb.data(), env(55)).is_err());
}

/// The records of the family journal, as text lines.
fn journal(sb: &Sandbox) -> Vec<String> {
    let dir = sb.data().join("meta/family/journal");
    list(&dir)
        .iter()
        .flat_map(|f| {
            fs::read_to_string(dir.join(f))
                .unwrap()
                .lines()
                .skip(1)
                .map(str::to_owned)
                .collect::<Vec<_>>()
        })
        .collect()
}

fn trash(inst: &fotela_core::Instance, slug: &str, ids: &[&str]) {
    let op = fotela_protocol::Op::AssetTrash {
        assets: ids.iter().map(|id| (*id).to_owned()).collect(),
    };
    inst.submit(slug, op, None, "user:test").unwrap();
}

#[test]
fn importing_what_is_in_the_trash_restores_the_same_asset_once() {
    let sb = Sandbox::new();
    for n in 0..6 {
        sb.write(&format!("{n}.jpg"), &photo(n));
    }
    sb.write("IMG_7.HEIC", &photo(100));
    sb.write("IMG_7.MOV", &live_video(100));
    let inst = sb.open();
    inst.import("family", &sb.src()).unwrap();
    let ids = sb.asset_ids();
    let shown = inst.dump().unwrap();
    let all: Vec<&str> = ids.iter().map(String::as_str).collect();
    trash(&inst, "family", &all);
    assert_ne!(inst.dump().unwrap(), shown);

    let report = inst.import("family", &sb.src()).unwrap();
    assert_eq!((report.assets, report.restored, report.duplicates), (0, 7, 8));
    assert_eq!(sb.asset_ids(), ids);
    let records = journal(&sb);
    assert!(
        records
            .iter()
            .any(|r| r.contains("asset.restore") && r.contains("\"actor\":\"import\""))
    );
    assert_eq!(inst.status().unwrap().libraries[0].trashed, 0);

    // Nothing is in the trash any more: importing again records nothing.
    let again = inst.import("family", &sb.src()).unwrap();
    assert_eq!((again.restored, again.duplicates), (0, 8));
    assert_eq!(journal(&sb), records);
    let dump = inst.dump().unwrap();
    drop(inst);
    let mut inst = sb.open();
    inst.rebuild_index().unwrap();
    assert_eq!(inst.dump().unwrap(), dump);
}

#[test]
fn the_video_alone_restores_a_live_photo() {
    let sb = Sandbox::new();
    sb.write("IMG_7.HEIC", &photo(100));
    let video = sb.write("IMG_7.MOV", &live_video(100));
    let inst = sb.open();
    inst.import("family", &sb.src()).unwrap();
    let ids = sb.asset_ids();
    trash(&inst, "family", &[&ids[0]]);
    let report = inst.import("family", &video).unwrap();
    assert_eq!((report.assets, report.restored), (0, 1));
    assert_eq!(sb.asset_ids(), ids);
}

#[test]
fn a_scan_restores_nothing() {
    let sb = Sandbox::with_external();
    fs::write(sb.external().join("a.jpg"), photo(1)).unwrap();
    let inst = sb.open();
    inst.scan("shared", fotela_core::ScanOptions::default()).unwrap();
    let sidecar = list(&sb.data().join("meta/shared"))
        .into_iter()
        .find(|f| f.contains("by-id/"));
    let sidecar = sidecar.expect("the asset's sidecar");
    let id = sidecar.rsplit('/').next().unwrap().strip_suffix(".json").unwrap();
    trash(&inst, "shared", &[id]);
    inst.scan("shared", fotela_core::ScanOptions::default()).unwrap();
    let full = fotela_core::ScanOptions {
        full: true,
        ..Default::default()
    };
    inst.scan("shared", full).unwrap();
    let status = inst.status().unwrap();
    let shared = status.libraries.iter().find(|l| l.slug == "shared").unwrap();
    assert_eq!(shared.trashed, 1);
}

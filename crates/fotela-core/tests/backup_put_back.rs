//! The backups' figures, a copy of a backup beside the running library, and
//! putting back originals and sidecars that were lost. All need restic;
//! without it they say `NOT TESTED` (and fail when `FOTELA_TEST_BACKUP=works`).

use crate::common;
use common::*;
use fotela_core::backup::{self, CopyTo, Copying, Listed, Look, PutBack, Target};
use fotela_core::upload::{UploadId, UploadOutcome, UploadState};
use fotela_core::watch::config::Named;
use fotela_core::{Changes, Env, Error, Instance, Resolved, ScanOptions, StorageOptions, VerifyOptions, Writer, trash};
use fotela_protocol::{ContentHash, InstanceId, Op};
use fotela_store::backup::BackupTool;
use fotela_store::s3::pretend::Pretend;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

struct World {
    sb: Sandbox,
    tool_dir: Option<PathBuf>,
    opens: std::cell::Cell<u128>,
}

impl World {
    /// Four photos of fotela's own and one in an external library, with a backup folder.
    fn new(external: bool) -> Option<World> {
        let tool_dir = std::env::var_os("FOTELA_BACKUP_TOOL_DIR").map(PathBuf::from);
        let Some(tool) = BackupTool::find(tool_dir.as_deref()) else {
            eprintln!("no restic found: NOT TESTED");
            assert!(
                std::env::var("FOTELA_TEST_BACKUP").as_deref() != Ok("works"),
                "FOTELA_TEST_BACKUP=works but no restic was found"
            );
            return None;
        };
        eprintln!("exercised {}", tool.describe());
        let sb = Sandbox::with_external();
        for n in 0..4 {
            sb.write(&format!("{n}.jpg"), &photo(n));
        }
        sb.open().import("family", &sb.src()).unwrap();
        fs::write(sb.external().join("theirs.jpg"), photo(50)).unwrap();
        sb.open().scan("shared", ScanOptions::default()).unwrap();
        let world = World {
            sb,
            tool_dir,
            opens: std::cell::Cell::new(1000),
        };
        fs::create_dir(world.folder()).unwrap();
        let inst = world.open();
        let canonical = inst.backup_check_folder(&world.folder()).unwrap();
        let id = InstanceId::parse(&inst.status().unwrap().instance_id).unwrap();
        // An encrypted library's photos in the clear go only into a backup with a password.
        let password = (external && encrypted()).then_some("of the backup");
        let doc = backup::prepare(world.tool_dir.as_deref(), &id, &canonical, password, external).unwrap();
        inst.backup_record(&doc).unwrap();
        Some(world)
    }

    fn folder(&self) -> PathBuf {
        self.sb.dir.path().join("backup")
    }

    fn env(&self) -> Env {
        let n = self.opens.get();
        self.opens.set(n + 1);
        Env {
            storage: StorageOptions {
                backup_tool: self.tool_dir.clone(),
                ..env(0).storage
            },
            ..env(n)
        }
    }

    fn open(&self) -> Instance {
        Instance::open(&self.sb.data(), self.env()).unwrap()
    }

    fn push(&self) -> String {
        let begun = self.open().backup_begin().unwrap();
        begun.run(&|_, _| {}, &AtomicBool::new(false)).unwrap().backup_id
    }

    fn target(&self) -> Target {
        self.open().backup_target().unwrap().unwrap()
    }

    fn backups(&self) -> Vec<Listed> {
        self.target().backups().unwrap()
    }

    fn original(&self, n: usize) -> PathBuf {
        self.sb.original_files()[n].clone()
    }

    fn sidecar(&self, n: usize) -> PathBuf {
        self.sb.sidecar_files()[n].clone()
    }

    /// The storage and the name there of the original at `file`, when it lies there.
    fn there(&self, file: &Path) -> Option<(&Pretend, String)> {
        let storage = self.sb.storage.as_ref().filter(|_| !file.exists())?;
        let end = format!("/{}", file.file_name().unwrap().to_str().unwrap());
        let name = storage.originals().into_iter().find(|name| name.ends_with(&end))?;
        Some((storage, name))
    }

    /// Removes the original at `file`, where it lies.
    fn lose(&self, file: &Path) {
        match self.there(file) {
            Some((storage, name)) => storage.set_file(&name, None),
            None => fs::remove_file(file).unwrap(),
        }
    }

    /// Has the original at `file` hold `bytes`, where it lies.
    fn write(&self, file: &Path, bytes: &[u8]) {
        match self.there(file) {
            Some((storage, name)) => storage.set_file(&name, Some(bytes)),
            None => fs::write(file, bytes).unwrap(),
        }
    }

    /// Other bytes of the same length in the original at `file`.
    fn spoil(&self, file: &Path) {
        let mut bytes = match self.there(file) {
            Some((storage, name)) => storage.file(&name).unwrap(),
            None => fs::read(file).unwrap(),
        };
        for b in bytes.iter_mut().rev().take(8) {
            *b ^= 0xff;
        }
        self.write(file, &bytes);
    }

    /// Has the original at `file` in the data directory, as an import that was cut off leaves it:
    /// nothing moves an original that no sidecar names.
    fn keep_here(&self, file: &Path) {
        if let Some((storage, name)) = self.there(file) {
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, storage.file(&name).unwrap()).unwrap();
            storage.set_file(&name, None);
        }
    }

    /// How many originals the library has, where they lie.
    fn originals_held(&self) -> usize {
        match &self.sb.storage {
            Some(storage) => storage.originals().len(),
            None => list(&self.sb.data().join("originals")).len(),
        }
    }

    fn look(&self, full: bool) -> Look {
        let target = self.target();
        let writer = Writer::start(self.open());
        let look = backup::look(&writer, &target, full, &|_, _| {}, &AtomicBool::new(false)).unwrap();
        assert!(!writer.stopped());
        writer.shutdown();
        look
    }

    /// Put back through a writer, as `serve` does; the writer goes on afterwards.
    fn put_back(&self, mut look: Look) -> PutBack {
        let target = self.target();
        let writer = Writer::start(self.open());
        let report = look.put_back(&target, &writer, &|_, _| {}, &AtomicBool::new(false)).unwrap();
        assert!(!writer.stopped());
        writer.shutdown();
        report
    }

    fn truth(&self) -> Vec<(String, Vec<u8>)> {
        self.sb.truth()
    }

    fn verified(&self) {
        let report = self.open().verify(None, VerifyOptions { full: true }).unwrap();
        assert!(report.errors.is_empty(), "{:?}", report.errors);
    }
}

#[test]
fn a_backup_says_what_it_holds_and_what_it_added() {
    let Some(w) = World::new(true) else { return };
    w.push();
    w.sb.write("late.jpg", &photo(99));
    w.open().import("family", &w.sb.src()).unwrap();
    w.push();
    let found = w.backups();
    assert_eq!(found.len(), 2);
    let (new, old) = (found[0].figures.unwrap(), found[1].figures.unwrap());
    assert!(new.files > old.files && new.bytes > old.bytes, "{new:?} {old:?}");
    assert!(new.added < old.added, "only what is new is added: {new:?} {old:?}");
    let part = format!("external:{}", w.sb.folder_of("shared").to_ascii_lowercase());
    let shared = found[0].parts.iter().find(|p| p.part == part).unwrap();
    assert_eq!(shared.bytes, Some(photo(50).len() as u64));
    assert!(w.target().bytes().unwrap() > 0);
}

#[test]
fn a_look_finds_what_is_missing_or_damaged_and_changes_nothing() {
    let Some(w) = World::new(false) else { return };
    w.push();
    w.lose(&w.original(0));
    w.write(&w.original(0), b"short");
    w.spoil(&w.original(1));
    w.lose(&w.original(2));
    fs::remove_file(w.sidecar(3)).unwrap();
    let before = w.truth();
    let wrong = |look: &Look| look.lost().iter().map(|l| l.wrong).collect::<Vec<_>>();
    // Bytes of the right length are found wrong only by reading them.
    let quick = w.look(false);
    assert_eq!(quick.lost().len(), 4, "{:?}", quick.lost());
    let full = w.look(true);
    assert_eq!(full.lost().len(), 5, "{:?}", full.lost());
    assert_eq!(wrong(&full).iter().filter(|s| **s == "damaged").count(), 2);
    assert_eq!(full.held(), 5);
    assert_eq!(w.truth(), before);
}

#[test]
fn what_was_lost_is_put_back_byte_for_byte_and_the_index_is_as_it_was() {
    let Some(w) = World::new(false) else { return };
    // What was decided of the photo whose sidecar is lost below.
    let sidecar: serde_json::Value = serde_json::from_str(&w.sb.sidecar(&w.sb.sidecars()[0])).unwrap();
    let asset = sidecar["asset_id"].as_str().unwrap().to_owned();
    let (assets, album_id) = (vec![asset], "01JDXM0000000000000000000A".to_owned());
    for op in [
        Op::TagAdd {
            assets: assets.clone(),
            tag: "Holiday".into(),
        },
        Op::FavoriteSet {
            assets: assets.clone(),
            value: true,
        },
        Op::AlbumCreate {
            album_id: album_id.clone(),
            title: "Summer".into(),
        },
        Op::AlbumAdd { album_id, assets },
    ] {
        w.open().submit("family", op, None, "test").unwrap();
    }
    w.push();
    let (before, dump) = (w.truth(), w.open().dump().unwrap());
    let (a, b, c, d) = (w.original(0), w.original(1), w.original(2), w.sidecar(0));
    w.lose(&a);
    w.spoil(&b);
    w.write(&c, b"short");
    fs::remove_file(d).unwrap();
    let report = w.put_back(w.look(true));
    assert_eq!((report.done, report.left.len()), (4, 0), "{report:?}");
    assert_eq!(w.truth(), before);
    assert_eq!(w.open().dump().unwrap(), dump);
    w.verified();
    let mut rebuilt = w.open();
    rebuilt.rebuild_index().unwrap();
    assert_eq!(rebuilt.dump().unwrap(), dump, "the live index is the rebuilt one");
    drop(rebuilt);
    assert!(w.look(true).lost().is_empty());
}

#[test]
fn damage_that_was_backed_up_is_passed_over_for_an_older_backup() {
    let Some(w) = World::new(false) else { return };
    w.push();
    let before = w.truth();
    w.spoil(&w.original(0));
    // The size is the same, so only the bytes that come out tell.
    w.push();
    let look = w.look(true);
    assert_eq!(look.held(), 1);
    let report = w.put_back(look);
    assert_eq!((report.done, report.left.len()), (1, 0), "{report:?}");
    assert_eq!(w.truth(), before);
}

#[test]
fn a_file_in_no_backup_is_named_and_stays_lost() {
    let Some(w) = World::new(false) else { return };
    w.push();
    w.sb.write("late.jpg", &photo(99));
    let before = w.sb.original_files();
    w.open().import("family", &w.sb.src()).unwrap();
    let late = w.sb.original_files().into_iter().find(|p| !before.contains(p)).unwrap();
    w.lose(&late);
    let look = w.look(false);
    assert_eq!((look.lost().len(), look.held()), (1, 0));
    assert_eq!(look.lost()[0].backup, None);
    let report = w.put_back(look);
    assert_eq!(report.done, 0);
    assert_eq!(report.left[0].why, "in no backup");
}

#[test]
fn what_was_purged_after_the_look_does_not_come_back() {
    let Some(w) = World::new(false) else { return };
    w.push();
    let victim = w.sb.asset_ids()[0].clone();
    for _ in 0..4 {
        w.lose(&w.original(0));
    }
    let look = w.look(false);
    assert_eq!(look.held(), 4);
    let inst = w.open();
    trash::trash(&inst, "family", std::slice::from_ref(&victim), "test").unwrap();
    trash::empty(&inst, "family", 0, "test").unwrap().unwrap();
    drop(inst);
    let report = w.put_back(look);
    assert_eq!((report.done, report.left.len()), (3, 0), "{report:?}");
    assert_eq!(w.sb.asset_ids().len(), 3);
    assert_eq!(w.sb.originals().iter().filter(|p| !p.starts_with('.')).count(), 3);
    w.verified();
}

/// Decide things about the photo of `sidecar(n)`; its id.
fn decide(w: &World, n: usize) -> String {
    let sidecar: serde_json::Value = serde_json::from_str(&w.sb.sidecar(&w.sb.sidecars()[n])).unwrap();
    let asset = sidecar["asset_id"].as_str().unwrap().to_owned();
    let (assets, album_id) = (vec![asset.clone()], "01JDXM0000000000000000000A".to_owned());
    for op in [
        Op::TagAdd {
            assets: assets.clone(),
            tag: "Holiday".into(),
        },
        Op::FavoriteSet {
            assets: assets.clone(),
            value: true,
        },
        Op::AlbumCreate {
            album_id: album_id.clone(),
            title: "Summer".into(),
        },
        Op::AlbumAdd { album_id, assets },
    ] {
        w.open().submit("family", op, None, "test").unwrap();
    }
    asset
}

fn rebuild(w: &World) {
    w.open().rebuild_index().unwrap();
}

/// The live index is the one a rebuild makes, and nothing is wrong.
fn sound(w: &World) {
    w.verified();
    let live = w.open().dump().unwrap();
    rebuild(w);
    assert_eq!(w.open().dump().unwrap(), live);
}

#[test]
fn a_photo_whose_metadata_was_lost_before_a_rebuild_comes_back_with_all_that_was_decided() {
    let Some(w) = World::new(true) else { return };
    decide(&w, 0);
    w.push();
    let (before, dump) = (w.truth(), w.open().dump().unwrap());
    fs::remove_file(w.sidecar(0)).unwrap();
    rebuild(&w);
    assert_ne!(w.open().dump().unwrap(), dump, "the index has forgotten it");
    // Also when a backup without it was made since.
    w.push();
    let look = w.look(false);
    assert_eq!((look.lost().len(), look.held(), look.again()), (1, 1, 0), "{:?}", look.lost());
    let report = w.put_back(look);
    assert_eq!((report.done, report.bare, report.left.len()), (1, 0, 0), "{report:?}");
    assert_eq!(w.truth(), before);
    assert_eq!(w.open().dump().unwrap(), dump);
    assert!(w.look(true).lost().is_empty());
    sound(&w);
}

#[test]
fn metadata_and_photo_lost_before_a_rebuild_both_come_back() {
    let Some(w) = World::new(false) else { return };
    w.push();
    let (before, dump) = (w.truth(), w.open().dump().unwrap());
    for _ in 0..2 {
        let key = w.sb.sidecars()[0].clone();
        fs::remove_file(w.sidecar(0)).unwrap();
        w.lose(&w.sb.original_of(&key));
    }
    rebuild(&w);
    let look = w.look(false);
    assert_eq!((look.lost().len(), look.held()), (4, 4), "{:?}", look.lost());
    assert_eq!(w.put_back(look).done, 4);
    assert_eq!(w.truth(), before);
    assert_eq!(w.open().dump().unwrap(), dump);
}

#[test]
fn metadata_in_no_backup_is_made_again_from_the_photo() {
    let Some(w) = World::new(false) else { return };
    let before = w.sb.sidecars();
    w.push();
    w.sb.write("late.jpg", &photo(99));
    w.open().import("family", &w.sb.src()).unwrap();
    let late = w.sb.sidecars().iter().position(|p| !before.contains(p)).unwrap();
    let asset = decide(&w, late);
    let dump = w.open().dump().unwrap();

    // While the index knows the photo it stays the same one.
    fs::remove_file(w.sidecar(late)).unwrap();
    let look = w.look(false);
    assert_eq!((look.lost()[0].remade, look.held()), (Some("kept"), 0), "{:?}", look.lost());
    let report = w.put_back(look);
    assert_eq!((report.done, report.bare, report.left.len()), (1, 0, 0), "{report:?}");
    assert_eq!(w.open().dump().unwrap(), dump);
    sound(&w);

    // Forgotten everywhere, it comes back as a new one.
    fs::remove_file(w.sidecar(late)).unwrap();
    rebuild(&w);
    let look = w.look(false);
    let lost = look.lost();
    assert_eq!(
        (lost.len(), lost[0].wrong, lost[0].remade),
        (1, "unlisted", Some("bare")),
        "{lost:?}"
    );
    let report = w.put_back(look);
    assert_eq!((report.done, report.bare, report.left.len()), (1, 1, 0), "{report:?}");
    assert_eq!(w.sb.asset_ids().len(), 5);
    assert!(!w.sb.asset_ids().contains(&asset));
    assert!(w.look(true).lost().is_empty());
    sound(&w);
}

#[test]
fn metadata_made_again_keeps_the_facts_the_index_has_also_where_the_photo_now_reads_otherwise() {
    let Some(w) = World::new(false) else { return };
    w.sb.write("clip.mov", &live_video(1));
    w.open().import("family", &w.sb.src()).unwrap();
    // As an older version read them: one photo without its size, with another time and place.
    let mut sidecar: serde_json::Value = serde_json::from_str(&w.sb.sidecar(&w.sb.sidecars()[0])).unwrap();
    sidecar["extractor"] = 1.into();
    sidecar["exif"]["captured_local"] = "2001-02-03T04:05:06".into();
    sidecar["exif"]["captured_offset_min"] = 345.into();
    sidecar["exif"]["gps"] = serde_json::json!({ "lat": 27.700769, "lon": 85.300140 });
    sidecar["exif"].as_object_mut().unwrap().remove("width");
    sidecar["exif"].as_object_mut().unwrap().remove("height");
    w.sb.put_sidecar(&w.sb.sidecars()[0], &serde_json::to_vec(&sidecar).unwrap());
    rebuild(&w);
    let asset = decide(&w, 0);
    let value = serde_json::json!({ "local": "2010-10-10T10:10:10" });
    let op = Op::FieldSet {
        asset,
        name: "captured".into(),
        value,
    };
    w.open().submit("family", op, None, "test").unwrap();
    let dump = w.open().dump().unwrap();
    for n in (0..w.sb.sidecars().len()).rev() {
        fs::remove_file(w.sidecar(n)).unwrap();
    }
    let report = w.put_back(w.look(false));
    assert_eq!((report.done, report.bare, report.left.len()), (5, 0, 0), "{report:?}");
    assert_eq!(w.open().dump().unwrap(), dump);
    sound(&w);
    let extractors: Vec<_> = (0..5)
        .map(|n| {
            let one: serde_json::Value = serde_json::from_str(&w.sb.sidecar(&w.sb.sidecars()[n])).unwrap();
            one["extractor"].as_u64().unwrap()
        })
        .collect();
    assert_eq!(extractors.iter().filter(|v| **v == 1).count(), 1, "{extractors:?}");
}

#[test]
fn an_original_an_interrupted_upload_left_is_the_sweeps_and_not_taken_for_a_lost_one() {
    let Some(w) = World::new(false) else { return };
    w.push();
    let bytes = photo(99);
    w.sb.write("late.jpg", &bytes);
    let before = w.sb.sidecars();
    w.open().import("family", &w.sb.src()).unwrap();
    let late = w.sb.sidecars().iter().position(|p| !before.contains(p)).unwrap();
    let original = w.sb.original_of(&w.sb.sidecars()[late]);
    fs::remove_file(w.sidecar(late)).unwrap();
    w.keep_here(&original);
    rebuild(&w);
    let inst = w.open();
    let desk = inst.upload_desk();
    let lib = desk.library("family").unwrap().unwrap().library_id;
    let id = UploadId::from_bytes(&[7; 16]);
    let state = UploadState {
        owner: None,
        name: "late.jpg".into(),
        length: Some(bytes.len() as u64),
        stated_hash: None,
        group: None,
        parts: 1,
        created_ms: 1,
        updated_ms: 1,
        offset: bytes.len() as u64,
        complete: true,
        hash: Some(ContentHash::from_bytes(blake3::hash(&bytes).as_bytes())),
        guest: None,
    };
    desk.create(&lib, &id, &state).unwrap();
    let staged =
        w.sb.data()
            .join(format!("originals/{}/.staging/u-{id}.upload", w.sb.family_folder()));
    drop(inst);
    let _ = fs::remove_file(staged);
    assert!(w.look(false).lost().is_empty());
    let outcome = w.open().adopt_upload(&lib, &id).unwrap();
    assert!(matches!(outcome, Some(UploadOutcome::Imported { .. })), "{outcome:?}");
}

#[test]
fn every_sidecar_of_a_library_comes_back_whether_or_not_the_index_still_knows_them() {
    let Some(w) = World::new(false) else { return };
    // More than are asked of restic by name.
    for n in 100..1100 {
        w.sb.write(&format!("{n}.jpg"), &photo(n));
    }
    w.open().import("family", &w.sb.src()).unwrap();
    decide(&w, 500);
    w.push();
    let (before, dump) = (w.truth(), w.open().dump().unwrap());
    for forgotten in [false, true] {
        for file in w.sb.sidecar_files() {
            fs::remove_file(file).unwrap();
        }
        if forgotten {
            rebuild(&w);
        }
        let look = w.look(false);
        assert_eq!((look.lost().len(), look.held()), (1004, 1004));
        let report = w.put_back(look);
        assert_eq!((report.done, report.bare, report.left.len()), (1004, 0, 0), "{report:?}");
        assert_eq!(w.truth(), before);
        assert_eq!(w.open().dump().unwrap(), dump);
    }
}

#[test]
fn a_photo_that_is_in_the_library_again_is_not_put_back_twice() {
    let Some(w) = World::new(false) else { return };
    w.push();
    fs::remove_file(w.sidecar(0)).unwrap();
    rebuild(&w);
    w.open().adopt_orphans(Some("family")).unwrap();
    assert!(w.look(false).lost().is_empty(), "its sidecar is at the old one's place");
    // Again, under another name.
    let key = w.sb.sidecars()[0].clone();
    fs::remove_file(w.sidecar(0)).unwrap();
    let original = w.sb.original_of(&key);
    let bytes = w.sb.original_bytes(&original);
    fs::remove_file(&original).unwrap();
    rebuild(&w);
    fs::create_dir_all(original.parent().unwrap()).unwrap();
    fs::write(&original, b"in the way").unwrap();
    w.sb.write("once-more.jpg", &bytes);
    w.open().import("family", &w.sb.src()).unwrap();
    fs::remove_file(&original).unwrap();
    let look = w.look(false);
    assert_eq!((look.lost().len(), look.again()), (0, 1), "{:?}", look.lost());
    let before = w.truth();
    assert_eq!(w.put_back(look), PutBack::default());
    assert_eq!(w.truth(), before);
    sound(&w);
}

#[test]
fn what_was_emptied_from_the_trash_is_not_found_after_a_rebuild() {
    let Some(w) = World::new(false) else { return };
    w.push();
    let victim = w.sb.asset_ids()[0].clone();
    let inst = w.open();
    trash::trash(&inst, "family", std::slice::from_ref(&victim), "test").unwrap();
    trash::empty(&inst, "family", 0, "test").unwrap().unwrap();
    drop(inst);
    rebuild(&w);
    let look = w.look(true);
    assert_eq!((look.lost().len(), look.again()), (0, 0), "{:?}", look.lost());
    assert_eq!(w.sb.asset_ids().len(), 3);
}

#[test]
fn metadata_given_up_still_comes_back_for_a_photo_that_is_here_and_not_for_one_that_is_gone() {
    let Some(w) = World::new(false) else { return };
    w.push();
    let before = w.truth();
    let key = w.sb.sidecars()[1].clone();
    fs::remove_file(w.sidecar(1)).unwrap();
    w.lose(&w.sb.original_of(&key));
    fs::remove_file(w.sidecar(0)).unwrap();
    rebuild(&w);
    let begun = w.open().backup_begin().unwrap().accept_gone(true);
    assert!(begun.run(&|_, _| {}, &AtomicBool::new(false)).unwrap().complete);
    let look = w.look(false);
    assert_eq!((look.lost().len(), look.held()), (1, 1), "{:?}", look.lost());
    assert_eq!(w.put_back(look).done, 1);
    let gone = |(name, _): &&(String, Vec<u8>)| !name.contains(key.strip_suffix(".json").unwrap_or(&key));
    assert_eq!(w.truth(), before.iter().filter(gone).cloned().collect::<Vec<_>>());
    sound(&w);
}

#[test]
fn a_merged_pair_comes_back_merged() {
    let Some(w) = World::new(false) else { return };
    w.sb.write("clip.mov", &live_video(1));
    w.open().import("family", &w.sb.src()).unwrap();
    let (pictures, videos) = w.sb.merge_candidates();
    let pair = fotela_core::MergePair {
        kept: pictures[0].clone(),
        absorbed: videos[0].clone(),
    };
    w.open().merge("family", &[pair], true).unwrap();
    w.push();
    let (before, dump) = (w.truth(), w.open().dump().unwrap());
    for n in (0..w.sb.sidecars().len()).rev() {
        fs::remove_file(w.sidecar(n)).unwrap();
    }
    // Every sidecar of the library, and the stub with them.
    rebuild(&w);
    assert_eq!(w.put_back(w.look(false)).done, 5);
    assert_eq!(w.truth(), before);
    assert_eq!(w.open().dump().unwrap(), dump);
}

#[test]
fn a_reader_beside_sees_the_photo_come_back_and_no_old_position_goes_on() {
    let Some(w) = World::new(false) else { return };
    w.push();
    fs::remove_file(w.sidecar(0)).unwrap();
    rebuild(&w);
    let (mut look, target) = (w.look(false), w.target());
    let inst = w.open();
    let viewer = fotela_core::Viewer::beside(&inst).unwrap();
    let photos = || viewer.library_counts().unwrap()[0].assets;
    let Changes::Page(page) = viewer.changes("family", None, 100, "v").unwrap() else {
        panic!("no first page")
    };
    let mut reader = viewer.reader().unwrap();
    assert!(reader.changed().unwrap() && !reader.changed().unwrap());
    let before = photos();
    let writer = Writer::start(inst);
    let report = look.put_back(&target, &writer, &|_, _| {}, &AtomicBool::new(false)).unwrap();
    assert_eq!(report.done, 1);
    assert_eq!(photos(), before + 1);
    assert!(reader.changed().unwrap(), "what works in the background hears of it");
    let later = viewer.changes("family", Some(&page.position), 100, "v").unwrap();
    assert!(!matches!(later, Changes::Page(_)), "a client reads everything anew");
    writer.shutdown();
}

#[test]
fn an_external_librarys_lost_file_is_not_looked_for_and_its_folder_stays_as_it_is() {
    let Some(w) = World::new(true) else { return };
    w.push();
    fs::remove_file(w.sb.external().join("theirs.jpg")).unwrap();
    w.lose(&w.original(0));
    let before = folder_snapshot(&w.sb.external());
    let look = w.look(true);
    assert_eq!(look.lost().len(), 1, "{:?}", look.lost());
    assert_eq!(w.put_back(look).done, 1);
    assert_eq!(folder_snapshot(&w.sb.external()), before);
}

#[test]
fn nothing_is_put_back_once_look_only_began_after_the_look() {
    let Some(w) = World::new(false) else { return };
    w.push();
    w.lose(&w.original(0));
    fs::remove_file(w.sidecar(1)).unwrap();
    let (mut look, before) = (w.look(false), w.truth());
    let (target, writer) = (w.target(), Writer::start(w.open()));
    let throw = |on| {
        writer.run(move |inst| {
            inst.set_look_only(on);
            Ok(())
        })
    };
    throw(true).unwrap();
    let ended = look.put_back(&target, &writer, &|_, _| {}, &AtomicBool::new(false));
    assert!(matches!(ended, Err(Error::LookOnly)), "{ended:?}");
    assert_eq!(w.truth(), before);
    throw(false).unwrap();
    writer.shutdown();
    assert_eq!(w.put_back(w.look(false)).done, 2);
}

#[test]
fn a_backup_folder_that_is_gone_ends_the_putting_back_and_not_the_writer() {
    let Some(w) = World::new(false) else { return };
    w.push();
    w.lose(&w.original(0));
    let mut look = w.look(false);
    fs::rename(w.folder(), w.sb.dir.path().join("away")).unwrap();
    let (target, writer) = (w.target(), Writer::start(w.open()));
    let ended = look.put_back(&target, &writer, &|_, _| {}, &AtomicBool::new(false));
    assert!(ended.is_err());
    assert!(!writer.stopped());
    writer.shutdown();
}

#[test]
fn a_copy_is_a_library_of_its_own_with_its_index_in_it() {
    let Some(w) = World::new(true) else { return };
    let at = w.push();
    let (to, theirs) = (w.sb.dir.path().join("copy"), w.sb.dir.path().join("theirs"));
    let last = std::sync::Mutex::new(backup::Progress::default());
    let asked = CopyTo {
        at: &at,
        target: &to,
        external_to: Some(&theirs),
        storage: None,
    };
    let how = Copying {
        waiting: &|_| {},
        progress: &|p| *last.lock().unwrap() = p,
        stop: &AtomicBool::new(false),
    };
    let report = w.target().prepare_copy(asked, how.stop).unwrap().make(&how).unwrap();
    assert!(report.verify.ok(), "{report:?}");
    assert_eq!(report.not_checked, None);
    let last = last.into_inner().unwrap();
    assert!(last.files_total > 0 && last.files_done == last.files_total, "{last:?}");
    assert!(to.join("db/index.db").exists());
    assert_eq!(fs::read(theirs.join("shared/theirs.jpg")).unwrap(), photo(50));
    assert_eq!(list(&to.join("originals")).len(), w.originals_held());
}

#[test]
fn a_copy_that_is_stopped_says_so_and_leaves_no_library_behind() {
    let Some(w) = World::new(false) else { return };
    let at = w.push();
    let to = w.sb.dir.path().join("copy");
    let how = Copying {
        waiting: &|_| {},
        progress: &|_| {},
        stop: &AtomicBool::new(true),
    };
    let asked = CopyTo {
        at: &at,
        target: &to,
        external_to: None,
        storage: None,
    };
    let made = w
        .target()
        .prepare_copy(asked, how.stop)
        .map(|prepared| prepared.make(&how).is_ok());
    assert!(!matches!(made, Ok(true)));
    assert!(Instance::open(&to, w.env()).is_err());
}

#[test]
fn a_copy_goes_only_into_an_empty_folder_clear_of_what_fotela_reads_and_writes() {
    let Some(w) = World::new(false) else { return };
    let watched = w.sb.dir.path().join("phone");
    fs::create_dir(&watched).unwrap();
    let inst = w.open();
    inst.watch_add(
        &Named::look(&watched),
        "family",
        false,
        &Resolved::external_roots(inst.libraries()),
    )
    .unwrap();
    let rules = inst.copy_folder_rules().unwrap();
    let refused = |dir: &Path| match rules.check_copy(dir) {
        Err(Error::Rejected(why)) => why,
        other => panic!("{}: {other:?}", dir.display()),
    };
    assert!(refused(Path::new("copy")).contains("absolute"));
    assert!(refused(&w.sb.data().join("copy")).contains("data directory"));
    assert!(refused(&w.folder().join("copy")).contains("backup folder"));
    assert!(refused(&w.sb.external().join("copy")).contains("external library"));
    assert!(refused(&watched.join("copy")).contains("watched folder"));
    assert!(refused(&watched).contains("watched folder"));
    #[cfg(unix)]
    {
        let link = w.sb.dir.path().join("link");
        std::os::unix::fs::symlink(&watched, &link).unwrap();
        assert!(refused(&link.join("copy")).contains("watched folder"));
        assert_eq!(fs::read_dir(&watched).unwrap().count(), 0);
    }
    refused(&w.sb.src());
    refused(&w.sb.dir.path().join("no/such/copy"));
    let free = w.sb.dir.path().join("copy");
    rules.check_copy(&free).unwrap();
    assert!(!free.exists(), "a check makes nothing");
}

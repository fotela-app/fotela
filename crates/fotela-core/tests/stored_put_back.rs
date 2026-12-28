//! Putting back originals that are in a storage, from a backup's copies and from restic. The tests
//! need restic; without it they say `NOT TESTED` (and fail when `FOTELA_TEST_BACKUP=works`).
#![cfg(not(windows))]

use crate::common::{Sandbox, env, folder_snapshot, init_encrypted, photo};
use crate::stored_backup::{World, flipped, is_whole, options};
use fotela_core::backup::{self, Copying, Look, OriginalsPlace, OriginalsTo, PutBack, Setup, ToStorage};
use fotela_core::mover::MoverHandle;
use fotela_core::{Instance, OriginalsChoice, Result, VerifyOptions, Writer, trash};
use fotela_protocol::{InstanceId, Op};
use fotela_store::backup::{Busy, Taken};
use fotela_store::s3::pretend::{Pretend, Trouble};
use std::fs;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

/// A backed up library of `n` photos.
fn backed_up(n: u32) -> Option<World> {
    let w = World::new(n)?;
    is_whole(&w.push());
    Some(w)
}

fn look_with(inst: Instance, full: bool) -> Result<Look> {
    let target = inst.backup_target()?.unwrap();
    let writer = Writer::start(inst);
    let look = backup::look(&writer, &target, full, &|_, _| {}, &AtomicBool::new(false));
    assert!(!writer.stopped());
    writer.shutdown();
    look
}

fn look(w: &World, full: bool) -> Look {
    look_with(w.open(), full).unwrap()
}

fn put_back(w: &World, look: &mut Look) -> PutBack {
    let inst = w.open();
    let target = inst.backup_target().unwrap().unwrap();
    let writer = Writer::start(inst);
    let report = look.put_back(&target, &writer, &|_, _| {}, &AtomicBool::new(false)).unwrap();
    assert!(!writer.stopped());
    writer.shutdown();
    report
}

fn all_done(report: &PutBack, done: u64) {
    assert_eq!((report.done, &report.left[..], &report.ended), (done, &[][..], &None));
}

fn verified(w: &World) {
    let report = w.open().verify(None, VerifyOptions { full: true }).unwrap();
    assert!(report.errors.is_empty() && report.warnings.is_empty(), "{report:?}");
}

/// The last part of an original's name in the storage, which is what its copy is called too.
fn last(name: &str) -> &str {
    name.rsplit('/').next().unwrap()
}

/// A library whose first backup was made while it had no storage, so that restic has the
/// originals. It moved to a storage since, the way one does: restored from that backup into it.
fn backed_up_before_the_storage(n: u32) -> Option<World> {
    let mut w = World::of(Sandbox::with(false))?;
    // Made anew, so that it is encrypted and has no storage, however the tests are run.
    let data = w.sb.data();
    fs::remove_dir_all(&data).unwrap();
    init_encrypted(&data);
    w.open().create_library("family", Some("Family")).unwrap();
    for i in 0..n {
        w.sb.write(&format!("{i}.jpg"), &photo(i));
    }
    let inst = w.open();
    inst.import("family", &w.sb.src()).unwrap();
    w.set_up(&inst, true);
    drop(inst);
    is_whole(&w.push());
    assert!(!w.folder().join("originals").exists());

    let storage = Pretend::start();
    let (access, key) = (storage.access("photos"), w.sb.dir.path().join("storage-key"));
    fs::write(&key, format!("{}\n{}\n", access.key_id, *access.secret)).unwrap();
    let to = ToStorage {
        place: Some(OriginalsPlace {
            endpoint: access.endpoint,
            region: access.region,
            bucket: access.bucket,
            folder: access.folder,
        }),
        key_file: Some(key),
        take_over: false,
    };
    let mut server = env(900);
    server.storage.backup_tool = w.tool_dir.clone();
    server.storage.originals = OriginalsChoice::Moved;
    server.tuning.restore_wait_ms = 200;
    server.tuning.restore_look_ms = 20;
    let moved = w.sb.dir.path().join("moved");
    let how = Copying {
        progress: &|_| {},
        waiting: &|_| {},
        stop: &AtomicBool::new(false),
    };
    backup::restore_with(server, options(&w, &moved, Some(OriginalsTo::Storage(to))), &how).unwrap();
    fs::remove_dir_all(&data).unwrap();
    fs::rename(&moved, &data).unwrap();
    w.sb.storage = Some(storage);
    assert_eq!(w.storage().originals().len(), n as usize);
    keep_the_folder(&w);
    Some(w)
}

/// Has the restored library use the backup folder it came from.
fn keep_the_folder(w: &World) {
    let inst = w.open();
    if inst.backup_target().unwrap().is_none() {
        let id = InstanceId::parse(&inst.status().unwrap().instance_id).unwrap();
        let setup = Setup {
            encrypted: true,
            ..Default::default()
        };
        let folder = w.folder().canonicalize().unwrap();
        let doc = backup::prepare_known(w.tool_dir.as_deref(), &id, &folder, setup, None).unwrap();
        inst.backup_record(&doc).unwrap();
    }
}

/// Six photos of one size, large enough that what sealing adds counts for nothing, backed up; the
/// names of their originals, and room for two of them.
fn six_large() -> Option<(World, Vec<String>, u64)> {
    let w = World::new(0)?;
    for n in 0..6 {
        let mut bytes = photo(n);
        bytes.resize(20_000, 0);
        w.sb.write(&format!("{n}.jpg"), &bytes);
    }
    w.open().import("family", &w.sb.src()).unwrap();
    is_whole(&w.push());
    let names = w.storage().originals();
    let sizes = names.iter().map(|name| w.storage().file(name).unwrap().len() as u64);
    let limit = sizes.max().unwrap() * 2;
    Some((w, names, limit))
}

#[test]
fn an_original_the_storage_lost_comes_back_from_its_copy_and_goes_there_again() {
    let Some(w) = backed_up(3) else { return };
    let name = w.storage().originals()[0].clone();
    w.storage().set_file(&name, None);
    let mut look = look(&w, false);
    assert_eq!((look.lost().len(), look.held()), (1, 1), "{:?}", look.lost());
    all_done(&put_back(&w, &mut look), 1);
    assert!(w.storage().file(&name).is_some());
    verified(&w);
}

#[test]
fn an_original_damaged_in_the_middle_is_found_by_a_full_look_and_replaced_in_the_storage() {
    let Some(w) = backed_up(3) else { return };
    let name = w.storage().originals()[1].clone();
    let mut bytes = w.storage().file(&name).unwrap();
    let middle = bytes.len() / 2;
    bytes[middle] ^= 1;
    w.storage().set_file(&name, Some(&bytes));
    assert!(look(&w, false).lost().is_empty());
    let mut look = look(&w, true);
    let wrong: Vec<_> = look.lost().iter().map(|l| l.wrong).collect();
    assert_eq!((&wrong[..], look.held()), (&["damaged"][..], 1));
    all_done(&put_back(&w, &mut look), 1);
    assert_ne!(w.storage().file(&name).unwrap(), bytes);
    verified(&w);
}

#[test]
fn a_look_while_the_storage_is_away_fails_and_names_no_file() {
    let Some(w) = backed_up(3) else { return };
    w.storage().trouble(Trouble {
        away: true,
        ..Default::default()
    });
    for full in [false, true] {
        let e = look_with(w.open(), full).err().expect("the storage is away");
        assert!(e.to_string().contains("storage"), "{e}");
    }
    w.storage().trouble(Trouble::default());
    assert!(look(&w, true).lost().is_empty());
}

#[test]
fn putting_back_waits_for_nobody_who_works_in_the_copies_and_can_go_on_afterwards() {
    let Some(w) = backed_up(2) else { return };
    let name = w.storage().originals()[0].clone();
    w.storage().set_file(&name, None);
    let mut look = look(&w, false);
    let Taken::Got(other) = Busy::take(&w.folder(), "prune").unwrap() else {
        panic!("nobody works there");
    };
    let report = put_back(&w, &mut look);
    assert_eq!((report.done, report.left.len()), (0, 0));
    assert!(report.ended.unwrap().contains("another program (prune)"));
    drop(other);
    all_done(&put_back(&w, &mut look), 1);
    verified(&w);
}

#[test]
fn no_more_than_the_limit_waits_and_the_rest_follows_when_there_is_room() {
    let Some((w, names, limit)) = six_large() else { return };
    for name in &names {
        w.storage().set_file(name, None);
    }
    // Nobody moves them here. One instance for both, as in `serve`: the look has its storage.
    let inst = w.open_with(|env| {
        env.storage.originals = OriginalsChoice::Moved;
        env.tuning.originals_pause_ms = 5;
        env.tuning.originals_waiting_bytes = Some(limit);
    });
    let (target, stores) = (inst.backup_target().unwrap().unwrap(), inst.stores_beside().unwrap());
    let writer = Writer::start(inst);
    let (quiet, go) = (|_, _| {}, AtomicBool::new(false));
    let mut look = backup::look(&writer, &target, false, &quiet, &go).unwrap();
    assert_eq!(look.held(), 6);
    let mut open = 6;
    while open > 0 {
        let report = look.put_back(&target, &writer, &quiet, &go).unwrap();
        assert!(report.left.is_empty() && report.done > 0, "{report:?}");
        open -= report.done;
        assert_eq!(report.ended.is_some(), open > 0, "{report:?}");
        let waits = stores.waits().unwrap();
        assert_eq!(waits.originals, report.done);
        assert!(waits.bytes <= limit, "{waits:?}");
        for lib in stores.libraries().unwrap() {
            for one in stores.waiting(&lib.library_id).unwrap() {
                stores.move_original(&lib.library_id, &one.original).unwrap();
            }
        }
    }
    writer.shutdown();
    assert_eq!(w.storage().originals(), names);
    verified(&w);
}

#[test]
fn with_a_mover_a_whole_library_comes_back_within_the_limit() {
    let Some((w, names, limit)) = six_large() else { return };
    for name in &names {
        w.storage().set_file(name, None);
    }
    let inst = w.open_with(|env| {
        env.storage.originals = OriginalsChoice::Moved;
        env.tuning.originals_waiting_bytes = Some(limit);
    });
    let (target, stores) = (inst.backup_target().unwrap().unwrap(), inst.stores_beside().unwrap());
    let writer = Writer::start(inst);
    let go = AtomicBool::new(false);
    let mover = MoverHandle::start(&writer, Box::new(|_, _| true)).unwrap().unwrap();
    let mut look = backup::look(&writer, &target, false, &|_, _| {}, &go).unwrap();
    assert_eq!(look.held(), 6);
    let within = |_, _| {
        let waits = stores.waits().unwrap();
        assert!(waits.bytes + waits.sent_bytes <= limit, "{waits:?}");
    };
    all_done(&look.put_back(&target, &writer, &within, &go).unwrap(), 6);
    let end = Instant::now() + Duration::from_secs(60);
    while stores.waits().unwrap().originals > 0 || w.storage().originals() != names {
        assert!(Instant::now() < end, "{:?}", stores.waits().unwrap());
        std::thread::sleep(Duration::from_millis(50));
    }
    drop(mover);
    writer.shutdown();
    verified(&w);
}

#[test]
fn an_original_that_lies_only_in_restic_comes_back_into_the_storage() {
    let Some(w) = backed_up_before_the_storage(2) else { return };
    let name = w.storage().originals()[0].clone();
    w.storage().set_file(&name, None);
    let mut look = look(&w, false);
    assert_eq!((look.lost().len(), look.held()), (1, 1), "{:?}", look.lost());
    all_done(&put_back(&w, &mut look), 1);
    assert!(w.storage().file(&name).is_some());
    assert!(!w.folder().join("originals").exists());
    verified(&w);
}

#[test]
fn a_damaged_copy_is_passed_over_for_an_older_backup_in_restic() {
    let Some(w) = backed_up_before_the_storage(1) else { return };
    is_whole(&w.push());
    let name = w.storage().originals()[0].clone();
    let copy = w.copy(last(&name));
    let damaged = flipped(&fs::read(&copy).unwrap());
    fs::write(&copy, &damaged).unwrap();
    w.storage().set_file(&name, None);
    let mut look = look(&w, false);
    assert_eq!((look.lost().len(), look.held()), (1, 1), "{:?}", look.lost());
    all_done(&put_back(&w, &mut look), 1);
    assert!(w.storage().file(&name).is_some());
    assert_eq!(fs::read(&copy).unwrap(), damaged, "the copy stays as it is");
    verified(&w);
}

#[test]
fn a_copy_put_aside_that_is_whole_after_all_is_used() {
    let Some(w) = backed_up(2) else { return };
    let name = w.storage().originals()[0].clone();
    let copy = w.copy(last(&name));
    let aside = copy.with_extension("damaged");
    fs::rename(&copy, &aside).unwrap();
    w.storage().set_file(&name, None);
    let mut look = look(&w, false);
    assert_eq!((look.lost().len(), look.held()), (1, 1), "{:?}", look.lost());
    all_done(&put_back(&w, &mut look), 1);
    assert!(w.storage().file(&name).is_some());
    assert!(aside.exists() && !copy.exists(), "the backup folder stays as it was");
    verified(&w);
}

#[test]
fn an_original_whose_copy_is_gone_or_damaged_is_named_as_in_no_backup() {
    let Some(w) = backed_up(3) else { return };
    let names = w.storage().originals();
    let (gone, wrong) = (last(&names[0]), last(&names[1]));
    fs::remove_file(w.copy(gone)).unwrap();
    let copy = w.copy(wrong);
    fs::write(&copy, flipped(&fs::read(&copy).unwrap())).unwrap();
    for name in &names[..2] {
        w.storage().set_file(name, None);
    }
    let mut look = look(&w, false);
    let lost = look.lost();
    assert_eq!((lost.len(), look.held()), (2, 1), "{lost:?}");
    // Its length is right, so only putting it back tells.
    let held = |id: &str| lost.iter().find(|l| l.file.ends_with(id)).unwrap().backup.is_some();
    assert!(!held(gone) && held(wrong), "{lost:?}");
    let report = put_back(&w, &mut look);
    assert_eq!((report.done, report.left.len(), &report.ended), (0, 2, &None), "{report:?}");
    assert!(report.left.iter().all(|one| one.why == "in no backup"), "{report:?}");
    assert_eq!(w.storage().originals(), names[2..]);
}

#[test]
fn the_backup_folder_is_as_it_was_after_a_look_and_a_putting_back() {
    let Some(w) = backed_up(3) else { return };
    let names = w.storage().originals();
    // One that is whole under the name of a damaged one, and one that is damaged.
    let aside = w.copy(last(&names[0]));
    fs::rename(&aside, aside.with_extension("damaged")).unwrap();
    let damaged = w.copy(last(&names[1]));
    fs::write(&damaged, flipped(&fs::read(&damaged).unwrap())).unwrap();
    for name in &names {
        w.storage().set_file(name, None);
    }
    let snapshot = || {
        let mut all = folder_snapshot(&w.folder());
        all.retain(|(name, ..)| !name.starts_with("originals/.busy/"));
        all
    };
    let before = snapshot();
    let mut look = look(&w, true);
    let report = put_back(&w, &mut look);
    assert_eq!((report.done, report.left.len()), (2, 1), "{report:?}");
    assert_eq!(snapshot(), before);
}

#[test]
fn a_storage_that_was_away_for_a_moment_does_not_end_a_look() {
    let Some(w) = backed_up(3) else { return };
    let name = w.storage().originals()[0].clone();
    w.storage().set_file(&name, None);
    for full in [false, true] {
        let inst = w.open();
        w.storage().trouble(Trouble {
            // Twice in a row: after the third the storage counts as away.
            refuse: Some((2, 503)),
            ..Default::default()
        });
        let look = look_with(inst, full).unwrap();
        let wrong: Vec<_> = look.lost().iter().map(|l| l.wrong).collect();
        assert_eq!(wrong, ["missing"], "full: {full}");
    }
}

#[test]
fn a_name_the_listing_lacks_is_asked_for_before_it_counts_as_missing() {
    let Some(w) = backed_up(3) else { return };
    let name = w.storage().originals()[0].clone();
    let bytes = w.storage().file(&name).unwrap();
    let inst = w.open();
    // Listings show what is there now; the file comes after.
    w.storage().set_file(&name, None);
    w.storage().trouble(Trouble {
        old_listing: true,
        ..Default::default()
    });
    w.storage().set_file(&name, Some(&bytes));
    w.storage().asked();
    let look = look_with(inst, false).unwrap();
    assert!(look.lost().is_empty(), "{:?}", look.lost());
    let asked = w.storage().asked();
    assert!(asked.iter().any(|one| one.contains(last(&name))), "{asked:?}");
}

#[test]
fn a_note_without_its_file_is_mended_by_the_next_putting_back() {
    let Some(w) = backed_up(2) else { return };
    let name = w.storage().originals()[0].clone();
    let sound = w.storage().file(&name).unwrap();
    // Replacing a damaged one was cut off: the note is there, and the file not yet.
    w.storage().set_file(&name, Some(&flipped(&sound)));
    let notes = w.sb.data().join("originals").join(w.sb.family_folder()).join(".leaving");
    fs::create_dir_all(&notes).unwrap();
    fs::write(notes.join(last(&name)), b"").unwrap();
    let mut look = look(&w, false);
    let wrong: Vec<_> = look.lost().iter().map(|l| l.wrong).collect();
    assert_eq!((&wrong[..], look.held()), (&["missing"][..], 1));
    all_done(&put_back(&w, &mut look), 1);
    // The damaged file is gone, and a whole one took its place: `verified` reads it.
    assert_ne!(w.storage().file(&name).unwrap(), flipped(&sound));
    assert_eq!(fs::read_dir(&notes).unwrap().count(), 0);
    verified(&w);
}

#[test]
fn an_original_purged_after_the_look_stays_away_from_the_storage() {
    let Some(w) = backed_up(2) else { return };
    let names = w.storage().originals();
    for name in &names {
        w.storage().set_file(name, None);
    }
    let mut look = look(&w, false);
    assert_eq!(look.held(), 2);
    let inst = w.open();
    let assets = vec![w.sb.asset_ids()[0].clone()];
    inst.submit("family", Op::AssetTrash { assets }, None, "user:test").unwrap();
    trash::empty(&inst, "family", 0, "user:test").unwrap().unwrap();
    drop(inst);
    all_done(&put_back(&w, &mut look), 1);
    assert_eq!(w.storage().originals().len(), 1);
    assert_eq!(w.sb.originals().len(), 1, "and none lies here either");
    verified(&w);
}

#[test]
fn a_photo_that_could_not_be_put_back_is_tried_again_when_the_rest_had_to_wait() {
    let Some((w, names, limit)) = six_large() else { return };
    for name in &names {
        w.storage().set_file(name, None);
    }
    let inst = w.open_with(|env| {
        env.storage.originals = OriginalsChoice::Moved;
        env.tuning.originals_pause_ms = 5;
        env.tuning.originals_waiting_bytes = Some(limit);
    });
    let (target, stores) = (inst.backup_target().unwrap().unwrap(), inst.stores_beside().unwrap());
    let writer = Writer::start(inst);
    let (quiet, go) = (|_, _| {}, AtomicBool::new(false));
    let mut look = backup::look(&writer, &target, false, &quiet, &go).unwrap();
    // A file where the folder of the first one has to be.
    let first = w.sb.data().join(&look.lost()[0].file);
    let folder = first.parent().unwrap().to_owned();
    let _ = fs::remove_dir(&folder);
    fs::write(&folder, b"").unwrap();
    let report = look.put_back(&target, &writer, &quiet, &go).unwrap();
    assert!(report.ended.is_some() && !report.left.is_empty(), "{report:?}");
    assert_eq!(look.lost().len() as u64, 6 - report.done, "{report:?}");

    fs::remove_file(&folder).unwrap();
    let mut done = report.done;
    while done < 6 {
        for lib in stores.libraries().unwrap() {
            for one in stores.waiting(&lib.library_id).unwrap() {
                stores.move_original(&lib.library_id, &one.original).unwrap();
            }
        }
        let report = look.put_back(&target, &writer, &quiet, &go).unwrap();
        assert!(report.left.is_empty() && report.done > 0, "{report:?}");
        done += report.done;
    }
    writer.shutdown();
    verified(&w);
}

#[test]
fn damage_that_restic_has_is_passed_over_for_an_older_backup_with_copies() {
    let Some(mut w) = backed_up(1) else { return };
    // Back on the disk, so that the next backup gives the original to restic.
    let to = w.sb.dir.path().join("on-the-disk");
    let how = Copying {
        progress: &|_| {},
        waiting: &|_| {},
        stop: &AtomicBool::new(false),
    };
    let mut server = env(900);
    server.storage.backup_tool = w.tool_dir.clone();
    backup::restore_with(server, options(&w, &to, Some(OriginalsTo::Disk)), &how).unwrap();
    fs::remove_dir_all(w.sb.data()).unwrap();
    fs::rename(&to, w.sb.data()).unwrap();
    w.sb.storage = None;
    keep_the_folder(&w);
    let original = w.sb.original_files()[0].clone();
    let sound = fs::read(&original).unwrap();
    fs::write(&original, flipped(&sound)).unwrap();
    w.push();
    let mut look = look(&w, true);
    assert_eq!((look.lost().len(), look.held()), (1, 1), "{:?}", look.lost());
    all_done(&put_back(&w, &mut look), 1);
    assert_eq!(fs::read(&original).unwrap().len(), sound.len());
    verified(&w);
}

#[test]
fn what_else_comes_in_has_room_while_a_library_is_put_back_and_goes_first_when_it_had_none() {
    let Some((w, names, two)) = six_large() else { return };
    for name in &names {
        w.storage().set_file(name, None);
    }
    // Nobody moves them here, so what is let in stays.
    let inst = w.open_with(|env| {
        env.storage.originals = OriginalsChoice::Moved;
        env.tuning.originals_pause_ms = 5;
        env.tuning.originals_waiting_bytes = Some(2 * two);
    });
    let (target, stores) = (inst.backup_target().unwrap().unwrap(), inst.stores_beside().unwrap());
    let lib = stores.libraries().unwrap()[0].library_id.clone();
    let writer = Writer::start(inst);
    let (quiet, go) = (|_, _| {}, AtomicBool::new(false));
    let mut look = backup::look(&writer, &target, false, &quiet, &go).unwrap();
    let report = look.put_back(&target, &writer, &quiet, &go).unwrap();
    assert_eq!((report.done, report.ended.is_some()), (2, true), "{report:?}");
    // The other half is an upload's.
    let upload = stores.promise(&lib, two / 2).unwrap().expect("there is room for an upload");
    assert!(stores.promise(&lib, two).unwrap().is_none(), "and none for a larger one");
    drop(upload);

    for one in stores.waiting(&lib).unwrap() {
        stores.move_original(&lib, &one.original).unwrap();
    }
    let report = look.put_back(&target, &writer, &quiet, &go).unwrap();
    assert_eq!((report.done, report.ended.is_some()), (0, true), "{report:?}");
    assert!(stores.promise(&lib, two).unwrap().is_some(), "the larger one goes first");
    writer.shutdown();
}

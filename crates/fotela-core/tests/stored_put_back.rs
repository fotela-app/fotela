//! Putting back originals that are in a storage, from a backup's copies and from restic. The tests
//! need restic; without it they say `NOT TESTED` (and fail when `FOTELA_TEST_BACKUP=works`).
#![cfg(not(windows))]

use crate::common::photo;
use crate::stored_backup::{World, is_whole};
use fotela_core::backup::{self, Look, PutBack};
use fotela_core::{Instance, OriginalsChoice, Result, VerifyOptions, Writer};
use fotela_store::backup::{Busy, Taken};
use fotela_store::s3::pretend::Trouble;
use std::sync::atomic::AtomicBool;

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
    let Some(w) = World::new(0) else { return };
    for n in 0..6 {
        let mut bytes = photo(n);
        // What sealing adds counts for nothing then.
        bytes.resize(20_000, 0);
        w.sb.write(&format!("{n}.jpg"), &bytes);
    }
    w.open().import("family", &w.sb.src()).unwrap();
    is_whole(&w.push());
    let names = w.storage().originals();
    let sizes = names.iter().map(|name| w.storage().file(name).unwrap().len() as u64);
    let limit = sizes.max().unwrap() * 2;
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

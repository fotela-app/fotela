//! The backup of a library whose originals are in a storage: they lie beside restic's files. The
//! tests need restic; without it they say `NOT TESTED` (and fail when `FOTELA_TEST_BACKUP=works`).
#![cfg(not(windows))]

use crate::common::{Sandbox, env, init_encrypted, list, photo};
use fotela_core::backup::{self, Copied, Progress, Report, Setup, Step};
use fotela_core::{Env, Error, Instance, OriginalsChoice, Result, StorageOptions, Tuning, trash};
use fotela_protocol::{BackupTags, CopyState, InstanceId, Op, OriginalsList, Part};
use fotela_store::backup::{BackupTool, Busy, Repo, Taken};
use fotela_store::s3::pretend::{Pretend, Trouble};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Mutex, Once};

fn quietly(_: Step, _: Progress) {}

fn go() -> AtomicBool {
    AtomicBool::new(false)
}

struct World {
    sb: Sandbox,
    tool: BackupTool,
    tool_dir: Option<PathBuf>,
    opens: std::cell::Cell<u128>,
}

impl World {
    /// `n` photos in a storage, and a backup folder.
    fn new(n: u32) -> Option<World> {
        World::with(n, OriginalsChoice::AtOnce)
    }

    fn with(n: u32, originals: OriginalsChoice) -> Option<World> {
        let w = World::of(Sandbox::stored())?;
        for i in 0..n {
            w.sb.write(&format!("{i}.jpg"), &photo(i));
        }
        let inst = w.open_with(|env| env.storage.originals = originals);
        inst.import("family", &w.sb.src()).unwrap();
        w.set_up(&inst, true);
        Some(w)
    }

    fn of(sb: Sandbox) -> Option<World> {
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
        Some(World {
            sb,
            tool,
            tool_dir,
            opens: std::cell::Cell::new(500),
        })
    }

    fn set_up(&self, inst: &Instance, encrypted: bool) {
        fs::create_dir(self.folder()).unwrap();
        let id = InstanceId::parse(&inst.status().unwrap().instance_id).unwrap();
        let setup = Setup {
            encrypted,
            ..Default::default()
        };
        let folder = self.folder().canonicalize().unwrap();
        let doc = backup::prepare_known(self.tool_dir.as_deref(), &id, &folder, setup, None).unwrap();
        inst.backup_record(&doc).unwrap();
    }

    fn folder(&self) -> PathBuf {
        self.sb.dir.path().join("backup")
    }

    fn open(&self) -> Instance {
        self.open_with(|_| ())
    }

    fn open_with(&self, change: impl FnOnce(&mut Env)) -> Instance {
        self.open_at(&self.sb.data(), change)
    }

    fn open_at(&self, data: &Path, change: impl FnOnce(&mut Env)) -> Instance {
        self.opens.set(self.opens.get() + 1);
        let plain = env(self.opens.get());
        let mut env = Env {
            storage: StorageOptions {
                backup_tool: self.tool_dir.clone(),
                ..plain.storage
            },
            tuning: Tuning {
                originals_pause_ms: 100,
                ..plain.tuning
            },
            ..env(self.opens.get())
        };
        change(&mut env);
        Instance::open(data, env).unwrap()
    }

    fn storage(&self) -> &Pretend {
        self.sb.storage.as_ref().unwrap()
    }

    /// The storage's name of the original called `name`.
    fn there(&self, name: &str) -> String {
        let names = self.storage().originals();
        names.into_iter().find(|n| n.ends_with(name)).unwrap()
    }

    /// What the backup folder has beside restic's files, by the last part of its name.
    fn copies(&self) -> BTreeMap<String, Vec<u8>> {
        let folder = self.folder().join("originals");
        let files = list(&folder).into_iter().filter(|name| !name.starts_with(".busy/"));
        files
            .map(|name| {
                (
                    name.rsplit('/').next().unwrap().to_owned(),
                    fs::read(folder.join(name)).unwrap(),
                )
            })
            .collect()
    }

    fn copy(&self, name: &str) -> PathBuf {
        let folder = self.folder().join("originals");
        folder.join(list(&folder).into_iter().find(|n| n.ends_with(name)).unwrap())
    }

    /// What the storage has, named as the copies are.
    fn stored(&self) -> BTreeMap<String, Vec<u8>> {
        let names = self.storage().originals().into_iter();
        names
            .map(|name| {
                (
                    name.rsplit('/').next().unwrap().to_owned(),
                    self.storage().file(&name).unwrap(),
                )
            })
            .collect()
    }

    fn repo(&self) -> Repo {
        Repo::new(self.tool.clone(), &self.folder(), None)
    }

    /// The snapshots of `part`, the oldest first.
    fn snapshots(&self, part: Part) -> Vec<(String, BackupTags)> {
        let all = self.repo().snapshots().unwrap().into_iter();
        all.map(|s| (s.id, BackupTags::parse(&s.tags).unwrap()))
            .filter(|(_, tags)| tags.part == part)
            .collect()
    }

    /// The list of the newest backup.
    fn list(&self) -> OriginalsList {
        let (cut, tags) = self.snapshots(Part::Cut).pop().unwrap();
        let list = OriginalsList::parse(&self.repo().read(&cut, "originals.txt", &go()).unwrap()).unwrap();
        assert_eq!(tags.copies, Some(list.whole_bytes()));
        list
    }

    fn push(&self) -> Report {
        push(&self.open(), &quietly).unwrap()
    }
}

fn ahead(inst: &Instance) -> Copied {
    inst.backup_ahead().unwrap().unwrap().run(&quietly, &go()).unwrap()
}

/// As the command does.
fn push(inst: &Instance, progress: &(dyn Fn(Step, Progress) + Sync)) -> Result<Report> {
    let copied = inst.backup_ahead()?.map(|ahead| ahead.run(progress, &go())).transpose()?;
    inst.backup_begin()?.with(copied).run(progress, &go())
}

fn is_whole(report: &Report) {
    assert!(report.complete, "{report:?}");
    assert_eq!(report.problems, []);
}

fn wrongs(report: &Report) -> Vec<&str> {
    assert!(!report.complete);
    report.problems.iter().map(|p| p.wrong.as_str()).collect()
}

fn flipped(bytes: &[u8]) -> Vec<u8> {
    let mut bytes = bytes.to_vec();
    let middle = bytes.len() / 2;
    bytes[middle] ^= 1;
    bytes
}

#[test]
fn a_library_whose_originals_were_moved_is_backed_up_and_every_copy_is_what_the_storage_has() {
    let Some(w) = World::new(6) else { return };
    let report = w.push();
    is_whole(&report);
    let copies = w.copies();
    assert_eq!(copies.len(), 6);
    assert_eq!(copies, w.stored());
    let bytes: usize = copies.values().map(Vec::len).sum();
    assert_eq!((report.copied, report.copied_bytes), (6, bytes as u64));

    let list = w.list();
    assert_eq!(list.0.len(), 6);
    for one in &list.0 {
        let copy = &copies[&one.name];
        assert_eq!(one.len, copy.len() as u64);
        assert_eq!(one.state, CopyState::Whole(*blake3::hash(copy).as_bytes()));
        assert_eq!(
            w.copy(&one.name).parent().unwrap().parent().unwrap(),
            w.folder().join("originals").join(one.library.as_str())
        );
    }
}

#[test]
fn originals_that_still_wait_here_are_copied_too_and_restic_gets_none() {
    let Some(w) = World::with(3, OriginalsChoice::Moved) else {
        return;
    };
    assert_eq!(w.storage().originals(), [""; 0]);
    let inst = w.open_with(|env| env.storage.originals = OriginalsChoice::Moved);
    is_whole(&push(&inst, &quietly).unwrap());
    let here: Vec<Vec<u8>> = w.sb.original_files().iter().map(|file| fs::read(file).unwrap()).collect();
    let copies: Vec<Vec<u8>> = w.copies().into_values().collect();
    assert_eq!(copies.len(), 3);
    assert!(here.iter().all(|file| copies.contains(file)));
    for (files, _) in w.snapshots(Part::Files) {
        assert_eq!(w.repo().list_files(&files, "/originals").unwrap(), [""; 0]);
        assert!(!w.repo().list_files(&files, "/meta").unwrap().is_empty());
    }
}

#[test]
fn a_second_backup_fetches_nothing_and_its_list_has_the_same_hashes() {
    let Some(w) = World::new(4) else { return };
    is_whole(&w.push());
    let first = w.list();
    let inst = w.open();
    w.storage().asked();
    let report = push(&inst, &quietly).unwrap();
    is_whole(&report);
    assert_eq!((report.copied, report.copied_bytes), (0, 0));
    assert_eq!(w.storage().asked(), [""; 0]);
    assert_eq!(w.list(), first);
    assert_eq!(w.snapshots(Part::Cut).len(), 2);
}

#[test]
fn a_photo_purged_while_it_copies_does_not_make_the_backup_incomplete() {
    let Some(w) = World::new(5) else { return };
    let inst = Mutex::new(w.open());
    let once = Once::new();
    let all = inst.lock().unwrap().backup_ahead().unwrap().unwrap();
    let gone = w.sb.asset_ids()[1].clone();
    let copied = all.run(
        &|_, _| {
            once.call_once(|| {
                let inst = inst.lock().unwrap();
                let assets = vec![gone.clone()];
                inst.submit("family", Op::AssetTrash { assets }, None, "user:test").unwrap();
                trash::empty(&inst, "family", 0, "user:test").unwrap();
            })
        },
        &go(),
    );
    assert_eq!(w.storage().originals().len(), 4);
    let begun = inst.lock().unwrap().backup_begin().unwrap();
    is_whole(&begun.with(Some(copied.unwrap())).run(&quietly, &go()).unwrap());
    assert_eq!(w.list().0.len(), 4);
    assert_eq!(w.copies(), w.stored());
}

#[test]
fn a_photo_that_came_while_it_copied_is_in_the_backup() {
    let Some(w) = World::new(2) else { return };
    let inst = w.open();
    let copied = ahead(&inst);
    w.sb.write("later.jpg", &photo(77));
    inst.import("family", &w.sb.src()).unwrap();
    let report = inst.backup_begin().unwrap().with(Some(copied)).run(&quietly, &go()).unwrap();
    is_whole(&report);
    assert_eq!((report.copied, w.list().0.len()), (3, 3));
    assert_eq!(w.copies(), w.stored());
}

#[test]
fn a_backup_without_a_copying_ahead_copies_all_the_same() {
    let Some(w) = World::new(3) else { return };
    let report = w.open().backup_begin().unwrap().run(&quietly, &go()).unwrap();
    is_whole(&report);
    assert_eq!(report.copied, 3);
    assert_eq!(w.copies(), w.stored());
}

#[test]
fn a_damaged_original_is_named_kept_beside_and_fetched_again_by_the_next_backup() {
    let Some(w) = World::new(3) else { return };
    let (name, sound) = w.stored().pop_first().unwrap();
    let there = w.there(&name);
    let damaged = flipped(&sound);
    w.storage().set_file(&there, Some(&damaged));
    assert_eq!(wrongs(&w.push()), ["damaged"]);
    let aside = format!("{name}.damaged");
    let copies = w.copies();
    assert_eq!((copies.get(&name), copies.get(&aside)), (None, Some(&damaged)));
    let state = |list: OriginalsList| list.0.into_iter().find(|one| one.name == name).unwrap().state;
    let listed = CopyState::Damaged(*blake3::hash(&damaged).as_bytes());
    assert_eq!(state(w.list()), listed);

    // It cannot be had at all now: what there is of it is still in the list.
    let inst = w.open();
    w.storage().trouble(Trouble {
        away: true,
        ..Default::default()
    });
    assert_eq!(wrongs(&push(&inst, &quietly).unwrap()), ["unreadable"]);
    assert_eq!(state(w.list()), listed);
    drop(inst);

    w.storage().trouble(Trouble::default());
    w.storage().set_file(&there, Some(&sound));
    let report = w.push();
    is_whole(&report);
    assert_eq!(report.copied, 1);
    assert_eq!(w.copies(), w.stored());
}

#[test]
fn a_storage_that_is_away_gives_an_incomplete_backup_with_the_metadata() {
    let Some(w) = World::new(3) else { return };
    let inst = w.open();
    w.storage().trouble(Trouble {
        away: true,
        ..Default::default()
    });
    let report = push(&inst, &quietly).unwrap();
    assert_eq!(wrongs(&report), ["unreadable"; 3]);
    assert!(
        report
            .problems
            .iter()
            .all(|p| p.asset_id.is_some() && p.library.as_deref() == Some("family"))
    );
    assert!(w.list().0.iter().all(|one| one.state == CopyState::Absent && one.len > 0));
    let (files, _) = w.snapshots(Part::Files).pop().unwrap();
    let sidecars = w.repo().list_files(&files, "/meta").unwrap();
    assert_eq!(sidecars.iter().filter(|name| name.contains("/assets/")).count(), 3);
    drop(inst);

    w.storage().trouble(Trouble::default());
    is_whole(&w.push());
    assert_eq!(w.copies(), w.stored());
}

#[test]
fn a_storage_that_was_away_for_a_moment_costs_the_backup_nothing() {
    let Some(w) = World::new(6) else { return };
    let inst = w.open();
    w.storage().trouble(Trouble {
        refuse: Some((5, 503)),
        ..Default::default()
    });
    is_whole(&push(&inst, &quietly).unwrap());
    assert_eq!(w.copies(), w.stored());
}

#[test]
fn a_copy_nobody_listed_that_was_damaged_is_not_used() {
    let Some(w) = World::new(3) else { return };
    // Killed after the copying.
    drop(ahead(&w.open()));
    let (name, sound) = w.copies().pop_first().unwrap();
    fs::write(w.copy(&name), flipped(&sound)).unwrap();
    let report = w.push();
    is_whole(&report);
    assert_eq!(report.copied, 1);
    assert_eq!(w.copies(), w.stored());
    let listed = w.list().0.into_iter().find(|one| one.name == name).unwrap();
    assert_eq!(listed.state, CopyState::Whole(*blake3::hash(&sound).as_bytes()));
}

#[test]
fn a_copy_that_is_too_short_is_copied_again() {
    let Some(w) = World::new(2) else { return };
    is_whole(&w.push());
    let (name, sound) = w.copies().pop_first().unwrap();
    fs::write(w.copy(&name), &sound[..sound.len() - 1]).unwrap();
    let report = w.push();
    is_whole(&report);
    assert_eq!(report.copied, 1);
    assert_eq!(w.copies(), w.stored());
}

/// `then` runs once, when the backup comes to `step`.
fn push_and(w: &World, step: Step, then: impl Fn() + Sync) -> Result<Report> {
    let hits = AtomicU32::new(0);
    let done = push(&w.open(), &|at, _| {
        if at == step && hits.fetch_add(1, Ordering::SeqCst) == 0 {
            then();
        }
    });
    assert!(hits.load(Ordering::SeqCst) > 0, "restic said nothing of {step:?}");
    done
}

#[test]
fn a_copy_that_goes_while_the_backup_runs_is_copied_again() {
    let Some(w) = World::new(3) else { return };
    let (name, folder) = (w.stored().pop_first().unwrap().0, w.folder().join("originals"));
    let report = push_and(&w, Step::Files, || {
        let copy = list(&folder).into_iter().find(|copy| copy.ends_with(&name)).unwrap();
        fs::remove_file(folder.join(copy)).unwrap();
    });
    let report = report.unwrap();
    is_whole(&report);
    assert_eq!(report.copied, 4);
    assert_eq!(w.copies(), w.stored());
}

#[test]
fn a_backup_that_lost_its_claim_makes_no_cut() {
    let Some(w) = World::new(1) else { return };
    let busy = w.folder().join("originals/.busy");
    for (step, number) in [(Step::Files, "50"), (Step::Cut, "60")] {
        let taken = || fs::write(busy.join(number), "another\nprune\n1\n").unwrap();
        let done = push_and(&w, step, taken);
        let why = done.unwrap_err().to_string();
        assert!(why.contains("took the folder over"), "{why}");
        assert_eq!(w.snapshots(Part::Cut), [], "{step:?}");
        fs::write(busy.join(number), "done\n").unwrap();
    }
    is_whole(&w.push());
}

#[test]
fn a_backup_waits_for_nobody_who_works_in_the_copies_and_says_who_it_is() {
    let Some(w) = World::new(1) else { return };
    let Taken::Got(pruning) = Busy::take(&w.folder(), "prune").unwrap() else {
        panic!("held")
    };
    let refused = push(&w.open(), &quietly).unwrap_err();
    assert!(matches!(refused, Error::Rejected(_)), "{refused:?}");
    let why = refused.to_string();
    assert!(why.contains("another program (prune)"), "{why}");
    drop(pruning);
    is_whole(&w.push());
}

#[test]
fn too_little_room_refuses_before_anything_is_fetched() {
    let Some(w) = World::new(3) else { return };
    let needed: usize = w.stored().values().map(Vec::len).sum();
    let with_room = |room: usize| w.open_with(|env| env.tuning.backup_room = Some(room as u64));
    let inst = with_room(needed - 1);
    let to_fetch = inst.backup_ahead().unwrap().unwrap().to_fetch().unwrap();
    assert_eq!((to_fetch.originals, to_fetch.bytes), (3, needed as u64));
    w.storage().asked();
    let refused = push(&inst, &quietly).unwrap_err();
    assert!(matches!(refused, Error::Rejected(_)), "{refused:?}");
    assert!(refused.to_string().contains(&needed.to_string()), "{refused}");
    assert_eq!(w.storage().asked(), [""; 0]);
    assert!(w.copies().is_empty());
    drop(inst);
    is_whole(&push(&with_room(needed), &quietly).unwrap());
}

#[test]
fn nothing_is_copied_into_a_folder_without_its_repository() {
    let Some(w) = World::new(1) else { return };
    // An empty mount point, once the disk is not there.
    fs::rename(w.folder(), w.sb.dir.path().join("the disk")).unwrap();
    fs::create_dir(w.folder()).unwrap();
    assert!(push(&w.open(), &quietly).is_err());
    assert_eq!(list(&w.folder()), [""; 0]);
}

#[test]
fn a_library_on_the_disk_makes_no_folder_of_copies() {
    let Some(w) = World::of(Sandbox::with(false)) else { return };
    let encrypted = w.sb.dir.path().join("encrypted");
    init_encrypted(&encrypted);
    w.sb.write("1.jpg", &photo(1));
    for (data, is_encrypted) in [(w.sb.data(), false), (encrypted, true)] {
        let mut inst = w.open_at(&data, |_| ());
        if inst.libraries().is_empty() {
            inst.create_library("family", None).unwrap();
        }
        inst.import("family", &w.sb.src()).unwrap();
        w.set_up(&inst, is_encrypted);
        assert!(inst.backup_ahead().unwrap().is_none());
        let report = push(&inst, &quietly).unwrap();
        is_whole(&report);
        assert_eq!(report.copied, 0);
        assert!(!w.folder().join("originals").exists());
        let (cut, tags) = w.snapshots(Part::Cut).pop().unwrap();
        assert_eq!(tags.copies, None);
        assert!(!w.repo().list_files(&cut, "/").unwrap().contains(&"originals.txt".to_owned()));
        let (files, _) = w.snapshots(Part::Files).pop().unwrap();
        assert_eq!(w.repo().list_files(&files, "/originals").unwrap().len(), 1);
        fs::remove_dir_all(w.folder()).unwrap();
    }
}

#[test]
fn such_a_backup_is_not_restored_without_its_originals() {
    let Some(w) = World::new(1) else { return };
    is_whole(&w.push());
    let to = w.sb.dir.path().join("copy");
    let options = backup::RestoreOptions {
        from: w.folder(),
        target: to.clone(),
        at: None,
        external_to: None,
        password: None,
        keys: None,
        recovery_code: false,
        full: true,
    };
    let env = Env {
        storage: StorageOptions {
            backup_tool: w.tool_dir.clone(),
            ..Default::default()
        },
        ..env(900)
    };
    let refused = backup::restore(env, options).unwrap_err().to_string();
    assert!(refused.contains("this backup has its originals beside it"), "{refused}");
    assert!(!to.exists());
}

//! The backup of a library whose originals are in a storage: they lie beside restic's files. The
//! tests need restic; without it they say `NOT TESTED` (and fail when `FOTELA_TEST_BACKUP=works`).
#![cfg(not(windows))]

use crate::common::{Sandbox, env, init_encrypted, list, photo};
use fotela_core::backup::{self, Copied, Copying, OriginalsTo, Progress, Report, RestoreOptions, RestoreReport, Setup, Step};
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

pub struct World {
    pub sb: Sandbox,
    tool: BackupTool,
    pub tool_dir: Option<PathBuf>,
    opens: std::cell::Cell<u128>,
}

impl World {
    /// `n` photos in a storage, and a backup folder.
    pub fn new(n: u32) -> Option<World> {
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

    pub fn of(sb: Sandbox) -> Option<World> {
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

    pub fn set_up(&self, inst: &Instance, encrypted: bool) {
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

    pub fn folder(&self) -> PathBuf {
        self.sb.dir.path().join("backup")
    }

    pub fn open(&self) -> Instance {
        self.open_with(|_| ())
    }

    pub fn open_with(&self, change: impl FnOnce(&mut Env)) -> Instance {
        self.open_at(&self.sb.data(), change)
    }

    pub fn open_at(&self, data: &Path, change: impl FnOnce(&mut Env)) -> Instance {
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

    pub fn storage(&self) -> &Pretend {
        self.sb.storage.as_ref().unwrap()
    }

    /// The storage's name of the original called `name`.
    pub fn there(&self, name: &str) -> String {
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

    pub fn copy(&self, name: &str) -> PathBuf {
        let folder = self.folder().join("originals");
        folder.join(list(&folder).into_iter().find(|n| n.ends_with(name)).unwrap())
    }

    /// What the storage has, named as the copies are.
    pub fn stored(&self) -> BTreeMap<String, Vec<u8>> {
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

    pub fn push(&self) -> Report {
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

pub fn is_whole(report: &Report) {
    assert!(report.complete, "{report:?}");
    assert_eq!(report.problems, []);
}

fn wrongs(report: &Report) -> Vec<&str> {
    assert!(!report.complete);
    report.problems.iter().map(|p| p.wrong.as_str()).collect()
}

pub fn flipped(bytes: &[u8]) -> Vec<u8> {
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
fn what_was_copied_into_another_folder_is_not_taken_for_this_one() {
    let Some(w) = World::new(2) else { return };
    let inst = w.open();
    let copied = ahead(&inst);
    // Another backup folder is set up before the cut is taken.
    let other = w.sb.dir.path().join("other");
    fs::create_dir(&other).unwrap();
    let id = InstanceId::parse(&inst.status().unwrap().instance_id).unwrap();
    let setup = Setup {
        encrypted: true,
        ..Default::default()
    };
    let other = other.canonicalize().unwrap();
    let doc = backup::prepare_known(w.tool_dir.as_deref(), &id, &other, setup, None).unwrap();
    inst.backup_record(&doc).unwrap();
    let report = inst.backup_begin().unwrap().with(Some(copied)).run(&quietly, &go()).unwrap();
    is_whole(&report);
    assert_eq!(report.copied, 2);
    let there = list(&other.join("originals"));
    assert_eq!(there.iter().filter(|name| !name.starts_with(".busy/")).count(), 2);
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
fn originals_that_wait_here_are_copied_though_the_storage_is_away() {
    // More than are copied at a time, so that they would keep the others waiting.
    let Some(w) = World::new(6) else { return };
    let inst = w.open_with(|env| env.storage.originals = OriginalsChoice::Moved);
    let import = |n: u32| {
        w.sb.write(&format!("{n}.jpg"), &photo(n));
        inst.import("family", &w.sb.src().join(format!("{n}.jpg"))).unwrap();
    };
    import(20);
    import(21);
    w.storage().trouble(Trouble {
        away: true,
        ..Default::default()
    });
    let copied = ahead(&inst);
    assert_eq!(w.copies().len(), 2);
    // The storage was given up by now. Of the second one only this is left, which no photo is.
    import(22);
    let here = w.sb.data().join("originals");
    let before = list(&here);
    import(23);
    let last = list(&here).into_iter().find(|file| !before.contains(file)).unwrap();
    fs::write(here.join(&last), b"cut short").unwrap();
    let report = inst.backup_begin().unwrap().with(Some(copied)).run(&quietly, &go()).unwrap();
    assert_eq!(wrongs(&report).iter().filter(|wrong| **wrong == "unreadable").count(), 6);
    assert_eq!((report.copied, w.copies().len()), (3, 4));
    let aside = format!("{}.damaged", last.rsplit('/').next().unwrap());
    assert_eq!(w.copies()[&aside], b"cut short");
    assert_eq!(
        w.list()
            .0
            .iter()
            .filter(|one| matches!(one.state, CopyState::Whole(_)))
            .count(),
        3
    );
}

#[cfg(unix)]
#[test]
fn a_copy_nobody_listed_that_cannot_be_read_is_copied_again() {
    use std::os::unix::fs::PermissionsExt;
    let Some(w) = World::new(2) else { return };
    drop(ahead(&w.open()));
    let copy = w.copy(w.copies().keys().next().unwrap());
    fs::set_permissions(&copy, fs::Permissions::from_mode(0o000)).unwrap();
    if fs::read(&copy).is_ok() {
        println!("NOT TESTED: this user reads files it has no permission for (root?)");
        return;
    }
    let report = w.push();
    is_whole(&report);
    assert_eq!(report.copied, 1);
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
        assert_eq!(verify(&w, true), [""; 0]);
        assert_eq!(prune(&w, true).unwrap().copies, 0);
        assert!(!w.folder().join("originals").exists());
        fs::remove_dir_all(w.folder()).unwrap();
    }
}

#[test]
fn what_restic_finds_wrong_is_told_though_the_snapshots_cannot_be_listed() {
    let Some(w) = World::new(1) else { return };
    is_whole(&w.push());
    let folder = w.folder().join("snapshots");
    let snapshot = fs::read_dir(&folder).unwrap().next().unwrap().unwrap().path();
    fs::remove_file(&snapshot).unwrap();
    fs::write(&snapshot, b"not what restic wrote").unwrap();
    let problems = verify(&w, false);
    assert!(problems.iter().any(|p| p.contains("damaged snapshot")), "{problems:?}");
}

/// Has restic do something with the folder.
fn restic(w: &World, args: &[&str]) {
    let done = std::process::Command::new(w.tool_dir.as_ref().unwrap().join("restic"))
        .args(["--no-cache", "--insecure-no-password", "-r"])
        .arg(w.folder())
        .args(args)
        .output()
        .unwrap();
    assert!(done.status.success(), "{done:?}");
}

/// Dates the snapshots of the oldest backup `days` back, contents and tags as they were.
fn make_oldest_old(w: &World, days: i64) {
    let mut all = w.repo().snapshots().unwrap();
    let backup = |tags: &[String]| BackupTags::parse(tags).unwrap().backup;
    let oldest = all.iter().map(|s| backup(&s.tags)).min().unwrap();
    all.retain(|s| backup(&s.tags) == oldest);
    let at = jiff::Timestamp::now() - jiff::SignedDuration::from_hours(24 * days);
    let at = at.strftime("%Y-%m-%d %H:%M:%S").to_string();
    let ids = all.iter().map(|s| s.id.as_str());
    restic(
        w,
        &["rewrite", "--forget", "--new-time", &at]
            .into_iter()
            .chain(ids)
            .collect::<Vec<_>>(),
    );
}

/// Dates a file `days` back.
fn age(path: &Path, days: u64) {
    let file = fs::File::options().write(true).open(path).unwrap();
    file.set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(days * 86_400))
        .unwrap();
}

fn prune(w: &World, apply: bool) -> Result<backup::Pruned> {
    backup::prune(w.tool_dir.as_deref(), &w.folder(), None, apply)
}

fn verify(w: &World, full: bool) -> Vec<String> {
    let verified = backup::verify(w.tool_dir.as_deref(), &w.folder(), None, full).unwrap();
    assert_eq!(verified.ok, verified.problems.is_empty());
    verified.problems
}

fn is_whole_now(w: &World) -> bool {
    let inst = w.open();
    let is_whole = inst.backup_target().unwrap().unwrap().newest_is_whole().unwrap();
    let status = inst.backup_status().unwrap().unwrap();
    assert_eq!(status.problem, None);
    assert_eq!(status.lacks_copies, status.newest.unwrap().complete && !is_whole);
    is_whole
}

fn purge_one(w: &World) {
    let inst = w.open();
    let assets = vec![w.sb.asset_ids()[0].clone()];
    inst.submit("family", Op::AssetTrash { assets }, None, "user:test").unwrap();
    trash::empty(&inst, "family", 0, "user:test").unwrap();
}

#[test]
fn a_copy_that_no_list_names_goes_after_thirty_days_and_not_before() {
    let Some(w) = World::new(2) else { return };
    is_whole(&w.push());
    let bytes = w.copies().into_values().next().unwrap();
    let folder = w
        .copy(w.copies().keys().next().unwrap())
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_owned();
    let mut names = Vec::new();
    for (digit, end, days) in [("a", "", 31), ("b", "", 29), ("c", ".damaged", 31), ("d", ".damaged", 29)] {
        let name = format!("{}{end}", digit.repeat(64));
        fs::create_dir_all(folder.join(digit.repeat(2))).unwrap();
        let path = folder.join(digit.repeat(2)).join(&name);
        fs::write(&path, &bytes).unwrap();
        age(&path, days);
        names.push(name);
    }
    for (name, _) in w.stored() {
        age(&w.copy(&name), 100);
    }
    let before = w.copies();
    let would = prune(&w, false).unwrap();
    assert_eq!((would.copies, would.copies_bytes), (2, 2 * bytes.len() as u64));
    assert_eq!(w.copies(), before);
    let done = prune(&w, true).unwrap();
    assert_eq!(
        (done.copies, done.copies_bytes, done.copies_kept),
        (2, 2 * bytes.len() as u64, None)
    );
    let left = w.copies();
    assert_eq!(left.len(), 4);
    assert!(left.contains_key(&names[1]) && left.contains_key(&names[3]));
    assert_eq!(prune(&w, true).unwrap().copies, 0);
}

#[test]
fn a_copy_that_an_older_backup_still_names_stays() {
    let Some(w) = World::new(3) else { return };
    // One that is damaged, and one that nobody can have.
    let mut stored = w.stored().into_iter();
    let (damaged, bytes) = stored.next().unwrap();
    w.storage().set_file(&w.there(&damaged), Some(&flipped(&bytes)));
    let (absent, bytes) = stored.next().unwrap();
    w.storage().set_file(&w.there(&absent), None);
    assert_eq!(wrongs(&w.push()).len(), 2);
    let extra = w.copy(&format!("{damaged}.damaged"));
    let folder = extra.parent().unwrap().parent().unwrap().join(&absent[..2]);
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join(&absent), bytes).unwrap();
    for _ in 0..3 {
        purge_one(&w);
    }
    let report = w.push();
    is_whole(&report);
    assert_eq!(w.list().0, []);
    let before = w.copies();
    assert_eq!(before.len(), 3);
    for name in before.keys() {
        age(&w.copy(name), 100);
    }
    let done = prune(&w, true).unwrap();
    assert_eq!((done.copies, w.copies()), (0, before));

    let old = w.snapshots(Part::Cut)[0].0.clone();
    w.repo().forget(&[old]).unwrap();
    assert_eq!(prune(&w, true).unwrap().copies, 3);
    assert!(w.copies().is_empty());
}

/// An old copy that no list names.
fn stray_copy(w: &World) -> PathBuf {
    let name = w.copies().into_keys().next().unwrap();
    let stray = w.copy(&name).with_file_name(format!("{}{}", &name[..2], "e".repeat(62)));
    fs::write(&stray, b"nobody names it").unwrap();
    age(&stray, 100);
    stray
}

#[test]
fn no_copy_goes_when_one_list_cannot_be_read() {
    let Some(w) = World::new(1) else { return };
    is_whole(&w.push());
    let stray = stray_copy(&w);
    // A cut whose list is of a version this fotela does not know.
    let beside = tempfile::tempdir().unwrap();
    fs::write(beside.path().join("originals.txt"), "fotela originals 2\n").unwrap();
    let mut tags = w.snapshots(Part::Cut).pop().unwrap().1;
    tags.backup = InstanceId::from_u128(u128::MAX >> 2).to_string();
    let list = beside.path().join("originals.txt");
    w.repo()
        .push(fotela_store::backup::Push {
            cwd: beside.path(),
            files: &mut [list.file_name().unwrap().to_owned()].into_iter(),
            tags: &tags.to_tags(),
            parent: None,
            progress: &|_| (),
            stop: &go(),
        })
        .unwrap();
    let done = prune(&w, true).unwrap();
    assert_eq!(done.copies, 0);
    assert!(done.copies_kept.unwrap().contains(&tags.backup));
    assert!(stray.exists());
    assert!(
        verify(&w, false)
            .iter()
            .any(|p| p.contains("cannot be read") && p.contains(&tags.backup))
    );
    assert!(!is_whole_now(&w));
    w.repo().forget(&[w.snapshots(Part::Cut).pop().unwrap().0]).unwrap();
    assert_eq!(prune(&w, true).unwrap().copies, 1);
    assert!(!stray.exists());
}

#[test]
fn no_copy_goes_when_a_backup_that_says_it_has_a_list_gives_none() {
    let Some(w) = World::new(1) else { return };
    is_whole(&w.push());
    let name = w.copies().into_keys().next().unwrap();
    age(&w.copy(&name), 100);
    let cut = w.snapshots(Part::Cut).pop().unwrap().0;
    restic(&w, &["rewrite", "--forget", "--exclude", "originals.txt", &cut]);
    let done = prune(&w, true).unwrap();
    assert_eq!(done.copies, 0);
    assert!(done.copies_kept.unwrap().contains("cannot be read"));
    assert!(w.copies().contains_key(&name));
    assert!(!is_whole_now(&w));
}

#[test]
fn what_somebody_else_keeps_in_the_folder_holds_no_copy_back() {
    let Some(w) = World::new(1) else { return };
    is_whole(&w.push());
    let stray = stray_copy(&w);
    let theirs = tempfile::tempdir().unwrap();
    fs::write(theirs.path().join("holiday.txt"), b"theirs").unwrap();
    restic(&w, &["backup", "--tag", "holiday", theirs.path().to_str().unwrap()]);
    let done = prune(&w, true).unwrap();
    assert_eq!((done.copies, done.copies_kept), (1, None));
    assert!(!stray.exists());
}

#[test]
fn a_snapshot_whose_tags_cannot_be_read_keeps_every_copy() {
    let Some(w) = World::new(1) else { return };
    is_whole(&w.push());
    let name = w.copies().into_keys().next().unwrap();
    age(&w.copy(&name), 100);
    // Two answers to which part it is are no answer.
    let cut = w.snapshots(Part::Cut).pop().unwrap().0;
    restic(&w, &["tag", "--add", "part=files", &cut]);
    let done = prune(&w, true).unwrap();
    assert_eq!(done.copies, 0);
    assert!(done.copies_kept.unwrap().contains("cannot be read"));
    assert!(w.copies().contains_key(&name));
}

#[test]
fn a_backup_that_lacks_a_copy_does_not_count_as_complete_so_the_older_one_stays() {
    let Some(w) = World::new(2) else { return };
    is_whole(&w.push());
    purge_one(&w);
    w.sb.write("later.jpg", &photo(50));
    w.open().import("family", &w.sb.src().join("later.jpg")).unwrap();
    is_whole(&w.push());
    make_oldest_old(&w, 60);
    assert!(is_whole_now(&w));
    assert_eq!(prune(&w, false).unwrap().remove.len(), 1);

    // The one that only the newer backup names.
    let old = OriginalsList::parse(&w.repo().read(&w.snapshots(Part::Cut)[0].0, "originals.txt", &go()).unwrap());
    let old = old.unwrap();
    let only_new = w
        .list()
        .0
        .into_iter()
        .find(|one| old.0.iter().all(|before| before.name != one.name))
        .unwrap();
    let copy = w.copy(&only_new.name);
    let bytes = fs::read(&copy).unwrap();
    for state in [None, Some(&bytes[1..])] {
        match state {
            None => fs::remove_file(&copy).unwrap(),
            Some(bytes) => fs::write(&copy, bytes).unwrap(),
        }
        assert!(!is_whole_now(&w));
        assert_eq!(prune(&w, true).unwrap().remove, []);
        assert_eq!(w.snapshots(Part::Cut).len(), 2);
        assert!(
            w.snapshots(Part::Cut).iter().all(|(_, tags)| tags.complete == Some(true)),
            "the tag stays"
        );
    }
    is_whole(&w.push());
    assert!(is_whole_now(&w));
    assert_eq!(prune(&w, true).unwrap().remove.len(), 1);
}

#[test]
fn an_older_backup_that_has_the_photo_in_restic_stays_while_the_newer_copy_is_missing() {
    let Some(w) = World::new(1) else { return };
    is_whole(&w.push());
    // As one from before the originals went to a storage: no list, and no tag that tells of one.
    let (cut, tags) = w.snapshots(Part::Cut).pop().unwrap();
    restic(&w, &["rewrite", "--forget", "--exclude", "originals.txt", &cut]);
    let cut = w.snapshots(Part::Cut).pop().unwrap().0;
    restic(&w, &["tag", "--remove", &format!("copies={}", tags.copies.unwrap()), &cut]);
    let cut = w.snapshots(Part::Cut).pop().unwrap();
    assert_eq!((cut.1.copies, cut.1.complete), (None, Some(true)));
    assert_eq!(w.repo().list_files(&cut.0, "/originals.txt").unwrap(), [""; 0]);

    is_whole(&w.push());
    make_oldest_old(&w, 60);
    let copies = w.folder().join("originals");
    let away = w.sb.dir.path().join("away");
    fs::rename(&copies, &away).unwrap();
    assert!(!is_whole_now(&w));
    assert_eq!(prune(&w, true).unwrap().remove, []);
    fs::rename(&away, &copies).unwrap();
    assert!(is_whole_now(&w));
    assert_eq!(prune(&w, true).unwrap().remove.len(), 1);
}

#[test]
fn verify_finds_a_copy_that_is_missing_or_too_short_and_changes_nothing() {
    let Some(w) = World::new(12) else { return };
    is_whole(&w.push());
    assert_eq!(verify(&w, false), [""; 0]);
    let names: Vec<String> = w.copies().into_keys().collect();
    fs::remove_file(w.copy(&names[0])).unwrap();
    let short = w.copy(&names[1]);
    fs::write(&short, b"short").unwrap();
    let before = list(&w.folder());
    let problems = verify(&w, false);
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(problems[0].contains(": 2 of its copies") && problems[0].contains(&names[0]) && problems[0].contains(&names[1]));
    for name in &names[2..] {
        fs::remove_file(w.copy(name)).unwrap();
    }
    let problems = verify(&w, false);
    assert!(
        problems[0].contains(": 12 of its copies") && problems[0].ends_with(", ..."),
        "{problems:?}"
    );
    let after = list(&w.folder());
    assert_eq!(after.len(), before.len() - 10, "and no .busy file is made");
}

#[test]
fn a_copy_with_one_wrong_byte_is_put_aside_by_a_full_verify_and_the_next_backup_mends_it() {
    let Some(w) = World::new(3) else { return };
    is_whole(&w.push());
    assert_eq!(verify(&w, true), [""; 0]);
    let (name, sound) = w.copies().pop_first().unwrap();
    let wrong = flipped(&sound);
    fs::write(w.copy(&name), &wrong).unwrap();
    assert_eq!(verify(&w, false), [""; 0], "its length says nothing");
    assert!(is_whole_now(&w));

    let problems = verify(&w, true);
    assert!(
        problems.iter().any(|p| p.contains(&name) && p.contains("make a backup")),
        "{problems:?}"
    );
    let copies = w.copies();
    assert_eq!(
        (copies.get(&name), copies.get(&format!("{name}.damaged"))),
        (None, Some(&wrong))
    );
    assert!(!is_whole_now(&w));

    let report = w.push();
    is_whole(&report);
    assert_eq!(report.copied, 1);
    assert_eq!(w.copies(), w.stored());
    assert!(is_whole_now(&w));
    assert_eq!(verify(&w, true), [""; 0]);
}

#[test]
fn a_backup_whose_copy_was_put_aside_does_not_count_as_complete_until_the_next_backup() {
    let Some(w) = World::new(2) else { return };
    is_whole(&w.push());
    is_whole(&w.push());
    make_oldest_old(&w, 60);
    let (name, sound) = w.copies().pop_first().unwrap();
    fs::write(w.copy(&name), flipped(&sound)).unwrap();
    assert!(!verify(&w, true).is_empty());
    // Every byte of it is there, under the name of a damaged one.
    assert_eq!(
        fs::metadata(w.copy(&format!("{name}.damaged"))).unwrap().len(),
        sound.len() as u64
    );
    assert!(!is_whole_now(&w));
    assert_eq!(prune(&w, true).unwrap().remove, []);
    is_whole(&w.push());
    assert_eq!(prune(&w, true).unwrap().remove.len(), 1);
}

#[test]
fn a_copy_that_was_put_aside_and_is_whole_gets_its_name_back() {
    let Some(w) = World::new(1) else { return };
    is_whole(&w.push());
    let before = w.copies();
    let copy = w.copy(before.keys().next().unwrap());
    fs::rename(&copy, copy.with_extension("damaged")).unwrap();
    assert!(!is_whole_now(&w));
    assert_eq!(verify(&w, true), [""; 0]);
    assert_eq!(w.copies(), before);
    assert!(is_whole_now(&w));
}

#[test]
fn a_photo_that_was_put_back_with_other_bytes_is_whole_under_both_hashes() {
    let Some(w) = World::new(1) else { return };
    is_whole(&w.push());
    let (name, first) = w.stored().pop_first().unwrap();
    // Sealed again: the same photo and length, other bytes.
    w.storage().set_file(&w.there(&name), None);
    w.sb.seal_again(&photo(0));
    let second = fs::read(&w.sb.original_files()[0]).unwrap();
    assert_ne!(first, second);
    assert_eq!(first.len(), second.len());
    fs::remove_file(w.copy(&name)).unwrap();
    is_whole(&w.push());
    assert_eq!(w.copies()[&name], second);
    for bytes in [&second, &first] {
        fs::write(w.copy(&name), bytes).unwrap();
        assert_eq!(verify(&w, true), [""; 0]);
    }
}

#[cfg(unix)]
#[test]
fn an_error_while_reading_a_copy_renames_nothing() {
    use std::os::unix::fs::PermissionsExt;
    let Some(w) = World::new(2) else { return };
    is_whole(&w.push());
    let name = w.copies().into_keys().next().unwrap();
    let copy = w.copy(&name);
    let before = list(&w.folder().join("originals"));
    fs::set_permissions(&copy, fs::Permissions::from_mode(0o000)).unwrap();
    if fs::read(&copy).is_ok() {
        eprintln!("run by somebody who may read everything: NOT TESTED");
        return;
    }
    let problems = verify(&w, true);
    assert!(
        problems.len() == 1 && problems[0].contains(&name) && problems[0].contains("cannot be read"),
        "{problems:?}"
    );
    fs::set_permissions(&copy, fs::Permissions::from_mode(0o600)).unwrap();
    let after = list(&w.folder().join("originals"));
    let copies = |all: &[String]| all.iter().filter(|n| !n.starts_with(".busy")).cloned().collect::<Vec<_>>();
    assert_eq!(copies(&after), copies(&before));
}

#[test]
fn pruning_and_a_full_verify_wait_for_nobody_who_works_in_the_copies() {
    let Some(w) = World::new(1) else { return };
    is_whole(&w.push());
    let Taken::Got(backup) = Busy::take(&w.folder(), "backup").unwrap() else {
        panic!("held")
    };
    let refused = prune(&w, true).unwrap_err().to_string();
    assert!(refused.contains("another program (backup)"), "{refused}");
    let refused = backup::verify(w.tool_dir.as_deref(), &w.folder(), None, true)
        .unwrap_err()
        .to_string();
    assert!(refused.contains("another program (backup)"), "{refused}");
    prune(&w, false).unwrap();
    assert_eq!(verify(&w, false), [""; 0]);
    drop(backup);
    prune(&w, true).unwrap();
}

/// Restores on a computer that knows nothing of the storage: its own environment, and no key file.
fn restore(w: &World, to: &Path, originals: Option<OriginalsTo>) -> Result<RestoreReport> {
    restore_and(w, to, originals, &|_| ())
}

fn restore_and(
    w: &World,
    to: &Path,
    originals: Option<OriginalsTo>,
    progress: &(dyn Fn(Progress) + Sync),
) -> Result<RestoreReport> {
    let how = Copying {
        progress,
        waiting: &|_| {},
        stop: &go(),
    };
    backup::restore_with(another_computer(w), options(w, to, originals), &how)
}

fn another_computer(w: &World) -> Env {
    Env {
        storage: StorageOptions {
            backup_tool: w.tool_dir.clone(),
            ..Default::default()
        },
        ..env(900)
    }
}

pub fn options(w: &World, to: &Path, originals: Option<OriginalsTo>) -> RestoreOptions {
    RestoreOptions {
        from: w.folder(),
        target: to.to_owned(),
        at: None,
        external_to: None,
        password: None,
        keys: None,
        recovery_code: false,
        full: true,
        originals,
    }
}

/// From here on nothing can be had from the storage, and its key is gone.
fn lose_the_storage(w: &World) {
    fs::remove_file(w.sb.dir.path().join("storage-key")).unwrap();
    w.storage().trouble(Trouble {
        away: true,
        ..Default::default()
    });
    w.storage().asked();
}

/// The originals of a data directory, by the last part of their names.
pub fn originals_in(data: &Path) -> BTreeMap<String, Vec<u8>> {
    let folder = data.join("originals");
    list(&folder)
        .into_iter()
        .map(|name| {
            (
                name.rsplit('/').next().unwrap().to_owned(),
                fs::read(folder.join(name)).unwrap(),
            )
        })
        .collect()
}

#[test]
fn a_backup_with_copies_is_restored_to_a_disk_on_a_computer_that_knows_no_storage() {
    let Some(w) = World::new(3) else { return };
    is_whole(&w.push());
    let stored = w.stored();
    lose_the_storage(&w);
    let to = w.sb.dir.path().join("copy");
    let report = restore(&w, &to, Some(OriginalsTo::Disk)).unwrap();
    assert!(report.verify.ok(), "{:?}", report.verify);
    assert_eq!(report.verify.blobs_hashed, 3);
    assert_eq!((report.originals_damaged, report.originals_missing), (vec![], vec![]));
    assert!(report.originals_set_aside);
    assert_eq!(originals_in(&to), stored);
    assert_eq!(w.storage().asked(), [""; 0]);
}

#[test]
fn a_backup_without_a_list_is_restored_as_before_without_being_asked() {
    let Some(w) = World::of(Sandbox::with(false)) else { return };
    w.sb.write("1.jpg", &photo(1));
    let inst = w.open();
    inst.import("family", &w.sb.src()).unwrap();
    w.set_up(&inst, false);
    is_whole(&push(&inst, &quietly).unwrap());
    drop(inst);
    let to = w.sb.dir.path().join("copy");
    let asked = backup::restore_look(&another_computer(&w), &options(&w, &to, None)).unwrap();
    assert_eq!(
        (asked.encrypted, asked.copies, asked.originals, asked.had_storage),
        (false, false, 0, false)
    );
    let report = restore(&w, &to, None).unwrap();
    assert!(report.verify.ok(), "{:?}", report.verify);
    assert_eq!(report.verify.blobs_hashed, 1);
    let said = serde_json::to_value(&report).unwrap();
    assert_eq!((said.get("originals_damaged"), said.get("originals_missing")), (None, None));
    assert!(!w.folder().join("originals").exists());
}

#[test]
fn a_backup_with_a_list_says_what_to_answer_when_nobody_can_be_asked_and_makes_nothing() {
    let Some(w) = World::new(3) else { return };
    is_whole(&w.push());
    let to = w.sb.dir.path().join("copy");
    let bytes: usize = w.stored().values().map(Vec::len).sum();
    lose_the_storage(&w);
    let folder = || (list(&w.folder()), list(&w.folder().join("originals/.busy")));
    let before = (folder(), fs::read_dir(w.folder().join("originals/.busy")).unwrap().count());
    let asked = backup::restore_look(&another_computer(&w), &options(&w, &to, None)).unwrap();
    assert_eq!((asked.encrypted, asked.copies, asked.had_storage), (true, true, true));
    assert_eq!((asked.originals, asked.bytes), (3, bytes as u64));

    let refused = restore(&w, &to, None).unwrap_err();
    assert!(matches!(refused, Error::Rejected(_)), "{refused:?}");
    assert_eq!(
        refused.to_string(),
        "this backup has its originals beside it: say where they go, --originals disk or --originals storage"
    );
    assert!(!to.exists());
    let after = (folder(), fs::read_dir(w.folder().join("originals/.busy")).unwrap().count());
    assert_eq!(after, before);
    assert_eq!(w.storage().asked(), [""; 0]);
}

#[test]
fn the_list_is_not_in_the_new_data_directory() {
    let Some(w) = World::new(1) else { return };
    is_whole(&w.push());
    lose_the_storage(&w);
    let to = w.sb.dir.path().join("copy");
    restore(&w, &to, Some(OriginalsTo::Disk)).unwrap();
    let there = list(&to);
    assert!(there.iter().all(|name| !name.ends_with("originals.txt")), "{there:?}");
    assert!(!to.join(".restoring").exists());
    assert_eq!(w.storage().asked(), [""; 0]);
}

#[test]
fn a_damaged_original_comes_back_as_it_is_and_is_named_and_an_absent_one_is_named() {
    let Some(w) = World::new(5) else { return };
    let mut stored = w.stored().into_iter();
    let (damaged, sound) = stored.next().unwrap();
    w.storage().set_file(&w.there(&damaged), Some(&flipped(&sound)));
    let (absent, _) = stored.next().unwrap();
    w.storage().set_file(&w.there(&absent), None);
    assert_eq!(wrongs(&w.push()).len(), 2);
    // Two that the backup had whole, and that the folder's disk has done something with since.
    let (gone, _) = stored.next().unwrap();
    fs::remove_file(w.copy(&gone)).unwrap();
    let (changed, bytes) = stored.next().unwrap();
    fs::write(w.copy(&changed), flipped(&bytes)).unwrap();
    let whole = stored.next().unwrap();

    let listed = w.list();
    lose_the_storage(&w);
    let label = |name: &str| {
        let one = listed.0.iter().find(|one| one.name == name).unwrap();
        format!("{} {name}", one.library)
    };
    let both = |a: &str, b: &str| {
        let mut both = vec![label(a), label(b)];
        both.sort();
        both
    };
    let to = w.sb.dir.path().join("copy");
    let mut report = restore(&w, &to, Some(OriginalsTo::Disk)).unwrap();
    report.originals_damaged.sort();
    report.originals_missing.sort();
    assert_eq!(report.originals_damaged, both(&damaged, &changed));
    assert_eq!(report.originals_missing, both(&absent, &gone));
    assert!(!report.verify.ok());
    let expected = BTreeMap::from([(damaged, flipped(&sound)), (changed, flipped(&bytes)), (whole.0, whole.1)]);
    assert_eq!(originals_in(&to), expected);
    assert_eq!(w.storage().asked(), [""; 0]);
}

#[test]
fn a_copy_put_aside_that_is_whole_after_all_is_used() {
    let Some(w) = World::new(2) else { return };
    is_whole(&w.push());
    let stored = w.stored();
    let copy = w.copy(stored.keys().next().unwrap());
    let aside = copy.with_extension("damaged");
    fs::rename(&copy, &aside).unwrap();
    lose_the_storage(&w);
    let to = w.sb.dir.path().join("copy");
    let report = restore(&w, &to, Some(OriginalsTo::Disk)).unwrap();
    assert!(report.verify.ok(), "{:?}", report.verify);
    assert_eq!((report.originals_damaged, report.originals_missing), (vec![], vec![]));
    assert_eq!(originals_in(&to), stored);
    assert!(aside.exists() && !copy.exists(), "the backup folder stays as it was");
    assert_eq!(w.storage().asked(), [""; 0]);
}

#[cfg(unix)]
#[test]
fn a_copy_that_cannot_be_read_ends_the_restore_and_leaves_no_data_directory() {
    use std::os::unix::fs::PermissionsExt;
    let Some(w) = World::new(2) else { return };
    is_whole(&w.push());
    let copy = w.copy(w.copies().keys().next().unwrap());
    fs::set_permissions(&copy, fs::Permissions::from_mode(0o000)).unwrap();
    if fs::read(&copy).is_ok() {
        println!("NOT TESTED: this user reads files it has no permission for (root?)");
        return;
    }
    let to = w.sb.dir.path().join("copy");
    let failed = restore(&w, &to, Some(OriginalsTo::Disk)).unwrap_err().to_string();
    assert!(failed.contains("the restore stopped half way"), "{failed}");
    assert!(!to.join("instance.json").exists());
    let taken = Busy::take(&w.folder(), "prune").unwrap();
    assert!(matches!(taken, Taken::Got(_)), "the folder is given back");
}

#[test]
fn a_restore_waits_for_nobody_and_says_what_works_in_the_folder() {
    let Some(w) = World::new(1) else { return };
    is_whole(&w.push());
    let to = w.sb.dir.path().join("copy");
    let copies: u64 = w.stored().values().map(|file| file.len() as u64).sum();
    lose_the_storage(&w);
    let Taken::Got(pruning) = Busy::take(&w.folder(), "prune").unwrap() else {
        panic!("held")
    };
    let refused = restore(&w, &to, Some(OriginalsTo::Disk)).unwrap_err();
    assert!(matches!(refused, Error::Rejected(_)), "{refused:?}");
    assert!(refused.to_string().contains("another program (prune)"), "{refused}");
    assert!(!to.exists());
    drop(pruning);

    // While the originals are copied it is the restore's, and free again while they are checked.
    let (copying, checking) = (AtomicU32::new(0), AtomicU32::new(0));
    let folder = w.folder();
    let free = || matches!(Busy::take(&folder, "prune").unwrap(), Taken::Got(_));
    restore_and(&w, &to, Some(OriginalsTo::Disk), &|progress| {
        if progress.files_total > 0 {
            assert!(free(), "still held during the check");
            checking.fetch_add(1, Ordering::SeqCst);
        } else if progress.bytes_done == progress.bytes_total && progress.bytes_total >= copies {
            assert!(!free(), "not held while copying");
            copying.fetch_add(1, Ordering::SeqCst);
        }
    })
    .unwrap();
    assert!(copying.load(Ordering::SeqCst) > 0 && checking.load(Ordering::SeqCst) > 0);
    assert_eq!(w.storage().asked(), [""; 0]);
}

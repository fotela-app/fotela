//! A backup of the data directory in a folder: the cut, the push, when it is
//! complete, and the rules for the folder. The tests
//! that push need restic; without it they say `NOT TESTED` (and fail when
//! `FOTELA_TEST_BACKUP=works`).

use crate::common;
use common::*;
use fotela_core::backup::{self, Report};
use fotela_core::trash;
use fotela_core::watch::config::Named;
use fotela_core::{Env, Error, Instance, Resolved, StorageOptions};
use fotela_protocol::InstanceId;
use fotela_store::backup::{BackupTool, Repo};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

const PASSWORD: &str = "correct horse battery staple";

/// The real restic, or `None` after saying `NOT TESTED`.
fn restic() -> Option<(BackupTool, Option<PathBuf>)> {
    let dir = std::env::var_os("FOTELA_BACKUP_TOOL_DIR").map(PathBuf::from);
    let found = BackupTool::find(dir.as_deref());
    match found {
        Some(tool) => {
            eprintln!("exercised {}", tool.describe());
            Some((tool, dir))
        }
        None => {
            eprintln!("no restic found: NOT TESTED");
            assert!(
                std::env::var("FOTELA_TEST_BACKUP").as_deref() != Ok("works"),
                "FOTELA_TEST_BACKUP=works but no restic was found"
            );
            None
        }
    }
}

fn env_with(apart: u128, tool: &Option<PathBuf>) -> Env {
    Env {
        storage: StorageOptions {
            backup_tool: tool.clone(),
            ..env(0).storage
        },
        ..env(apart)
    }
}

/// A data directory with photos, backed up into a folder of its own.
struct World {
    sb: Sandbox,
    tool: BackupTool,
    tool_dir: Option<PathBuf>,
    folder: PathBuf,
    opens: std::cell::Cell<u128>,
}

impl World {
    fn new(photos: u32, password: Option<&str>) -> Option<World> {
        let (tool, tool_dir) = restic()?;
        let sb = Sandbox::new();
        for n in 0..photos {
            sb.write(&format!("{n}.jpg"), &photo(n));
        }
        sb.open().import("family", &sb.src()).unwrap();
        let folder = sb.dir.path().join("backup");
        fs::create_dir(&folder).unwrap();
        let world = World {
            sb,
            tool,
            tool_dir,
            folder,
            opens: std::cell::Cell::new(1000),
        };
        let inst = world.open();
        let canonical = inst.backup_check_folder(&world.folder).unwrap();
        let doc = backup::prepare(world.tool_dir.as_deref(), &instance_id(&inst), &canonical, password, false).unwrap();
        inst.backup_record(&doc).unwrap();
        Some(world)
    }

    /// Every open gets a later id range than the one before, as a new process would.
    fn open(&self) -> Instance {
        let n = self.opens.get();
        self.opens.set(n + 1);
        Instance::open(&self.sb.data(), env_with(n, &self.tool_dir)).unwrap()
    }

    fn push(&self) -> Report {
        self.push_with(false)
    }

    fn push_with(&self, accept_gone: bool) -> Report {
        let inst = self.open();
        let begun = inst.backup_begin().unwrap().accept_gone(accept_gone);
        begun.run(&|_, _| {}, &AtomicBool::new(false)).unwrap()
    }

    fn repo(&self) -> Repo {
        Repo::new(self.tool.clone(), &self.folder, None)
    }
}

/// The files below a folder, by name, with their bytes. Restic takes a lock
/// file for a read and removes it again, which moves the modification time of
/// the folder `locks/` and of nothing else, so folders are left out.
fn files_as_they_are(root: &Path) -> Vec<(String, Vec<u8>)> {
    folder_snapshot(root)
        .into_iter()
        .filter(|(name, ..)| !name.ends_with('/'))
        .map(|(name, _, _, bytes)| (name, bytes))
        .collect()
}

fn instance_id(inst: &Instance) -> InstanceId {
    InstanceId::parse(&inst.status().unwrap().instance_id).unwrap()
}

#[test]
fn a_push_after_a_purge_is_complete_and_looking_for_it_writes_nothing_to_the_folder() {
    let Some(w) = World::new(4, None) else { return };
    assert!(w.push().complete);
    let inst = w.open();
    let victim = w.sb.asset_ids()[0].clone();
    trash::trash(&inst, "family", std::slice::from_ref(&victim), "test").unwrap();
    assert!(trash::empty(&inst, "family", 0, "test").unwrap().is_some());
    drop(inst);
    assert_eq!(w.sb.asset_ids().len(), 3);
    let report = w.push();
    assert!(report.complete, "{report:?}");

    // Folders and their modification times too: a lock taken and removed again moves `locks/`.
    let before = folder_snapshot(&w.folder);
    let newest = w.open().backup_target().unwrap().unwrap().newest().unwrap().unwrap();
    assert!(newest.complete);
    assert_eq!(folder_snapshot(&w.folder), before, "looking for the newest backup wrote");
}

#[test]
fn a_sidecar_removed_outside_is_named_until_the_photo_is_back_or_it_is_accepted() {
    let Some(w) = World::new(4, None) else { return };
    assert!(w.push().complete);
    let path = w.sb.sidecar_files().remove(0);
    let name = path
        .strip_prefix(w.sb.data().join("meta"))
        .unwrap()
        .to_string_lossy()
        .replace('\\', "/");
    let sidecar = fs::read(&path).unwrap();
    fs::remove_file(&path).unwrap();

    let named = |report: &Report| {
        report
            .problems
            .iter()
            .any(|p| p.wrong == "missing" && p.asset_id.is_none() && p.file == name)
    };
    let second = w.push();
    assert!(!second.complete && named(&second), "{second:?}");
    let third = w.push();
    assert!(!third.complete && named(&third), "{third:?}");

    // Accepting leaves the check out for that one backup, and it is a complete one.
    let accepted = w.push_with(true);
    assert!(accepted.complete, "{accepted:?}");
    // The next backup sees the sidecar missing in the last complete one no more.
    assert!(w.push().complete);

    // Put back (the same bytes: the same asset), the next backup is whole.
    fs::write(&path, sidecar).unwrap();
    assert!(w.push().complete);
}

#[test]
fn a_photo_imported_again_after_its_sidecar_was_lost_makes_the_push_complete() {
    let Some(w) = World::new(4, None) else { return };
    assert!(w.push().complete);
    let name = w.sb.sidecars()[0].clone();
    fs::remove_file(w.sb.sidecar_files().remove(0)).unwrap();
    assert!(!w.push().complete);
    // A rebuilt index no longer knows the photo; the import brings its sidecar back.
    fs::remove_dir_all(w.sb.data().join("db")).unwrap();
    let imported = w.open().import("family", &w.sb.src()).unwrap();
    assert_eq!(imported.assets, 1, "{imported:?}");
    assert!(w.sb.sidecars().contains(&name), "{:?}", w.sb.sidecars());
    let report = w.push();
    assert!(report.complete, "{report:?}");
}

#[test]
fn only_the_recorded_repository_is_taken_without_a_backup_in_it_and_another_in_its_place_is_not_written_to() {
    let Some(w) = World::new(1, None) else { return };
    let inst = w.open();
    let canonical = inst.backup_check_folder(&w.folder).unwrap();
    let id = instance_id(&inst);
    let error = backup::prepare(w.tool_dir.as_deref(), &id, &canonical, None, false).unwrap_err();
    assert!(
        matches!(error, Error::Rejected(_)),
        "not known to be the recorded one: {error:?}"
    );
    let recorded = w.repo().id().unwrap();
    let known = inst.backup_recorded().unwrap().unwrap();
    let doc = backup::prepare_known(w.tool_dir.as_deref(), &id, &canonical, Default::default(), Some(&known)).unwrap();
    assert_eq!(doc.repo_id, recorded);

    // Another repository in the same place: the one the document names is gone.
    let other = w.sb.dir.path().join("other");
    fs::create_dir(&other).unwrap();
    Repo::new(w.tool.clone(), &other, None).init().unwrap();
    fs::remove_dir_all(&w.folder).unwrap();
    fs::rename(&other, &w.folder).unwrap();
    let before = files_as_they_are(&w.folder);
    let error = inst
        .backup_begin()
        .unwrap()
        .run(&|_, _| {}, &AtomicBool::new(false))
        .unwrap_err();
    assert!(matches!(error, Error::Environment(_)), "{error:?}");
    assert_eq!(files_as_they_are(&w.folder), before, "the other repository was written to");
}

#[test]
fn the_password_stays_out_of_every_answer_and_the_document_is_private() {
    let Some(w) = World::new(2, Some(PASSWORD)) else { return };
    let inst = w.open();
    let view = inst.backup().unwrap().unwrap();
    assert!(view.password);
    drop(inst);
    let report = w.push();
    let inst = w.open();
    let status = inst.backup_status().unwrap().unwrap();
    assert!(report.complete, "{report:?}");
    let shown = format!(
        "{view:?} {} {status:?} {} {report:?} {}",
        serde_json::to_string(&view).unwrap(),
        serde_json::to_string(&status).unwrap(),
        serde_json::to_string(&report).unwrap()
    );
    assert!(!shown.contains(PASSWORD), "{shown}");
    assert!(status.problem.is_none(), "{status:?}");
    assert!(status.newest.is_some());

    // A wrong password says so without saying either.
    let canonical = inst.backup_check_folder(&w.folder).unwrap();
    let error = backup::prepare(
        w.tool_dir.as_deref(),
        &instance_id(&inst),
        &canonical,
        Some("not that password at all"),
        false,
    )
    .unwrap_err();
    assert_eq!(error.to_string(), "the backup password is wrong");
    let said = format!("{error} {error:?}");
    assert!(
        !said.contains(PASSWORD) && !said.contains("not that password at all"),
        "{said}"
    );

    // Without the password the repository is not opened.
    let error = backup::prepare(w.tool_dir.as_deref(), &instance_id(&inst), &canonical, None, false).unwrap_err();
    assert_eq!(error.to_string(), "this backup has a password, and none was given");

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(w.sb.data().join("backup.json")).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
    // The document is no part of a backup.
    let repo = Repo::new(w.tool.clone(), &w.folder, Some(PASSWORD));
    let snapshots = repo.snapshots().unwrap();
    assert!(snapshots.len() >= 2, "{snapshots:?}");
    for snapshot in snapshots {
        let files = repo.list_files(&snapshot.id, "/").unwrap();
        assert!(!files.iter().any(|f| f.ends_with("backup.json")), "{files:?}");
    }
}

// ---- the folder (no restic needed) ------------------------------------------

fn rejected(inst: &Instance, dir: &Path) -> String {
    match inst.backup_check_folder(dir) {
        Err(Error::Rejected(why)) => why,
        other => panic!("{}: {other:?}", dir.display()),
    }
}

#[test]
fn a_folder_inside_the_data_directory_or_around_it_or_itself_is_refused() {
    let sb = Sandbox::new();
    let inst = sb.open();
    fs::create_dir(sb.data().join("inside")).unwrap();
    assert!(rejected(&inst, &sb.data()).contains("data directory"));
    assert!(rejected(&inst, &sb.data().join("inside")).contains("data directory"));
    assert!(rejected(&inst, sb.dir.path()).contains("data directory"));
    assert!(rejected(&inst, &sb.data().join("meta")).contains("data directory"));
}

#[test]
fn a_folder_that_is_not_there_or_not_a_folder_is_refused_and_not_made() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let missing = sb.dir.path().join("nowhere");
    assert!(rejected(&inst, &missing).contains("not a folder"));
    assert!(!missing.exists());
    let file = sb.dir.path().join("file");
    fs::write(&file, b"x").unwrap();
    assert!(rejected(&inst, &file).contains("not a folder"));
}

#[test]
fn a_folder_with_something_else_in_it_is_refused_and_one_with_only_system_litter_is_taken() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let busy = sb.dir.path().join("busy");
    fs::create_dir(&busy).unwrap();
    fs::write(busy.join("holiday.jpg"), b"x").unwrap();
    assert!(rejected(&inst, &busy).contains("not empty"));

    let tidy = sb.dir.path().join("tidy");
    fs::create_dir(&tidy).unwrap();
    fs::write(tidy.join(".DS_Store"), b"x").unwrap();
    fs::create_dir(tidy.join("lost+found")).unwrap();
    assert_eq!(inst.backup_check_folder(&tidy).unwrap(), fs::canonicalize(&tidy).unwrap());
}

#[test]
fn a_folder_that_overlaps_an_external_library_or_a_watched_folder_is_refused() {
    let sb = Sandbox::with_external();
    let inst = sb.open();
    fs::create_dir(sb.external().join("inside")).unwrap();
    assert!(rejected(&inst, &sb.external()).contains("external library"));
    assert!(rejected(&inst, &sb.external().join("inside")).contains("external library"));

    let watched = sb.dir.path().join("phone");
    fs::create_dir_all(watched.join("sub")).unwrap();
    inst.watch_add(
        &Named::look(&watched),
        "family",
        false,
        &Resolved::external_roots(inst.libraries()),
    )
    .unwrap();
    assert!(rejected(&inst, &watched).contains("watched folder"));
    assert!(rejected(&inst, &watched.join("sub")).contains("watched folder"));
}

#[test]
fn a_folder_around_the_cache_or_inside_it_is_refused() {
    let sb = Sandbox::new();
    let cache = sb.dir.path().join("elsewhere").join("cache");
    fs::create_dir_all(&cache).unwrap();
    let mut env = env(500);
    env.storage.cache_root = Some(cache.clone());
    let inst = Instance::open(&sb.data(), env).unwrap();
    assert!(rejected(&inst, &cache).contains("cache"));
    assert!(rejected(&inst, cache.parent().unwrap()).contains("cache"));
    let inside = fs::read_dir(&cache).unwrap().next().unwrap().unwrap().path();
    assert!(rejected(&inst, &inside).contains("cache"));
}

#[cfg(unix)]
#[test]
fn a_symbolic_link_does_not_get_a_folder_past_the_rules() {
    let sb = Sandbox::with_external();
    let inst = sb.open();
    let links = sb.dir.path().join("links");
    fs::create_dir(&links).unwrap();
    for (name, target) in [
        ("data", sb.data()),
        ("photos", sb.external()),
        ("meta", sb.data().join("meta")),
    ] {
        let link = links.join(name);
        std::os::unix::fs::symlink(&target, &link).unwrap();
        rejected(&inst, &link);
    }
    // Through a link to a folder, the real folder is what is recorded.
    let real = sb.dir.path().join("real");
    fs::create_dir(&real).unwrap();
    let link = links.join("real");
    std::os::unix::fs::symlink(&real, &link).unwrap();
    assert_eq!(inst.backup_check_folder(&link).unwrap(), fs::canonicalize(&real).unwrap());
}

#[test]
fn the_document_is_written_read_and_removed_without_the_password_leaving() {
    let sb = Sandbox::new();
    let inst = sb.open();
    assert!(inst.backup().unwrap().is_none());
    assert!(!inst.backup_unset().unwrap());
    let doc = fotela_protocol::BackupDoc {
        v: 1,
        dir: sb.dir.path().to_str().unwrap().to_owned(),
        repo_id: "ab".repeat(32),
        external: false,
        password: Some(PASSWORD.into()),
        extra: Default::default(),
    };
    inst.backup_record(&doc).unwrap();
    let view = inst.backup().unwrap().unwrap();
    assert_eq!((view.password, view.external), (true, false));
    assert!(!format!("{view:?}").contains(PASSWORD));
    assert!(inst.backup_recorded().unwrap().is_some());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(sb.data().join("backup.json")).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
    // Not a document that says it is relative, or from another version.
    let relative = fotela_protocol::BackupDoc {
        dir: "backup".into(),
        ..doc.clone()
    };
    assert!(matches!(inst.backup_record(&relative), Err(Error::Rejected(_))));
    let newer = fotela_protocol::BackupDoc { v: 2, ..doc };
    assert!(matches!(inst.backup_record(&newer), Err(Error::Rejected(_))));
    assert!(inst.backup_unset().unwrap());
    assert!(inst.backup().unwrap().is_none());
}

#[test]
fn a_push_with_no_backup_set_up_or_no_restic_is_refused_before_anything_is_written() {
    let sb = Sandbox::new();
    let inst = sb.open();
    assert!(matches!(inst.backup_begin(), Err(Error::Rejected(_))));

    // A folder without restic in it.
    let empty = sb.dir.path().join("no-tool");
    fs::create_dir(&empty).unwrap();
    let repo = sb.dir.path().join("repo");
    fs::create_dir(&repo).unwrap();
    let error = backup::prepare(Some(&empty), &instance_id(&inst), &repo, None, false).unwrap_err();
    assert!(matches!(error, Error::Environment(_)), "{error:?}");
    assert!(error.to_string().contains("without restic"), "{error}");
    assert_eq!(fs::read_dir(&repo).unwrap().count(), 0);
}

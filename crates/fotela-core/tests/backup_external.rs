//! What a backup does with the files of external libraries: nothing unless
//! asked, and then one snapshot of its own for each, with the folder left as
//! it was. The tests that push need restic; without it they say `NOT TESTED`
//! (and fail when `FOTELA_TEST_BACKUP=works`).

use crate::common;
use common::*;
use fotela_core::backup::{self, Report};
use fotela_core::{Env, Instance, ScanOptions, StorageOptions};
use fotela_protocol::{BackupTags, InstanceId, Part, Slug};
use fotela_store::backup::{BackupTool, Repo, Snapshot};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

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

fn env_with(salt: u128, tool: &Option<PathBuf>) -> Env {
    Env {
        storage: StorageOptions {
            backup_tool: tool.clone(),
            ..StorageOptions::default()
        },
        ..env(salt)
    }
}

/// A data directory with one own photo and an external library of three,
/// backed up into a folder of its own.
struct World {
    sb: Sandbox,
    tool: BackupTool,
    tool_dir: Option<PathBuf>,
    folder: PathBuf,
    opens: std::cell::Cell<u128>,
}

const THEIRS: [&str; 3] = ["ext-a.jpg", "trip/ext-b.jpg", "trip/ext-c.jpg"];

impl World {
    fn new(external: bool) -> Option<World> {
        let (tool, tool_dir) = restic()?;
        let sb = Sandbox::with_external();
        sb.write("own.jpg", &photo(100));
        sb.open().import("family", &sb.src()).unwrap();
        for (n, name) in THEIRS.iter().enumerate() {
            let path = sb.external().join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, photo(n as u32 + 1)).unwrap();
        }
        sb.open().scan("shared", ScanOptions::default()).unwrap();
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
        let id = InstanceId::parse(&inst.status().unwrap().instance_id).unwrap();
        let doc = backup::prepare(world.tool_dir.as_deref(), &id, &canonical, password(), external).unwrap();
        inst.backup_record(&doc).unwrap();
        Some(world)
    }

    fn open(&self) -> Instance {
        let n = self.opens.get();
        self.opens.set(n + 1);
        Instance::open(&self.sb.data(), env_with(n, &self.tool_dir)).unwrap()
    }

    fn push(&self) -> Report {
        let inst = self.open();
        inst.backup_begin().unwrap().run(&|_, _| {}, &AtomicBool::new(false)).unwrap()
    }

    fn repo(&self) -> Repo {
        Repo::new(self.tool.clone(), &self.folder, password())
    }

    fn snapshots(&self) -> Vec<(Snapshot, BackupTags)> {
        self.repo()
            .snapshots()
            .unwrap()
            .into_iter()
            .filter_map(|s| BackupTags::parse(&s.tags).map(|t| (s, t)))
            .collect()
    }

    fn external_snapshots(&self) -> Vec<Snapshot> {
        let name = self.sb.folder_of("shared").to_ascii_lowercase();
        let part = Part::External(Slug::parse(&name).unwrap());
        self.snapshots()
            .into_iter()
            .filter(|(_, t)| t.part == part)
            .map(|(s, _)| s)
            .collect()
    }

    fn photos(&self) -> Vec<(String, u64, std::time::SystemTime, Vec<u8>)> {
        folder_snapshot(&self.sb.external())
    }
}

/// The backup of an encrypted library takes photos that are not encrypted only with one.
fn password() -> Option<&'static str> {
    encrypted().then_some("of the backup")
}

fn files_in(root: &Path) -> Vec<(String, Vec<u8>)> {
    list(root)
        .into_iter()
        .map(|rel| {
            let bytes = fs::read(root.join(&rel)).unwrap();
            (rel, bytes)
        })
        .collect()
}

#[test]
fn without_the_option_no_file_of_an_external_library_is_in_any_snapshot_and_the_report_names_it() {
    let Some(w) = World::new(false) else { return };
    let before = w.photos();
    let report = w.push();
    assert!(report.complete, "{report:?}");
    assert_eq!(report.not_covered, vec!["shared".to_owned()]);
    assert!(report.external.is_empty());
    assert!(w.external_snapshots().is_empty());
    for (snapshot, _) in w.snapshots() {
        for name in w.repo().list_files(&snapshot.id, "/").unwrap() {
            assert!(!name.contains("ext-"), "{name} is in {}", snapshot.id);
        }
    }
    assert_eq!(w.photos(), before);
}

#[test]
fn with_the_option_the_snapshot_of_the_library_restores_to_the_same_files() {
    let Some(w) = World::new(true) else { return };
    let before = w.photos();
    let first = w.push();
    assert!(first.complete, "{first:?}");
    assert!(first.not_covered.is_empty(), "{first:?}");
    assert!(first.external.is_empty(), "{first:?}");
    assert!(first.bytes_added > 0);
    let snaps = w.external_snapshots();
    assert_eq!(snaps.len(), 1);

    let target = w.sb.dir.path().join("restored-external");
    w.repo().restore(&snaps[0].id, &target, &AtomicBool::new(false)).unwrap();
    let want: Vec<(String, Vec<u8>)> = THEIRS
        .iter()
        .enumerate()
        .map(|(n, name)| (name.to_string(), photo(n as u32 + 1)))
        .collect();
    assert_eq!(files_in(&target), want);

    let second = w.push();
    assert!(second.complete && second.not_covered.is_empty());
    assert_eq!(w.external_snapshots().len(), 2);
    assert_eq!(w.photos(), before);
}

#[test]
fn a_file_moved_or_edited_outside_is_reported_and_the_backup_is_still_complete() {
    let Some(w) = World::new(true) else { return };
    let ext = w.sb.external();
    fs::rename(ext.join("ext-a.jpg"), ext.join("renamed.jpg")).unwrap();
    let mut edited = photo(2);
    edited.extend_from_slice(b"edited");
    fs::write(ext.join("trip/ext-b.jpg"), &edited).unwrap();
    let before = w.photos();

    let report = w.push();
    assert!(report.complete, "{report:?}");
    assert!(report.problems.is_empty(), "{report:?}");
    let mut found: Vec<(&str, &str)> = report
        .external
        .iter()
        .map(|p| {
            assert_eq!(p.library.as_deref(), Some("shared"));
            (p.file.as_str(), p.wrong.as_str())
        })
        .collect();
    found.sort();
    assert_eq!(found.len(), 2, "{report:?}");
    assert!(
        found.iter().any(|(f, w)| f.ends_with("ext-a.jpg") && *w == "missing"),
        "{found:?}"
    );
    assert!(
        found.iter().any(|(f, w)| f.ends_with("ext-b.jpg") && *w == "damaged"),
        "{found:?}"
    );
    assert_eq!(w.photos(), before);
}

#[test]
fn an_external_folder_that_is_there_and_empty_is_not_covered_and_its_files_are_not_listed() {
    let Some(w) = World::new(true) else { return };
    let away = w.sb.dir.path().join("photos-away");
    fs::rename(w.sb.external(), &away).unwrap();
    fs::create_dir(w.sb.external()).unwrap();
    let report = w.push();
    assert!(report.complete, "{report:?}");
    assert_eq!(report.not_covered, vec!["shared".to_owned()]);
    assert!(report.external.is_empty(), "{report:?}");
    assert_eq!(fs::read_dir(w.sb.external()).unwrap().count(), 0);
}

#[test]
fn an_external_library_that_is_offline_is_not_covered_and_the_rest_is_backed_up() {
    let Some(w) = World::new(true) else { return };
    let before = w.photos();
    let away = w.sb.dir.path().join("photos-away");
    fs::rename(w.sb.external(), &away).unwrap();

    let report = w.push();
    assert!(report.complete, "{report:?}");
    assert_eq!(report.not_covered, vec!["shared".to_owned()]);
    assert!(w.external_snapshots().is_empty());
    let kinds: Vec<Part> = w.snapshots().into_iter().map(|(_, t)| t.part).collect();
    assert!(kinds.contains(&Part::Files) && kinds.contains(&Part::Cut), "{kinds:?}");

    fs::rename(&away, w.sb.external()).unwrap();
    assert_eq!(w.photos(), before);
    let again = w.push();
    assert!(again.not_covered.is_empty(), "{again:?}");
    assert_eq!(w.external_snapshots().len(), 1);
}

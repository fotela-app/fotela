//! An external library before anything is scanned: it can be created, it
//! is still there after a restart, and nothing that writes originals will
//! touch it.

use crate::common;
use common::*;
use fotela_core::watch::config::Named;
use fotela_core::{Error, ExternalFolder, Instance, Resolved, Viewer};
use fotela_protocol::LibraryDoc;
use std::fs;
use std::path::Path;

/// Every entry below `dir`, dot-files included, with its size and
/// modification time: what "the folder is unchanged" is judged by.
fn entries(dir: &Path) -> Vec<(String, u64, std::time::SystemTime)> {
    fn walk(dir: &Path, root: &Path, out: &mut Vec<(String, u64, std::time::SystemTime)>) {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let meta = fs::symlink_metadata(&path).unwrap();
            let rel = path.strip_prefix(root).unwrap().to_string_lossy().into_owned();
            out.push((rel, if meta.is_dir() { 0 } else { meta.len() }, meta.modified().unwrap()));
            if meta.is_dir() {
                walk(&path, root, out);
            }
        }
    }
    let mut out = Vec::new();
    walk(dir, dir, &mut out);
    out.sort();
    out
}

fn photos(sb: &Sandbox) {
    fs::create_dir_all(sb.external().join("2019/trip")).unwrap();
    fs::write(sb.external().join("a.jpg"), photo(1)).unwrap();
    fs::write(sb.external().join("2019/trip/b.jpg"), photo(2)).unwrap();
}

/// The folder looked at, and the watched folders resolved, as `fotela
/// library create --external` does; then the library created on it.
fn create(inst: &mut Instance, slug: &str, dir: &Path) -> fotela_core::Result<LibraryDoc> {
    let watched = inst.watch_folders()?;
    let watched = Resolved::of(watched.iter().map(|f| f.dir.as_str()));
    inst.create_external_library(slug, None, &ExternalFolder::check(dir)?, &watched)
}

fn rejected(result: fotela_core::Result<impl std::fmt::Debug>) -> String {
    match result {
        Err(Error::Rejected(why)) => why,
        other => panic!("expected a refusal, got {other:?}"),
    }
}

#[test]
fn creating_an_external_library_changes_nothing_in_the_folder() {
    let sb = Sandbox::new();
    photos(&sb);
    let before = entries(&sb.external());
    let doc = sb
        .open()
        .create_external_library(
            "shared",
            Some("Shared"),
            &ExternalFolder::check(&sb.external()).unwrap(),
            &Resolved::default(),
        )
        .unwrap();
    assert_eq!(entries(&sb.external()), before);
    let root = fs::canonicalize(sb.external()).unwrap();
    assert_eq!(doc.external_root.as_deref(), root.to_str(), "the absolute path is recorded");
    let named = sb.folder_of("shared");
    assert!(sb.data().join("meta").join(&named).join("library.json").is_file());
    assert!(!sb.data().join("originals").join(&named).exists(), "no originals of its own");
}

#[test]
fn an_external_library_is_still_there_after_reopening() {
    let sb = Sandbox::with_external();
    let inst = sb.open();
    assert_eq!(inst.recovery_notes(), [] as [String; 0], "nothing to repair");
    let lib = inst.library("shared").unwrap();
    assert!(lib.external_root.is_some());
    assert!(inst.library("family").unwrap().external_root.is_none());
    let status = inst.status().unwrap();
    let shared = status.libraries.iter().find(|l| l.slug == "shared").unwrap();
    assert_eq!(shared.assets, 0);
}

#[test]
fn a_folder_inside_the_data_directory_is_refused() {
    let sb = Sandbox::new();
    let mut inst = sb.open();
    let inside = sb.data().join("derived");
    fs::create_dir_all(&inside).unwrap();
    let why = rejected(create(&mut inst, "shared", &inside));
    assert!(why.contains("must not contain one another"), "{why}");
    // The folder that holds the data directory is no better.
    let why = rejected(create(&mut inst, "shared", sb.dir.path()));
    assert!(why.contains("must not contain one another"), "{why}");
    let why = rejected(create(&mut inst, "shared", &sb.dir.path().join("nowhere")));
    assert!(why.contains("is not a folder"), "{why}");
    let file = sb.write("a.jpg", &photo(1));
    let why = rejected(create(&mut inst, "shared", &file));
    assert!(why.contains("is not a folder"), "{why}");
    assert!(inst.library("shared").is_err(), "nothing was created");
    assert!(!sb.data().join("meta/shared").exists());
}

#[test]
fn two_external_libraries_cannot_overlap() {
    let sb = Sandbox::with_external();
    photos(&sb);
    let mut inst = sb.open();
    for dir in [sb.external(), sb.external().join("2019"), sb.dir.path().to_owned()] {
        let result = create(&mut inst, "second", &dir);
        let why = rejected(result);
        assert!(
            why.contains("overlaps the folder of library shared") || why.contains("must not contain one another"),
            "{why}"
        );
    }
    let why = rejected(create(&mut inst, "second", &sb.external().join("2019")));
    assert!(why.contains("overlaps the folder of library shared"), "{why}");
    let apart = sb.dir.path().join("other-photos");
    fs::create_dir_all(&apart).unwrap();
    create(&mut inst, "second", &apart).unwrap();
}

#[test]
fn a_folder_that_overlaps_a_watched_folder_is_refused() {
    let sb = Sandbox::new();
    photos(&sb);
    let mut inst = sb.open();
    let watched = sb.external().join("2019");
    let roots = Resolved::external_roots(inst.libraries());
    let recorded = inst.watch_add(&Named::look(&watched), "family", true, &roots).unwrap().dir;
    for dir in [sb.external(), watched.clone(), watched.join("trip")] {
        let why = rejected(create(&mut inst, "shared", &dir));
        let dir = fs::canonicalize(&dir).unwrap();
        assert_eq!(why, format!("{} overlaps the watched folder {recorded}", dir.display()));
    }
    assert_eq!(inst.libraries().len(), 1, "only family");
}

#[cfg(unix)]
#[test]
fn a_watched_folder_reached_through_a_link_made_since_is_refused_as_an_external_folder() {
    // `mnt/drop` watched, with the delete switch, while `mnt` was a folder;
    // `mnt` a link to `disk` since: the watcher takes files from `disk/drop` now.
    let sb = Sandbox::new();
    let base = fs::canonicalize(sb.dir.path()).unwrap();
    let (mnt, disk) = (base.join("mnt"), base.join("disk"));
    fs::create_dir_all(mnt.join("drop")).unwrap();
    fs::create_dir_all(disk.join("drop")).unwrap();
    let mut inst = sb.open();
    let roots = Resolved::external_roots(inst.libraries());
    let recorded = inst
        .watch_add(&Named::look(&mnt.join("drop")), "family", true, &roots)
        .unwrap()
        .dir;
    fs::rename(&mnt, base.join("old")).unwrap();
    std::os::unix::fs::symlink(&disk, &mnt).unwrap();
    let why = rejected(create(&mut inst, "shared", &disk));
    assert_eq!(why, format!("{} overlaps the watched folder {recorded}", disk.display()));
    assert_eq!(inst.libraries().len(), 1, "only family");
    // The control: compared as recorded alone, it would have been created.
    let folder = ExternalFolder::check(&disk).unwrap();
    inst.create_external_library("shared", None, &folder, &Resolved::default())
        .unwrap();
}

/// A watched folder, and the data directory, by their second name on macOS:
/// `/private/...` is also `/System/Volumes/Data/private/...`, a firmlink that
/// resolving links leaves as it is.
#[cfg(target_os = "macos")]
#[test]
fn a_folder_around_a_watched_folder_or_the_data_directory_by_another_name_is_refused() {
    let sb = Sandbox::new();
    photos(&sb);
    let mut inst = sb.open();
    let watched = sb.external().join("2019");
    let roots = Resolved::around(inst.libraries(), &[]);
    let recorded = inst.watch_add(&Named::look(&watched), "family", true, &roots).unwrap().dir;
    let other = |path: &Path| {
        let canonical = fs::canonicalize(path).unwrap();
        Path::new("/System/Volumes/Data").join(canonical.strip_prefix("/").unwrap())
    };
    let around = Resolved::around(inst.libraries(), &inst.watch_folders().unwrap());
    let folder = ExternalFolder::check(&other(&sb.external())).unwrap();
    let why = rejected(inst.create_external_library("shared", None, &folder, &around));
    assert_eq!(
        why,
        format!("{} overlaps the watched folder {recorded}", folder.path().display())
    );
    let folder = ExternalFolder::check(&other(&sb.data().join("originals"))).unwrap();
    let why = rejected(inst.create_external_library("shared", None, &folder, &around));
    assert_eq!(why, "the external folder and the data directory must not contain one another");
    assert_eq!(inst.libraries().len(), 1, "only family");
}

#[test]
fn import_into_an_external_library_is_refused_and_copies_nothing() {
    let sb = Sandbox::with_external();
    photos(&sb);
    sb.write("new.jpg", &photo(9));
    let before = entries(&sb.external());
    let data_before = list(&sb.data());
    let why = rejected(sb.open().import("shared", &sb.src()));
    assert!(why.contains("is an external library"), "{why}");
    assert!(why.contains("fotela scan --library shared"), "{why}");
    assert_eq!(entries(&sb.external()), before);
    assert_eq!(list(&sb.data()), data_before, "nothing was staged or stored");
}

#[test]
fn adopting_orphans_leaves_an_external_library_alone() {
    let sb = Sandbox::with_external();
    photos(&sb);
    let before = entries(&sb.external());
    let inst = sb.open();
    // Its files have no sidecars yet, and still they are not orphans.
    let report = inst.adopt_orphans(None).unwrap();
    assert_eq!((report.adopted.len(), report.left.len()), (0, 0), "{report:?}");
    let why = rejected(inst.adopt_orphans(Some("shared")));
    assert!(why.contains("fotela scan --library shared"), "{why}");
    assert_eq!(entries(&sb.external()), before);
    assert_eq!(inst.status().unwrap().libraries.iter().map(|l| l.assets).sum::<u64>(), 0);
}

#[test]
fn opening_does_not_need_the_folder_to_be_there() {
    let sb = Sandbox::with_external();
    fs::remove_dir(sb.external()).unwrap();
    let inst = sb.open();
    assert!(inst.library("shared").is_ok());
    drop(inst);
    drop(Instance::open_read_only(&sb.data(), env(700)).unwrap());
    let viewer = Viewer::open(&sb.data(), env(701)).unwrap();
    let libraries = viewer.libraries().unwrap();
    assert!(libraries.iter().any(|l| l.slug == "shared"), "{libraries:?}");
    assert!(!sb.external().exists(), "and it is not created");
}

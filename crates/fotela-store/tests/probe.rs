//! The open-time probe, and the cache folder that keeps `derived/` off the data root.

use fotela_protocol::{ContentHash, LibraryDoc, LibraryId, Slug, Timestamp};
use fotela_store::{DerivedStore, Durability, FsChecks, PROBE_PREFIX, PlainStore, ProbeOps, RealOps, Stores, probe_dir};
use std::collections::BTreeMap;
use std::fs;
use std::io::{Error, ErrorKind};
use std::path::Path;

fn doc(id: u128, slug: &str, external: Option<&Path>) -> LibraryDoc {
    LibraryDoc {
        v: 1,
        library_id: LibraryId::from_u128(id),
        slug: Slug::parse(slug).unwrap(),
        name: slug.into(),
        created_at: Timestamp::from_unix_seconds(0),
        external_root: external.map(|p| p.to_str().unwrap().to_owned()),
    }
}

fn write(root: &Path, rel: &str, data: &[u8]) {
    let path = root.join(rel);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, data).unwrap();
}

type Snapshot = BTreeMap<String, (bool, u64, Option<std::time::SystemTime>, Vec<u8>)>;

fn snapshot(root: &Path) -> Snapshot {
    let mut out = BTreeMap::new();
    for e in walkdir::WalkDir::new(root).min_depth(1) {
        let e = e.unwrap();
        let m = e.path().symlink_metadata().unwrap();
        let bytes = if m.is_file() {
            fs::read(e.path()).unwrap()
        } else {
            Vec::new()
        };
        out.insert(
            e.path().strip_prefix(root).unwrap().to_string_lossy().into_owned(),
            (m.is_dir(), m.len(), m.modified().ok(), bytes),
        );
    }
    out
}

/// Real operations, except for the ones a test makes fail.
#[derive(Default)]
struct Failing {
    rename: Option<ErrorKind>,
    sync_dir: Option<ErrorKind>,
}

impl ProbeOps for Failing {
    fn create_new(&self, path: &Path, bytes: &[u8]) -> std::io::Result<()> {
        RealOps.create_new(path, bytes)
    }
    fn sync_file(&self, path: &Path) -> std::io::Result<()> {
        RealOps.sync_file(path)
    }
    fn rename(&self, from: &Path, to: &Path) -> std::io::Result<()> {
        match self.rename {
            Some(kind) => Err(Error::new(kind, "refused")),
            None => RealOps.rename(from, to),
        }
    }
    fn sync_dir(&self, dir: &Path) -> std::io::Result<()> {
        match self.sync_dir {
            Some(kind) => Err(Error::new(kind, "refused")),
            None => RealOps.sync_dir(dir),
        }
    }
}

fn no_probe_files(dir: &Path) -> bool {
    fs::read_dir(dir)
        .unwrap()
        .all(|e| !e.unwrap().file_name().to_str().unwrap().starts_with(PROBE_PREFIX))
}

#[test]
fn the_probe_leaves_no_files_behind() {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), "other.txt", b"keep me");
    let before = snapshot(dir.path());
    let warnings = probe_dir(dir.path(), FsChecks::Strict, &RealOps).unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(snapshot(dir.path()), before);
}

#[test]
fn a_leftover_probe_file_is_removed_by_the_next_probe() {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), &format!("{PROBE_PREFIX}crashed"), b"a");
    write(dir.path(), "other.txt", b"keep me");
    probe_dir(dir.path(), FsChecks::Warn, &RealOps).unwrap();
    assert!(no_probe_files(dir.path()));
    assert!(dir.path().join("other.txt").is_file());
}

#[test]
fn the_probe_names_a_failed_rename() {
    let dir = tempfile::tempdir().unwrap();
    let ops = Failing {
        rename: Some(ErrorKind::Other),
        ..Default::default()
    };
    let text = probe_dir(dir.path(), FsChecks::Warn, &ops).unwrap_err().to_string();
    assert!(text.contains("rename over an existing file"), "{text}");
    assert!(text.contains(&dir.path().display().to_string()), "{text}");
    assert!(no_probe_files(dir.path()));
}

#[test]
fn an_unsupported_directory_fsync_warns_by_default() {
    let dir = tempfile::tempdir().unwrap();
    let ops = Failing {
        sync_dir: Some(ErrorKind::Unsupported),
        ..Default::default()
    };
    let warnings = probe_dir(dir.path(), FsChecks::Warn, &ops).unwrap();
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(warnings[0].contains("flushing a directory"), "{}", warnings[0]);
    assert!(warnings[0].contains(&dir.path().display().to_string()), "{}", warnings[0]);
    assert!(no_probe_files(dir.path()));
}

#[test]
fn an_unsupported_directory_fsync_is_fatal_in_strict_mode() {
    let dir = tempfile::tempdir().unwrap();
    let ops = Failing {
        sync_dir: Some(ErrorKind::Unsupported),
        ..Default::default()
    };
    let text = probe_dir(dir.path(), FsChecks::Strict, &ops).unwrap_err().to_string();
    assert!(text.contains("flush a directory"), "{text}");
    assert!(text.contains(&dir.path().display().to_string()), "{text}");
    assert!(no_probe_files(dir.path()));
}

#[test]
fn a_failed_rename_is_fatal_in_warn_mode() {
    let dir = tempfile::tempdir().unwrap();
    let ops = Failing {
        rename: Some(ErrorKind::Unsupported),
        ..Default::default()
    };
    assert!(probe_dir(dir.path(), FsChecks::Warn, &ops).is_err());
    assert!(no_probe_files(dir.path()));
}

#[test]
fn a_directory_fsync_that_fails_otherwise_is_fatal_in_warn_mode() {
    let dir = tempfile::tempdir().unwrap();
    let ops = Failing {
        sync_dir: Some(ErrorKind::Other),
        ..Default::default()
    };
    let text = probe_dir(dir.path(), FsChecks::Warn, &ops).unwrap_err().to_string();
    assert!(text.contains("flush a directory"), "{text}");
    assert!(no_probe_files(dir.path()));
}

#[test]
fn the_probe_never_touches_an_external_library() {
    let data = tempfile::tempdir().unwrap();
    let folder = tempfile::tempdir().unwrap();
    write(folder.path(), "a.jpg", b"picture");
    let before = snapshot(folder.path());
    let mut stores = Stores::open_with(data.path(), Durability::Skip).unwrap();
    stores.create_library(&doc(1, "family", None)).unwrap();
    stores.create_library(&doc(2, "trips", Some(folder.path()))).unwrap();

    let warnings = stores.probe(FsChecks::Strict, &RealOps).unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(snapshot(folder.path()), before);

    let dirs = PlainStore::open_with(data.path(), Durability::Skip)
        .unwrap()
        .probe_dirs()
        .unwrap();
    assert!(dirs.contains(&data.path().join("originals/family/.staging")), "{dirs:?}");
    assert!(dirs.iter().all(|d| !d.starts_with(folder.path())), "{dirs:?}");
    assert!(!dirs.contains(&data.path().join("originals/trips/.staging")), "{dirs:?}");
}

#[test]
fn a_leftover_file_in_meta_does_not_stop_an_open() {
    let data = tempfile::tempdir().unwrap();
    {
        let mut stores = Stores::open_with(data.path(), Durability::Skip).unwrap();
        stores.create_library(&doc(1, "family", None)).unwrap();
    }
    write(data.path(), "meta/.fotela-probe-x", b"a");
    write(data.path(), "meta/stray.txt", b"stray");
    let stores = Stores::open_with(data.path(), Durability::Skip).unwrap();
    assert_eq!(stores.libraries().unwrap().len(), 1);
}

#[test]
fn derived_files_go_under_the_cache_folder() {
    let data = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let mut stores = Stores::open_in(data.path(), cache.path(), Durability::Skip).unwrap();
    let d = doc(1, "family", None);
    stores.create_library(&d).unwrap();
    let hash = ContentHash::from_bytes(blake3::hash(b"x").as_bytes());
    stores.put_derived(&d.library_id, "thumb", &hash, b"bytes").unwrap();
    assert_eq!(
        stores.get_derived(&d.library_id, "thumb", &hash).unwrap().as_deref(),
        Some(&b"bytes"[..])
    );
    let file = cache
        .path()
        .join("derived/family/thumb")
        .join(&hash.as_str()[..2])
        .join(hash.as_str());
    assert!(file.is_file());
    let in_root = data.path().join("derived");
    assert!(!in_root.exists() || fs::read_dir(&in_root).unwrap().next().is_none());
}

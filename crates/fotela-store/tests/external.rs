//! The external store: a folder that belongs to the user is read, never written.

use fotela_protocol::{LibraryId, Locator};
use fotela_store::{BlobStore, ExternalStore, StoreError};
use std::collections::BTreeMap;
use std::fs;
use std::io::Read;
use std::path::Path;

fn lib() -> LibraryId {
    LibraryId::from_u128(7)
}

fn write(root: &Path, rel: &str, data: &[u8]) {
    let path = root.join(rel);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, data).unwrap();
}

/// Every path under `root` with its kind, length, modification time and bytes.
fn snapshot(root: &Path) -> BTreeMap<String, (bool, u64, Option<std::time::SystemTime>, Vec<u8>)> {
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

#[test]
fn an_external_store_passes_the_read_only_conformance_suite() {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), "a.jpg", b"first picture");
    write(dir.path(), "trip/b.jpg", b"second picture, a bit longer");
    write(dir.path(), "trip/day 2/c.mov", b"a clip");
    let store = ExternalStore::new(lib(), dir.path());
    fotela_store::conformance::read_only(
        &store,
        &lib(),
        &[b"first picture", b"second picture, a bit longer", b"a clip"],
    );
}

#[test]
fn nothing_under_the_folder_changes_whatever_is_called() {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), "a.jpg", b"one");
    write(dir.path(), "x/y/b.jpg", b"two");
    write(dir.path(), ".hidden/c.jpg", b"three");
    write(dir.path(), "x/.DS_Store", b"finder");
    let before = snapshot(dir.path());

    let store = ExternalStore::new(lib(), dir.path());
    let l = lib();
    let loc = Locator::from_raw("x:1:a.jpg");
    let ghost = Locator::from_raw("x:1:ghost.jpg");
    let _ = store.entries().map(|e| e.count());
    let _ = store.list(&l).map(|e| e.count());
    let _ = store.open(&l, &loc);
    let _ = store.open(&l, &ghost);
    let _ = store.stat(&l, &loc);
    let _ = store.stat(&l, &ghost);
    let _ = store.delete(&l, &loc);
    let _ = store.delete(&l, &ghost);
    // `Staged` cannot be built outside the crate and `stage` is refused, so the
    // methods that take one have nothing to be called with.
    assert!(store.stage(&l, &mut &b"new"[..]).is_err());
    let _ = store.sync_dirs(&l);
    let _ = store.clear_staging(&l);
    let _ = store.capabilities(&l);
    let _ = store.online();

    assert_eq!(snapshot(dir.path()), before);
}

#[test]
fn dot_files_dot_folders_and_symbolic_links_are_not_listed() {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), "a.jpg", b"one");
    write(dir.path(), ".DS_Store", b"finder");
    write(dir.path(), ".thumbs/t.jpg", b"cache");
    write(dir.path(), "x/.hidden.jpg", b"hidden");
    write(dir.path(), "x/b.jpg", b"two");
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(dir.path().join("a.jpg"), dir.path().join("link.jpg")).unwrap();
        std::os::unix::fs::symlink(dir.path().join("x"), dir.path().join("linkdir")).unwrap();
    }
    let store = ExternalStore::new(lib(), dir.path());
    let listed: Vec<String> = store.list(&lib()).unwrap().map(|l| l.unwrap().as_str().to_owned()).collect();
    assert_eq!(listed, vec!["x:1:a.jpg", "x:1:x/b.jpg"]);
}

#[test]
fn a_locator_cannot_reach_outside_the_folder() {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), "a.jpg", b"one");
    let store = ExternalStore::new(lib(), dir.path());
    for bad in [
        "x:1:../a.jpg",
        "x:1:/etc/passwd",
        "x:1:a/.hidden/b.jpg",
        "p:2019/06/a.jpg",
        "x:2:a.jpg",
    ] {
        let loc = Locator::from_raw(bad);
        assert!(matches!(store.stat(&lib(), &loc), Err(StoreError::BadKey(_))), "{bad}");
        assert!(store.open(&lib(), &loc).is_err(), "{bad}");
    }
}

#[test]
fn a_missing_folder_is_offline_and_every_blob_is_absent() {
    let dir = tempfile::tempdir().unwrap();
    let store = ExternalStore::new(lib(), dir.path().join("unmounted"));
    assert!(!store.online());
    assert_eq!(store.stat(&lib(), &Locator::from_raw("x:1:a.jpg")).unwrap(), None);
    assert!(matches!(store.entries(), Err(StoreError::Io { .. })));
    assert!(!dir.path().join("unmounted").exists(), "nothing is created");
}

#[test]
fn entries_carry_the_name_the_length_and_the_modification_time() {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), "trip/b.jpg", b"twelve bytes");
    let store = ExternalStore::new(lib(), dir.path());
    assert!(store.online());
    let entries: Vec<_> = store.entries().unwrap().map(|e| e.unwrap()).collect();
    assert_eq!(entries.len(), 1);
    let e = &entries[0];
    assert_eq!(e.locator.as_str(), "x:1:trip/b.jpg");
    assert_eq!(e.name, "b.jpg");
    assert_eq!(e.len, 12);
    let expected = fs::metadata(dir.path().join("trip/b.jpg"))
        .unwrap()
        .modified()
        .unwrap()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos() as i64;
    assert_eq!(e.modified_ns, Some(expected));

    let mut back = Vec::new();
    store.open(&lib(), &e.locator).unwrap().read_to_end(&mut back).unwrap();
    assert_eq!(back, b"twelve bytes");
}

#[test]
fn another_library_is_unknown() {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), "a.jpg", b"one");
    let store = ExternalStore::new(lib(), dir.path());
    let other = LibraryId::from_u128(8);
    let loc = Locator::from_raw("x:1:a.jpg");
    assert!(matches!(store.stat(&other, &loc), Err(StoreError::UnknownLibrary(_))));
    assert!(matches!(store.open(&other, &loc), Err(StoreError::UnknownLibrary(_))));
    assert!(matches!(store.list(&other), Err(StoreError::UnknownLibrary(_))));
}

/// These are ordinary names on the file systems that allow them, and a
/// file that is listed must be one that can be opened.
#[cfg(unix)]
#[test]
fn a_file_whose_name_has_a_colon_or_a_backslash_is_listed_and_opens() {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), "2019/12:30 at the beach.jpg", b"colon");
    write(dir.path(), "2019/a\\b.jpg", b"backslash");
    let store = ExternalStore::new(lib(), dir.path());
    let entries: Vec<_> = store.entries().unwrap().map(|e| e.unwrap()).collect();
    assert_eq!(entries.len(), 2);
    for entry in entries {
        let mut back = Vec::new();
        store.open(&lib(), &entry.locator).unwrap().read_to_end(&mut back).unwrap();
        assert_eq!(store.stat(&lib(), &entry.locator).unwrap().unwrap().len, back.len() as u64);
        assert_eq!(back.len() as u64, entry.len);
    }
}

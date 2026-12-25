//! Black-box tests every `BlobStore` + `MetaStore` implementation must pass
//! (design doc §12). The plaintext store runs them in P0; the encrypted store
//! runs the very same functions in P5.
//!
//! Nothing here looks at paths or at the inside of a locator.

use crate::{BlobStore, DerivedStore, DocScope, MetaStore, NameHint};
use fotela_protocol::{AssetId, LibraryId, LocalDateTime};
use std::io::Read;

pub trait Store: BlobStore + MetaStore {}
impl<T: BlobStore + MetaStore> Store for T {}

fn hint(captured: Option<&str>, ext: &'static str) -> NameHint {
    NameHint {
        captured: captured.map(|s| LocalDateTime::parse(s).unwrap()),
        ext,
        stem_of: None,
        purged: 0,
    }
}

fn read_all(store: &dyn Store, lib: &LibraryId, loc: &fotela_protocol::Locator) -> Vec<u8> {
    let mut out = Vec::new();
    store.open(lib, loc).unwrap().read_to_end(&mut out).unwrap();
    out
}

fn put(store: &dyn Store, lib: &LibraryId, data: &[u8], name: &NameHint) -> crate::Committed {
    let staged = store.stage(lib, &mut &data[..]).unwrap();
    store.sync_staged(&[&staged]).unwrap();
    let c = store.commit(lib, staged, name).unwrap();
    store.sync_dirs(lib).unwrap();
    c
}

/// Run the whole suite. `lib` must be a fresh, empty library of `store`.
pub fn run_all(store: &dyn Store, lib: &LibraryId) {
    blob_round_trip(store, lib);
    commit_is_deterministic_and_never_overwrites(store, lib);
    paired_blob_and_delete(store, lib);
    restore_heals(store, lib);
    staging_is_cleaned(store, lib);
    sidecars(store, lib);
    journal(store, lib);
    docs(store, lib);
}

fn blob_round_trip(store: &dyn Store, lib: &LibraryId) {
    assert!(store.capabilities(lib).writable);
    let data: Vec<u8> = (0..300_000u32).flat_map(|i| i.to_le_bytes()).collect();
    let staged = store.stage(lib, &mut &data[..]).unwrap();
    assert_eq!(staged.len(), data.len() as u64);
    assert_eq!(staged.content_hash().as_str(), blake3::hash(&data).to_hex().as_str());

    let mut back = Vec::new();
    store.open_staged(&staged).unwrap().read_to_end(&mut back).unwrap();
    assert_eq!(back, data, "staged data reads back as plaintext");

    store.sync_staged(&[&staged]).unwrap();
    let c = store.commit(lib, staged, &hint(Some("2019-06-12T08:31:00"), "jpg")).unwrap();
    assert!(!c.already_present);
    assert_eq!(store.stat(lib, &c.locator).unwrap().unwrap().len, data.len() as u64);
    assert_eq!(read_all(store, lib, &c.locator), data);

    use std::io::{Seek, SeekFrom};
    let mut r = store.open(lib, &c.locator).unwrap();
    r.seek(SeekFrom::Start(1_000_001)).unwrap();
    let mut four = [0u8; 4];
    r.read_exact(&mut four).unwrap();
    assert_eq!(four, data[1_000_001..1_000_005], "range read");

    let listed: Vec<_> = store.list(lib).unwrap().map(|l| l.unwrap()).collect();
    assert!(listed.contains(&c.locator));
}

fn commit_is_deterministic_and_never_overwrites(store: &dyn Store, lib: &LibraryId) {
    let name = hint(Some("2020-01-02T03:04:05"), "png");
    let first = put(store, lib, b"same bytes", &name);
    assert!(!first.already_present);

    // Same content again: same locator, nothing new written.
    let again = put(store, lib, b"same bytes", &name);
    assert!(again.already_present);
    assert_eq!(again.locator, first.locator);

    // No capture time: still deterministic.
    let undated = put(store, lib, b"no clock", &hint(None, "png"));
    let undated2 = put(store, lib, b"no clock", &hint(None, "png"));
    assert_eq!(undated.locator, undated2.locator);
    assert!(undated2.already_present);

    // Different content never lands on an existing locator.
    let other = put(store, lib, b"other bytes", &name);
    assert_ne!(other.locator, first.locator);
    assert_eq!(read_all(store, lib, &first.locator), b"same bytes");
    assert_eq!(read_all(store, lib, &other.locator), b"other bytes");

    let before = store.list(lib).unwrap().count();
    let _ = put(store, lib, b"other bytes", &name);
    assert_eq!(store.list(lib).unwrap().count(), before);
}

fn paired_blob_and_delete(store: &dyn Store, lib: &LibraryId) {
    let primary = put(store, lib, b"still image", &hint(Some("2021-05-06T07:08:09"), "heic"));
    let paired = NameHint {
        captured: None,
        ext: "mov",
        stem_of: Some(primary.locator.clone()),
        purged: 0,
    };
    let video = put(store, lib, b"moving image", &paired);
    assert_ne!(video.locator, primary.locator);
    assert_eq!(read_all(store, lib, &video.locator), b"moving image");

    // A different video claiming the same stem gets its own locator.
    let clash = put(store, lib, b"another video", &paired);
    assert!(!clash.already_present);
    assert_ne!(clash.locator, video.locator);
    assert_eq!(read_all(store, lib, &video.locator), b"moving image");

    store.delete(lib, &clash.locator).unwrap();
    assert_eq!(store.stat(lib, &clash.locator).unwrap(), None);
    store.delete(lib, &clash.locator).unwrap(); // idempotent
    store.sync_dirs(lib).unwrap();
    assert!(store.open(lib, &clash.locator).is_err());
}

fn restore_heals(store: &dyn Store, lib: &LibraryId) {
    let c = put(store, lib, b"precious", &hint(Some("2022-02-02T02:02:02"), "jpg"));
    store.delete(lib, &c.locator).unwrap();
    let staged = store.stage(lib, &mut &b"precious"[..]).unwrap();
    store.sync_staged(&[&staged]).unwrap();
    store.restore(lib, staged, &c.locator).unwrap();
    store.sync_dirs(lib).unwrap();
    assert_eq!(read_all(store, lib, &c.locator), b"precious");
}

fn staging_is_cleaned(store: &dyn Store, lib: &LibraryId) {
    let before: Vec<_> = store.list(lib).unwrap().map(|l| l.unwrap()).collect();
    let a = store.stage(lib, &mut &b"dropped"[..]).unwrap();
    let b = store.stage(lib, &mut &b"discarded"[..]).unwrap();
    let leaked = store.stage(lib, &mut &b"leaked by a crash"[..]).unwrap();
    drop(a);
    store.discard(b).unwrap();
    std::mem::forget(leaked);
    store.clear_staging(lib).unwrap();
    let after: Vec<_> = store.list(lib).unwrap().map(|l| l.unwrap()).collect();
    assert_eq!(before, after, "staged data never shows up as a blob");
}

fn sidecars(store: &dyn Store, lib: &LibraryId) {
    let asset = AssetId::from_u128(1);
    let jpg = put(store, lib, b"one", &hint(Some("2023-03-03T03:03:03"), "jpg"));
    let other = put(store, lib, b"two", &hint(Some("2023-03-03T03:03:04"), "jpg"));
    let k1 = store.sidecar_key(&jpg.locator, &asset);
    let k2 = store.sidecar_key(&other.locator, &AssetId::from_u128(2));
    assert_eq!(k1, store.sidecar_key(&jpg.locator, &asset), "keys are stable");
    assert_ne!(k1, k2);

    assert_eq!(store.get_sidecar(lib, &k1).unwrap(), None);
    store.put_sidecar(lib, &k1, b"{\"a\":1}\n").unwrap();
    store.put_sidecar(lib, &k2, b"{\"b\":2}\n").unwrap();
    store.put_sidecar(lib, &k1, b"{\"a\":3}\n").unwrap();
    assert_eq!(store.get_sidecar(lib, &k1).unwrap().unwrap(), b"{\"a\":3}\n");

    let keys: Vec<_> = store.list_sidecars(lib).unwrap().map(|k| k.unwrap()).collect();
    let mut sorted = keys.clone();
    sorted.sort();
    assert_eq!(keys, sorted, "listing is sorted");
    assert!(keys.contains(&k1) && keys.contains(&k2));

    // Sidecars are not blobs and blobs are not sidecars.
    let blobs = store.list(lib).unwrap().count();
    store.delete_sidecar(lib, &k2).unwrap();
    store.delete_sidecar(lib, &k2).unwrap();
    assert_eq!(store.get_sidecar(lib, &k2).unwrap(), None);
    assert_eq!(store.list(lib).unwrap().count(), blobs);
    assert_eq!(store.list_sidecars(lib).unwrap().count(), keys.len() - 1);
}

fn journal(store: &dyn Store, lib: &LibraryId) {
    let rec = |n: u64| format!("{{\"n\":{n}}}").into_bytes();
    let all = |from: u64| -> Vec<(u64, Vec<u8>)> {
        store
            .journal_read(lib, from)
            .unwrap()
            .map(|e| e.unwrap())
            .map(|e| (e.seq, e.bytes))
            .collect()
    };

    assert_eq!(store.journal_recover(lib).unwrap(), 0);
    assert_eq!(store.journal_info(lib).unwrap().last_seq, 0);
    assert!(all(1).is_empty());
    store.journal_seal_segment(lib).unwrap(); // nothing to seal yet

    assert_eq!(store.journal_append(lib, &[rec(1), rec(2)]).unwrap(), 2);
    assert_eq!(store.journal_append(lib, &[rec(3)]).unwrap(), 3);
    store.journal_seal_segment(lib).unwrap();
    store.journal_seal_segment(lib).unwrap(); // empty segment: no-op
    assert_eq!(store.journal_append(lib, &[rec(4), rec(5)]).unwrap(), 5);

    let info = store.journal_info(lib).unwrap();
    assert_eq!(info.last_seq, 5);
    assert_eq!(info.segments.len(), 2);
    assert_eq!(info.tail_records, 2);
    assert_eq!(info.segments[1].first_seq, 4);

    assert_eq!(all(1), (1..=5).map(|n| (n, rec(n))).collect::<Vec<_>>());
    assert_eq!(all(4), vec![(4, rec(4)), (5, rec(5))]);
    assert!(all(6).is_empty());

    assert!(store.journal_append(lib, &[b"two\nlines".to_vec()]).is_err());
    assert_eq!(
        store.journal_recover(lib).unwrap(),
        0,
        "a clean journal loses nothing in recovery"
    );
    assert_eq!(store.journal_info(lib).unwrap().last_seq, 5);
}

fn docs(store: &dyn Store, lib: &LibraryId) {
    let scope = DocScope::Library(lib.clone());
    assert_eq!(store.get_doc(&scope, ".importing").unwrap(), None);
    store.put_doc(&scope, ".importing", b"1").unwrap();
    store.put_doc(&scope, ".importing", b"2").unwrap();
    assert_eq!(store.get_doc(&scope, ".importing").unwrap().unwrap(), b"2");
    store.delete_doc(&scope, ".importing").unwrap();
    store.delete_doc(&scope, ".importing").unwrap();
    assert_eq!(store.get_doc(&scope, ".importing").unwrap(), None);

    store.put_doc(&DocScope::Instance, "config.toml", b"# hi\n").unwrap();
    assert_eq!(store.get_doc(&DocScope::Instance, "config.toml").unwrap().unwrap(), b"# hi\n");
    for bad in ["../escape", "a/../../b", "/abs", "", "a//b"] {
        assert!(store.put_doc(&scope, bad, b"x").is_err(), "{bad:?} must be refused");
        assert!(
            store.put_doc(&DocScope::System, bad, b"x").is_err(),
            "{bad:?} must be refused"
        );
    }
    // A system document is its own thing: not the instance's, not a library's.
    assert_eq!(store.get_doc(&DocScope::System, "accounts.json").unwrap(), None);
    store.put_doc(&DocScope::System, "accounts.json", b"1").unwrap();
    store.put_doc(&DocScope::System, "accounts.json", b"2").unwrap();
    assert_eq!(store.get_doc(&DocScope::System, "accounts.json").unwrap().unwrap(), b"2");
    assert_eq!(store.get_doc(&DocScope::Instance, "accounts.json").unwrap(), None);
    assert_eq!(store.get_doc(&scope, "accounts.json").unwrap(), None);
    store.delete_doc(&DocScope::System, "accounts.json").unwrap();
    store.delete_doc(&DocScope::System, "accounts.json").unwrap();
    assert_eq!(store.get_doc(&DocScope::System, "accounts.json").unwrap(), None);
    // Listing: nothing for a folder never written, sorted, readable by name.
    assert_eq!(store.list_docs(&scope, "never-written").unwrap(), Vec::<String>::new());
    store.put_doc(&scope, "listed/b.json", b"B").unwrap();
    store.put_doc(&scope, "listed/a.json", b"A").unwrap();
    store.put_doc(&scope, "listed/.writing", b"x").unwrap();
    store.put_doc(&scope, "listed/sub/c.json", b"C").unwrap();
    let listed = store.list_docs(&scope, "listed").unwrap();
    assert_eq!(listed, ["listed/a.json", "listed/b.json"]);
    assert_eq!(store.get_doc(&scope, &listed[0]).unwrap().unwrap(), b"A");
    assert_eq!(store.get_doc(&scope, &listed[1]).unwrap().unwrap(), b"B");
    for bad in ["..", "../x", "", "a//b"] {
        assert!(store.list_docs(&scope, bad).is_err(), "{bad:?} must be refused");
    }
    // A document is neither a sidecar nor a blob.
    store.put_doc(&scope, "note.json", b"{}").unwrap();
    assert!(
        store
            .list_sidecars(lib)
            .unwrap()
            .all(|k| !k.unwrap().as_str().contains("note"))
    );
}

/// What every read-only `BlobStore` must do. `contents` is the content of
/// every blob the library holds; the store may list them in any stable order.
pub fn read_only(store: &dyn BlobStore, lib: &LibraryId, contents: &[&[u8]]) {
    use std::io::{Seek, SeekFrom};

    let first: Vec<_> = store.list(lib).unwrap().map(|l| l.unwrap()).collect();
    let second: Vec<_> = store.list(lib).unwrap().map(|l| l.unwrap()).collect();
    assert_eq!(first, second, "listing is stable");
    assert_eq!(first.len(), contents.len(), "one locator per content");

    let mut unseen: Vec<&[u8]> = contents.to_vec();
    for loc in &first {
        let mut back = Vec::new();
        store.open(lib, loc).unwrap().read_to_end(&mut back).unwrap();
        let at = unseen
            .iter()
            .position(|c| *c == &back[..])
            .expect("a locator reads back one of the contents, each exactly once");
        unseen.remove(at);
        assert_eq!(store.stat(lib, loc).unwrap().unwrap().len, back.len() as u64);

        let mid = back.len() / 2;
        let mut r = store.open(lib, loc).unwrap();
        r.seek(SeekFrom::Start(mid as u64)).unwrap();
        let mut tail = Vec::new();
        r.read_to_end(&mut tail).unwrap();
        assert_eq!(tail, back[mid..], "a read after seek gives the tail");
    }
    assert!(unseen.is_empty());

    let caps = store.capabilities(lib);
    assert!(!caps.writable && !caps.deletable);
    assert!(matches!(
        store.stage(lib, &mut &b"new"[..]),
        Err(crate::StoreError::Unsupported(_))
    ));
    if let Some(loc) = first.first() {
        assert!(matches!(store.delete(lib, loc), Err(crate::StoreError::Unsupported(_))));
        assert!(store.open(lib, loc).is_ok(), "the blob is still there");
        assert!(store.stat(lib, loc).unwrap().is_some());
    }
}

/// The derived cache, for implementations that have one. `lib` must exist.
pub fn derived(store: &dyn DerivedStore, lib: &LibraryId) {
    let a = fotela_protocol::ContentHash::from_bytes(blake3::hash(b"a").as_bytes());
    let b = fotela_protocol::ContentHash::from_bytes(blake3::hash(b"b").as_bytes());
    assert_eq!(store.get_derived(lib, "thumb256-v1", &a).unwrap(), None);

    store.put_derived(lib, "thumb256-v1", &a, b"small").unwrap();
    store.put_derived(lib, "thumb1440-v1", &a, b"large").unwrap();
    assert_eq!(
        store.get_derived(lib, "thumb256-v1", &a).unwrap().as_deref(),
        Some(&b"small"[..])
    );
    assert_eq!(
        store.get_derived(lib, "thumb1440-v1", &a).unwrap().as_deref(),
        Some(&b"large"[..])
    );
    assert_eq!(
        store.get_derived(lib, "thumb256-v1", &b).unwrap(),
        None,
        "entries are per blob"
    );

    store.put_derived(lib, "thumb256-v1", &a, b"again").unwrap();
    assert_eq!(
        store.get_derived(lib, "thumb256-v1", &a).unwrap().as_deref(),
        Some(&b"again"[..])
    );

    for bad in ["", "../x", "a/b", "Thumb", "a.b"] {
        assert!(store.put_derived(lib, bad, &a, b"x").is_err(), "kind {bad:?} must be refused");
        assert!(store.get_derived(lib, bad, &a).is_err(), "kind {bad:?} must be refused");
    }

    // Removal works on a hash of its own, so the entries above stay for the caller to inspect.
    let c = fotela_protocol::ContentHash::from_bytes(blake3::hash(b"c").as_bytes());
    assert_eq!(
        store.remove_derived(lib, &c).unwrap(),
        0,
        "a hash with no entries removes nothing"
    );
    store.put_derived(lib, "thumb256-v1", &c, b"c-small").unwrap();
    store.put_derived(lib, "thumb1440-v1", &c, b"c-large").unwrap();
    assert_eq!(
        store.remove_derived(lib, &c).unwrap(),
        2,
        "every kind of one hash is removed and counted"
    );
    assert_eq!(store.get_derived(lib, "thumb256-v1", &c).unwrap(), None);
    assert_eq!(store.get_derived(lib, "thumb1440-v1", &c).unwrap(), None);
    assert_eq!(
        store.get_derived(lib, "thumb256-v1", &a).unwrap().as_deref(),
        Some(&b"again"[..]),
        "another hash keeps its entry"
    );
    assert_eq!(store.remove_derived(lib, &c).unwrap(), 0, "removing again removes nothing");
}

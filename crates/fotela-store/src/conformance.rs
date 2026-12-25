//! Black-box tests every `BlobStore` + `MetaStore` implementation must pass
//! (design doc §12): the plaintext store and the encrypted one run the very
//! same functions.
//!
//! Nothing here looks at paths or at the inside of a locator.

use crate::{
    BlobStore, DerivedStore, DocScope, MetaStore, NameHint, StoreError, Stores, UploadId, UploadState, VectorSpace, VectorStore,
};
use fotela_protocol::{AssetId, ContentHash, LibraryId, LocalDateTime};
use std::io::{Read, Write};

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
    journal_segments(store, lib);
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
    let k1 = store.sidecar_key(lib, &jpg.locator, &asset).unwrap();
    let k2 = store.sidecar_key(lib, &other.locator, &AssetId::from_u128(2)).unwrap();
    assert_eq!(k1, store.sidecar_key(lib, &jpg.locator, &asset).unwrap(), "keys are stable");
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

/// The chain a check follows: each header names the segment before it by the hash of its file.
fn journal_segments(store: &dyn Store, lib: &LibraryId) {
    store.journal_seal_segment(lib).unwrap();
    store.journal_append(lib, &[b"{\"last\":1}".to_vec()]).unwrap();
    let names: Vec<String> = store
        .journal_info(lib)
        .unwrap()
        .segments
        .into_iter()
        .map(|s| s.name)
        .collect();
    assert!(names.len() >= 3);
    let mut previous: Option<(String, String)> = None;
    let mut seq = 1;
    for name in names {
        let read = store.journal_segment(lib, &name).unwrap().unwrap();
        assert!(!read.torn);
        let text = String::from_utf8(read.text).unwrap();
        let mut lines = text.strip_suffix('\n').expect("whole lines").split('\n');
        let header = fotela_protocol::SegmentHeader::parse(lines.next().unwrap().as_bytes()).unwrap();
        assert_eq!(header.first_seq, seq);
        let records = lines.count() as u64;
        seq += records;
        assert_eq!(header.prev.map(|p| (p.name, p.blake3)), previous);
        previous = Some((name, read.digest.to_string()));
    }
    assert!(store.journal_segment(lib, "../library.json").is_err());
}

/// The encrypted store's locators begin with `e:`.
fn is_sealed(store: &dyn Store, lib: &LibraryId) -> bool {
    let first = store.list(lib).unwrap().next().expect("a blob is there by now");
    first.unwrap().as_str().starts_with("e:")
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
    match store.get_doc(&DocScope::Instance, "accounts.json") {
        // The encrypted store refuses a document of the instance it does not know.
        Err(StoreError::Unsupported(_)) if is_sealed(store, lib) => {}
        other => assert_eq!(other.unwrap(), None),
    }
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

/// Uploads and staged files, in a library that can be written to.
pub fn uploads(stores: &Stores, lib: &LibraryId) {
    let area = stores.upload_area();
    let id = |n: u8| UploadId::from_bytes(&[n; 16]);
    let state = |offset: u64| UploadState {
        owner: Some("owner".into()),
        name: "IMG 1.HEIC".into(),
        length: None,
        stated_hash: None,
        group: None,
        parts: 1,
        created_ms: 1,
        updated_ms: 2,
        offset,
        complete: false,
        hash: None,
        guest: None,
    };
    let write = |n: u8, at: u64, bytes: &[u8]| {
        let mut w = area.open_append(lib, &id(n), at).unwrap();
        w.write_all(bytes).unwrap();
        w.sync().unwrap()
    };
    let data: Vec<u8> = (0..900_000u32).flat_map(|i| i.to_le_bytes()).collect();
    let content = |n: u8| {
        let staged = stores.stage_upload(lib, &id(n)).unwrap();
        let mut back = Vec::new();
        stores.open_staged(&staged).unwrap().read_to_end(&mut back).unwrap();
        assert_eq!(staged.len(), back.len() as u64);
        assert_eq!(staged.content_hash().as_str(), blake3::hash(&back).to_hex().as_str());
        // Dropped, it would take the upload with it.
        std::mem::forget(staged);
        back
    };

    area.create(lib, &id(1), &state(0)).unwrap();
    assert!(area.create(lib, &id(1), &state(0)).is_err(), "an id is used once");
    assert_eq!(area.state(lib, &id(1)).unwrap(), Some(state(0)));
    assert_eq!(content(1), b"");
    // In pieces, each going on where the one before was flushed.
    assert_eq!(write(1, 0, &data[..10]), 10);
    assert_eq!(write(1, 10, &data[10..2_500_000]), 2_500_000);
    // What came after the last known offset is written over.
    assert_eq!(write(1, 10, &data[10..1_500_000]), 1_500_000);
    // Also from the middle of what was written in one go.
    assert_eq!(write(1, 1_200_003, &data[1_200_003..]), data.len() as u64);
    assert!(content(1) == data);
    assert!(
        area.open_append(lib, &id(1), data.len() as u64 + 1).is_err(),
        "bytes are missing"
    );

    // Written and never flushed counts for nothing, and what was flushed stays.
    area.open_append(lib, &id(1), data.len() as u64)
        .unwrap()
        .write_all(b"lost")
        .unwrap();
    area.cut_back(lib, &id(1), data.len() as u64).unwrap();
    assert!(content(1) == data);
    area.cut_back(lib, &id(1), 1_048_577).unwrap();
    assert!(content(1) == data[..1_048_577]);
    area.cut_back(lib, &id(1), u64::MAX).unwrap();
    area.cut_back(lib, &id(9), 0).unwrap();

    area.create(lib, &id(2), &state(0)).unwrap();
    write(2, 0, &data[..1_048_577]);
    assert!(area.same_bytes(lib, &id(1), &id(2)).unwrap());
    write(2, 5, &data[..1_048_572]);
    assert!(!area.same_bytes(lib, &id(1), &id(2)).unwrap(), "the same length, other bytes");
    assert_eq!(area.find(&id(2)).unwrap(), Some((lib.clone(), state(0))));

    // An upload survives what clears the staging folder, and becomes an original.
    stores.clear_staging(lib).unwrap();
    let staged = stores.stage_upload(lib, &id(1)).unwrap();
    let hash = staged.content_hash().clone();
    assert_eq!(stores.find_original(lib, &hash, 0, None).unwrap(), None);
    let done = stores
        .commit(lib, staged, &hint(Some("2024-04-04T04:04:04"), "heic"))
        .unwrap();
    stores.sync_dirs(lib).unwrap();
    assert!(read_all(stores, lib, &done.locator) == data[..1_048_577]);
    assert_eq!(stores.find_original(lib, &hash, 0, None).unwrap(), Some(done.locator));
    let left = area.list(lib).unwrap();
    assert_eq!(
        left.iter().map(|e| (e.has_bytes, e.has_state)).collect::<Vec<_>>(),
        [(false, true), (true, true)]
    );
    area.remove(lib, &id(1)).unwrap();
    area.remove(lib, &id(2)).unwrap();
    assert!(area.list(lib).unwrap().is_empty());

    // Staged beside the writer, for the importer from another photo service.
    let staged = area.stage(lib, &mut &data[..]).unwrap();
    assert_eq!(staged.content_hash().as_str(), blake3::hash(&data).to_hex().as_str());
    let done = stores.commit(lib, staged, &hint(None, "mov")).unwrap();
    assert!(read_all(stores, lib, &done.locator) == data);
}

/// The search vectors. `lib` must exist, without any.
pub fn vectors(store: &(impl VectorStore + DerivedStore), lib: &LibraryId) {
    const DIM: usize = 300;
    let hash = |n: u32| ContentHash::from_bytes(blake3::hash(&n.to_le_bytes()).as_bytes());
    let unit = |n: u32| {
        let mut v = vec![0f32; DIM];
        v[n as usize % DIM] = 0.8;
        v[(n as usize + 1) % DIM] = 0.6;
        v
    };
    let space = VectorSpace::new("model-1", DIM as u16).unwrap();
    let table = store.vectors(lib, &space).unwrap();
    for n in 0..20 {
        let slot = table.append(&hash(n), 6, 2, &unit(n)).unwrap();
        assert_eq!((slot.index, slot.orientation, slot.pixels), (n, 6, 2));
    }
    // Again: the old vector is dead, the new one has a slot of its own.
    assert_eq!(table.append(&hash(3), 1, 2, &unit(33)).unwrap().index, 20);
    assert!(table.kill(&hash(4)).unwrap());
    assert!(!table.kill(&hash(4)).unwrap());
    assert_eq!(
        store.remove_derived(lib, &hash(5)).unwrap(),
        1,
        "a purge takes the vector too"
    );
    assert_eq!(table.len(), 18);

    let mut seen = Vec::new();
    table
        .scan(&(0..30).rev().collect::<Vec<u32>>(), |slot, v| seen.push((slot, v.to_vec())))
        .unwrap();
    let expected: Vec<(u32, Vec<f32>)> = (0..21u32)
        .filter(|n| ![3, 4, 5].contains(n))
        .map(|n| (n, unit(if n == 20 { 33 } else { n })))
        .collect();
    assert_eq!(seen, expected);
    assert_eq!(store.vector_spaces(lib).unwrap(), ["model-1"]);
    assert!(store.remove_vector_space(lib, "model-1").unwrap());
    assert!(store.vectors(lib, &space).unwrap().is_empty());
    assert!(store.remove_vector_space(lib, "model-1").unwrap());
}

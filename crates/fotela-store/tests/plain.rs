//! The plaintext store: the shared conformance suite, plus the properties
//! that are specific to the readable on-disk layout (design doc §5).

use fotela_protocol::{AssetId, LibraryDoc, LibraryId, LocalDateTime, Slug, Timestamp};
use fotela_store::{BlobStore, MetaStore, NameHint, PlainStore, StoreError};
use std::fs;
use std::path::Path;

fn new_store(root: &Path) -> (PlainStore, LibraryId) {
    let store = PlainStore::open(root).unwrap();
    let doc = LibraryDoc {
        v: 1,
        library_id: LibraryId::from_u128(42),
        slug: Slug::parse("family").unwrap(),
        name: "Family".into(),
        created_at: Timestamp::from_unix_seconds(0),
        external_root: None,
    };
    store.create_library(&doc).unwrap();
    (store, doc.library_id)
}

fn hint(captured: Option<&str>, ext: &'static str) -> NameHint {
    NameHint {
        captured: captured.map(|s| LocalDateTime::parse(s).unwrap()),
        ext,
        stem_of: None,
        purged: 0,
    }
}

fn put(store: &PlainStore, lib: &LibraryId, data: &[u8], name: &NameHint) -> fotela_store::Committed {
    let staged = store.stage(lib, &mut &data[..]).unwrap();
    store.sync_staged(&[&staged]).unwrap();
    let c = store.commit(lib, staged, name).unwrap();
    store.sync_dirs(lib).unwrap();
    c
}

#[test]
fn conformance() {
    let dir = tempfile::tempdir().unwrap();
    let (store, lib) = new_store(dir.path());
    fotela_store::conformance::run_all(&store, &lib);
}

#[test]
fn derived_entries_live_under_derived_and_leave_the_truth_alone() {
    let dir = tempfile::tempdir().unwrap();
    let (store, lib) = new_store(dir.path());
    let truth = |root: &Path| {
        let mut names: Vec<_> = walk(&root.join("originals"))
            .into_iter()
            .chain(walk(&root.join("meta")))
            .collect();
        names.sort();
        names
    };
    let before = truth(dir.path());
    fotela_store::conformance::derived(&store, &lib);
    assert_eq!(truth(dir.path()), before);

    let hash = blake3::hash(b"a").to_hex().to_string();
    let entry = dir.path().join(format!("derived/family/thumb256-v1/{}/{hash}", &hash[..2]));
    assert_eq!(fs::read(entry).unwrap(), b"again");
    assert!(
        walk(&dir.path().join("derived")).iter().all(|p| !p.contains(".tmp-")),
        "no temporary files are left behind"
    );
}

fn walk(dir: &Path) -> Vec<String> {
    let mut out = Vec::new();
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            out.extend(walk(&path));
        } else {
            out.push(path.to_string_lossy().into_owned());
        }
    }
    out
}

#[test]
fn layout_is_the_documented_date_tree() {
    let dir = tempfile::tempdir().unwrap();
    let (store, lib) = new_store(dir.path());
    let data = b"hello";
    let hash = blake3::hash(data).to_hex().to_string();

    let dated = put(&store, &lib, data, &hint(Some("2019-06-12T08:31:00"), "heic"));
    assert_eq!(
        dated.locator.as_str(),
        format!("p:2019/06/20190612-083100-{}.heic", &hash[..8])
    );
    let on_disk = dir
        .path()
        .join(format!("originals/family/2019/06/20190612-083100-{}.heic", &hash[..8]));
    assert_eq!(
        fs::read(&on_disk).unwrap(),
        data,
        "the original is an ordinary file, byte for byte"
    );

    let video = put(
        &store,
        &lib,
        b"video",
        &NameHint {
            captured: None,
            ext: "mov",
            stem_of: Some(dated.locator.clone()),
            purged: 0,
        },
    );
    assert_eq!(
        video.locator.as_str(),
        format!("p:2019/06/20190612-083100-{}.mov", &hash[..8])
    );

    let undated = put(&store, &lib, b"no exif", &hint(None, "png"));
    let h2 = blake3::hash(b"no exif").to_hex().to_string();
    assert_eq!(undated.locator.as_str(), format!("p:undated/{}.png", &h2[..12]));

    let key = store.sidecar_key(&lib, &dated.locator, &AssetId::from_u128(1)).unwrap();
    store.put_sidecar(&lib, &key, b"{}\n").unwrap();
    let sidecar = dir
        .path()
        .join(format!("meta/family/assets/2019/06/20190612-083100-{}.heic.json", &hash[..8]));
    assert_eq!(fs::read(sidecar).unwrap(), b"{}\n");

    // Same stem, different extension: two blobs, two sidecars.
    let jpg_key = store
        .sidecar_key(
            &lib,
            &fotela_protocol::Locator::from_raw(dated.locator.as_str().replace(".heic", ".jpg")),
            &AssetId::from_u128(2),
        )
        .unwrap();
    assert_ne!(key, jpg_key);

    assert!(
        fs::read_dir(dir.path().join("originals/family/.staging"))
            .unwrap()
            .next()
            .is_none()
    );
}

#[test]
fn a_hash_prefix_clash_gets_a_longer_name() {
    let dir = tempfile::tempdir().unwrap();
    let (store, lib) = new_store(dir.path());
    let data = b"the real one";
    let hash = blake3::hash(data).to_hex().to_string();
    // Plant a different file exactly where the 8-character name would go.
    let squatter = dir
        .path()
        .join(format!("originals/family/2019/06/20190612-083100-{}.jpg", &hash[..8]));
    fs::create_dir_all(squatter.parent().unwrap()).unwrap();
    fs::write(&squatter, b"someone else").unwrap();

    let c = put(&store, &lib, data, &hint(Some("2019-06-12T08:31:00"), "jpg"));
    assert_eq!(c.locator.as_str(), format!("p:2019/06/20190612-083100-{}.jpg", &hash[..12]));
    assert_eq!(fs::read(&squatter).unwrap(), b"someone else", "existing file untouched");
}

#[test]
fn locators_and_keys_cannot_escape_the_library() {
    let dir = tempfile::tempdir().unwrap();
    let (store, lib) = new_store(dir.path());
    fs::write(dir.path().join("secret"), b"x").unwrap();
    for bad in [
        "p:../../secret",
        "p:/etc/passwd",
        "p:.staging/x",
        "x:1:foo",
        "p:",
        "p:a/./b",
        "p:a\\b",
    ] {
        let loc = fotela_protocol::Locator::from_raw(bad);
        assert!(matches!(store.stat(&lib, &loc), Err(StoreError::BadKey(_))), "{bad}");
        assert!(store.open(&lib, &loc).is_err(), "{bad}");
        assert!(store.delete(&lib, &loc).is_err(), "{bad}");
    }
    for bad in ["../x.json", "a/../../x.json", "x.txt", ".tmp-1.json"] {
        let key = fotela_protocol::SidecarKey::from_raw(bad);
        assert!(store.put_sidecar(&lib, &key, b"{}").is_err(), "{bad}");
    }
    assert!(matches!(
        store.stat(&LibraryId::from_u128(999), &fotela_protocol::Locator::from_raw("p:a.jpg")),
        Err(StoreError::UnknownLibrary(_))
    ));
}

#[test]
fn listing_ignores_staging_and_dotfiles() {
    let dir = tempfile::tempdir().unwrap();
    let (store, lib) = new_store(dir.path());
    let c = put(&store, &lib, b"x", &hint(Some("2019-06-12T08:31:00"), "jpg"));
    fs::write(dir.path().join("originals/family/2019/.DS_Store"), b"finder").unwrap();
    fs::write(dir.path().join("originals/family/.staging/leftover"), b"junk").unwrap();
    fs::write(dir.path().join("meta/family/assets/.DS_Store"), b"finder").unwrap();
    let listed: Vec<_> = store.list(&lib).unwrap().map(|l| l.unwrap()).collect();
    assert_eq!(listed, vec![c.locator]);
    assert_eq!(store.list_sidecars(&lib).unwrap().count(), 0);
}

fn journal_file(root: &Path, first_seq: u64) -> std::path::PathBuf {
    root.join(format!("meta/family/journal/seg-{first_seq:012}.jsonl"))
}

#[test]
fn journal_is_readable_jsonl_with_chained_segments() {
    let dir = tempfile::tempdir().unwrap();
    let (store, lib) = new_store(dir.path());
    store
        .journal_append(&lib, &[b"{\"n\":1}".to_vec(), b"{\"n\":2}".to_vec()])
        .unwrap();
    store.journal_seal_segment(&lib).unwrap();
    store.journal_append(&lib, &[b"{\"n\":3}".to_vec()]).unwrap();

    let first = fs::read(journal_file(dir.path(), 1)).unwrap();
    assert_eq!(
        first,
        b"{\"type\":\"segment\",\"v\":1,\"first_seq\":1}\n{\"n\":1}\n{\"n\":2}\n"
    );
    let second = String::from_utf8(fs::read(journal_file(dir.path(), 3)).unwrap()).unwrap();
    let header: serde_json::Value = serde_json::from_str(second.lines().next().unwrap()).unwrap();
    assert_eq!(header["first_seq"], 3);
    assert_eq!(header["prev"]["name"], "seg-000000000001.jsonl");
    assert_eq!(header["prev"]["records"], 2);
    assert_eq!(header["prev"]["last_seq"], 2);
    assert_eq!(header["prev"]["blake3"], blake3::hash(&first).to_hex().as_str());

    // A fresh process sees the same journal and keeps appending to it.
    drop(store);
    let store = PlainStore::open(dir.path()).unwrap();
    assert_eq!(store.journal_info(&lib).unwrap().last_seq, 3);
    assert_eq!(store.journal_append(&lib, &[b"{\"n\":4}".to_vec()]).unwrap(), 4);
}

#[test]
fn torn_tail_is_cut_only_at_the_very_end() {
    for torn in [&b"{\"n\":3"[..], &b"{\"n\":3}\n{\"n\""[..], &b"\0\0\0\0\n"[..]] {
        let dir = tempfile::tempdir().unwrap();
        let (store, lib) = new_store(dir.path());
        store
            .journal_append(&lib, &[b"{\"n\":1}".to_vec(), b"{\"n\":2}".to_vec()])
            .unwrap();
        drop(store);
        let path = journal_file(dir.path(), 1);
        let mut data = fs::read(&path).unwrap();
        let clean_len = data.len();
        data.extend_from_slice(torn);
        fs::write(&path, &data).unwrap();

        let store = PlainStore::open(dir.path()).unwrap();
        // Readers leave the torn bytes alone and simply do not report them...
        let complete = torn.iter().filter(|b| **b == b'\n').count() - usize::from(torn.starts_with(b"\0"));
        let seen = store.journal_read(&lib, 1).unwrap().filter(|e| e.is_ok()).count();
        assert_eq!(seen, 2 + complete);
        assert_eq!(fs::read(&path).unwrap().len(), data.len(), "reading never modifies");
        // ...a writer refuses to append until recovery has run...
        assert!(store.journal_append(&lib, &[b"{\"n\":9}".to_vec()]).is_err());
        // ...and recovery cuts exactly the torn part.
        let cut = store.journal_recover(&lib).unwrap();
        assert!(cut > 0);
        let after = fs::read(&path).unwrap();
        assert!(after.len() >= clean_len && after.ends_with(b"}\n"));
        let next = store.journal_append(&lib, &[b"{\"n\":9}".to_vec()]).unwrap();
        assert_eq!(next, 3 + complete as u64);
    }
}

#[test]
fn damage_inside_the_journal_is_an_error_not_a_truncation() {
    let dir = tempfile::tempdir().unwrap();
    let (store, lib) = new_store(dir.path());
    store
        .journal_append(&lib, &[b"{\"n\":1}".to_vec(), b"{\"n\":2}".to_vec()])
        .unwrap();
    store.journal_seal_segment(&lib).unwrap();
    store.journal_append(&lib, &[b"{\"n\":3}".to_vec()]).unwrap();
    drop(store);

    // Cut the sealed segment short: not a tail, so it must not be "recovered".
    let sealed = journal_file(dir.path(), 1);
    let data = fs::read(&sealed).unwrap();
    fs::write(&sealed, &data[..data.len() - 4]).unwrap();
    let store = PlainStore::open(dir.path()).unwrap();
    assert_eq!(store.journal_recover(&lib).unwrap(), 0);
    let result: Result<Vec<_>, _> = store.journal_read(&lib, 1).unwrap().collect();
    assert!(matches!(result, Err(StoreError::Journal { .. })));
    assert_eq!(fs::read(&sealed).unwrap().len(), data.len() - 4);

    // A missing record in a sealed segment shows up as a gap.
    fs::write(&sealed, b"{\"type\":\"segment\",\"v\":1,\"first_seq\":1}\n{\"n\":1}\n").unwrap();
    let result: Result<Vec<_>, _> = store.journal_read(&lib, 1).unwrap().collect();
    assert!(matches!(result, Err(StoreError::Journal { .. })));
}

#[test]
fn recovery_removes_temp_files_of_interrupted_writes() {
    let dir = tempfile::tempdir().unwrap();
    let (store, lib) = new_store(dir.path());
    let tmp = dir.path().join("meta/family/assets/2019/06/.tmp-123-0-000000000");
    fs::create_dir_all(tmp.parent().unwrap()).unwrap();
    fs::write(&tmp, b"half a sidecar").unwrap();
    assert_eq!(store.list_sidecars(&lib).unwrap().count(), 0);
    store.journal_recover(&lib).unwrap();
    assert!(!tmp.exists());
}

#[test]
fn libraries_are_found_again_on_open() {
    let dir = tempfile::tempdir().unwrap();
    let (store, lib) = new_store(dir.path());
    let c = put(&store, &lib, b"x", &hint(None, "png"));
    drop(store);
    let store = PlainStore::open(dir.path()).unwrap();
    let libs = store.libraries().unwrap();
    assert_eq!(libs.len(), 1);
    assert_eq!(libs[0].library_id, lib);
    assert!(store.stat(&lib, &c.locator).unwrap().is_some());
    let dup = LibraryDoc {
        library_id: LibraryId::from_u128(43),
        ..libs[0].clone()
    };
    assert!(store.create_library(&dup).is_err(), "a slug is used once");
}

//! The encrypted store: the shared suites, what a crash and a damaged disk leave, and what
//! somebody who holds the disk can read.

use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use fotela_protocol::{ContentHash, LibraryDoc, LibraryId, Locator, Slug, Timestamp};
use fotela_seal::{RecoveryCode, Typed};
use fotela_store::{
    BlobStore, DerivedStore, DocScope, Durability, Fence, Keys, MetaStore, NameHint, SealedStore, SearchFolder, SessionsFile,
    Staged, StoreError, Stores, UploadId, UploadState, VectorSpace, VectorStore,
};

const PASSPHRASE: &str = "nine green bicycles sing";

struct Disk {
    dir: tempfile::TempDir,
    keys: Keys,
    lib: LibraryId,
}

fn doc(n: u128, slug: &str) -> LibraryDoc {
    LibraryDoc {
        v: 1,
        library_id: LibraryId::from_u128(n),
        slug: Slug::parse(slug).unwrap(),
        name: "The Marmalade Family".into(),
        created_at: Timestamp::from_unix_seconds(0),
        external_root: None,
    }
}

impl Disk {
    fn new() -> (Self, Stores) {
        let dir = tempfile::tempdir().unwrap();
        let passphrase = Typed::new(PASSPHRASE).new_passphrase().unwrap();
        let keys = Keys::create(dir.path(), &passphrase, &RecoveryCode::random().unwrap()).unwrap();
        let lib = LibraryId::from_u128(42 << 64 | 7);
        let disk = Self { dir, keys, lib };
        let mut stores = disk.open();
        stores
            .create_library(&LibraryDoc {
                library_id: disk.lib.clone(),
                ..doc(0, "marmalade")
            })
            .unwrap();
        (disk, stores)
    }

    fn root(&self) -> &Path {
        self.dir.path()
    }

    fn open(&self) -> Stores {
        self.open_with(self.keys.clone(), Fence::new()).unwrap()
    }

    fn open_with(&self, keys: Keys, fence: Fence) -> fotela_store::Result<Stores> {
        SealedStore::open(self.root(), self.root(), Durability::Flush, fence, keys).map(Stores::sealed)
    }

    fn journal(&self) -> PathBuf {
        self.root().join("meta").join(self.lib.as_str()).join("journal")
    }

    fn segment(&self, first: u64) -> PathBuf {
        self.journal().join(format!("seg-{first:012}"))
    }

    fn original(&self, loc: &Locator) -> PathBuf {
        let id = loc.as_str().strip_prefix("e:").unwrap();
        self.root().join("originals").join(self.lib.as_str()).join(&id[..2]).join(id)
    }

    fn files(&self) -> Vec<PathBuf> {
        walkdir::WalkDir::new(self.root())
            .into_iter()
            .map(|e| e.unwrap().into_path())
            .filter(|p| p.is_file())
            .collect()
    }
}

fn hint(purged: u32) -> NameHint {
    NameHint {
        captured: None,
        ext: "jpg",
        stem_of: None,
        purged,
    }
}

fn put(stores: &Stores, lib: &LibraryId, bytes: &[u8], purged: u32) -> fotela_store::Committed {
    let staged: Staged = stores.stage(lib, &mut &bytes[..]).unwrap();
    stores.sync_staged(&[&staged]).unwrap();
    let done = stores.commit(lib, staged, &hint(purged)).unwrap();
    stores.sync_dirs(lib).unwrap();
    done
}

fn read(stores: &Stores, lib: &LibraryId, loc: &Locator) -> std::io::Result<Vec<u8>> {
    let mut out = Vec::new();
    let mut from = stores.open(lib, loc).map_err(std::io::Error::other)?;
    from.read_to_end(&mut out)?;
    Ok(out)
}

fn hash(bytes: &[u8]) -> ContentHash {
    ContentHash::from_bytes(blake3::hash(bytes).as_bytes())
}

fn records(stores: &Stores, lib: &LibraryId) -> fotela_store::Result<Vec<String>> {
    stores
        .journal_read(lib, 1)?
        .map(|e| e.map(|e| String::from_utf8(e.bytes).unwrap()))
        .collect()
}

fn append(stores: &Stores, lib: &LibraryId, record: &str) -> u64 {
    stores.journal_append(lib, &[record.as_bytes().to_vec()]).unwrap()
}

#[test]
fn the_encrypted_store_passes_the_suites_of_the_plaintext_one() {
    let (disk, stores) = Disk::new();
    fotela_store::conformance::run_all(&stores, &disk.lib);
    fotela_store::conformance::derived(&stores, &disk.lib);
    fotela_store::conformance::uploads(&stores, &disk.lib);
    fotela_store::conformance::vectors(&stores, &disk.lib);
}

#[test]
fn everything_is_read_again_after_a_restart_with_the_passphrase_and_nothing_without_it() {
    let (disk, stores) = Disk::new();
    let original = put(&stores, &disk.lib, b"a photo", 0).locator;
    append(&stores, &disk.lib, "{\"n\":1}");
    drop(stores);
    assert!(Keys::unlock(disk.root(), &Typed::new("nine green bicycles sang")).is_err());

    let keys = Keys::unlock(disk.root(), &Typed::new(PASSPHRASE)).unwrap();
    let stores = disk.open_with(keys, Fence::new()).unwrap();
    assert_eq!(stores.libraries().unwrap()[0].slug.as_str(), "marmalade");
    assert_eq!(read(&stores, &disk.lib, &original).unwrap(), b"a photo");
    assert_eq!(records(&stores, &disk.lib).unwrap(), ["{\"n\":1}"]);
    assert_eq!(append(&stores, &disk.lib, "{\"n\":2}"), 2);

    // Another keyring is never written over this one, and does not open these files.
    let (stranger, _) = Disk::new();
    let passphrase = Typed::new(PASSPHRASE).new_passphrase().unwrap();
    assert!(Keys::create(disk.root(), &passphrase, &RecoveryCode::random().unwrap()).is_err());
    assert!(disk.open_with(stranger.keys.clone(), Fence::new()).is_err());
}

#[test]
fn a_library_made_by_one_store_is_read_by_another_that_shares_the_keys() {
    let (disk, mut writer) = Disk::new();
    let mut reader = disk.open();
    let pets = doc(9, "pets");
    writer.create_library(&pets).unwrap();
    let original = put(&writer, &pets.library_id, b"a cat", 0).locator;
    assert!(read(&reader, &pets.library_id, &original).is_err());
    reader.open_library(&pets);
    assert_eq!(read(&reader, &pets.library_id, &original).unwrap(), b"a cat");
    // The same photo has another name in each library.
    assert_ne!(put(&writer, &disk.lib, b"a cat", 0).locator, original);
    assert!(writer.create_library(&doc(10, "pets")).is_err(), "a slug is used once");
}

#[test]
fn a_photo_imported_again_after_a_purge_gets_a_name_that_was_never_used() {
    let (disk, stores) = Disk::new();
    let first = put(&stores, &disk.lib, b"a photo", 0);
    assert!(put(&stores, &disk.lib, b"a photo", 0).already_present);
    let second = put(&stores, &disk.lib, b"a photo", 1);
    assert!(!second.already_present);
    assert_ne!(first.locator, second.locator);
    // The delete of the purge that comes late does not touch the new one.
    stores.delete(&disk.lib, &first.locator).unwrap();
    assert_eq!(read(&stores, &disk.lib, &second.locator).unwrap(), b"a photo");
    let find = |n| stores.find_original(&disk.lib, &hash(b"a photo"), n, None).unwrap();
    assert_eq!((find(0), find(1)), (None, Some(second.locator)));
}

#[test]
fn a_damaged_original_that_nothing_refers_to_is_replaced_by_a_sound_one() {
    let (disk, stores) = Disk::new();
    let photo = vec![7u8; 3 << 20];
    let locator = put(&stores, &disk.lib, &photo, 0).locator;
    let path = disk.original(&locator);
    let mut file = fs::read(&path).unwrap();
    // In the middle: its length and its end are as they should be.
    file[(1 << 20) + 500] ^= 1;
    fs::write(&path, file).unwrap();
    assert_eq!(stores.stat(&disk.lib, &locator).unwrap().unwrap().len, photo.len() as u64);
    assert!(read(&stores, &disk.lib, &locator).is_err());
    let again = put(&stores, &disk.lib, &photo, 0);
    assert_eq!((again.locator, again.already_present), (locator.clone(), false));
    assert!(read(&stores, &disk.lib, &locator).unwrap() == photo);
    let staging = disk.root().join("originals").join(disk.lib.as_str()).join(".staging");
    assert_eq!(fs::read_dir(staging).unwrap().count(), 0);
}

#[test]
fn two_photos_exchanged_on_the_disk_do_not_open() {
    let (disk, stores) = Disk::new();
    let one = disk.original(&put(&stores, &disk.lib, b"one", 0).locator);
    let two = put(&stores, &disk.lib, b"two", 0).locator;
    fs::copy(&one, disk.original(&two)).unwrap();
    assert!(read(&stores, &disk.lib, &two).is_err());
}

#[test]
fn a_damaged_thumbnail_is_made_again_and_a_damaged_document_is_an_error() {
    let (disk, stores) = Disk::new();
    let photo = hash(b"a photo");
    stores.put_derived(&disk.lib, "thumb256-v1", &photo, b"small").unwrap();
    stores.put_doc(&DocScope::System, "family.json", b"{}").unwrap();
    let damage = |part: &str| {
        let path = disk.files().into_iter().find(|p| p.to_string_lossy().contains(part)).unwrap();
        let mut file = fs::read(&path).unwrap();
        *file.last_mut().unwrap() ^= 1;
        fs::write(&path, file).unwrap();
    };
    damage("thumb256-v1");
    damage("family.json");
    assert_eq!(stores.get_derived(&disk.lib, "thumb256-v1", &photo).unwrap(), None);
    assert!(!stores.has_derived(&disk.lib, "thumb256-v1", &photo).unwrap());
    assert!(stores.get_doc(&DocScope::System, "family.json").is_err());
}

#[test]
fn a_torn_record_is_cut_off_and_the_next_one_is_sealed_with_another_nonce() {
    let (disk, stores) = Disk::new();
    append(&stores, &disk.lib, "{\"n\":1}");
    let whole = fs::read(disk.segment(1)).unwrap();
    append(&stores, &disk.lib, "{\"n\":2}");
    let longer = fs::read(disk.segment(1)).unwrap();
    drop(stores);
    let torn = longer.len() - 5;
    fs::write(disk.segment(1), &longer[..torn]).unwrap();

    let stores = disk.open();
    assert!(
        stores.journal_append(&disk.lib, &[b"{}".to_vec()]).is_err(),
        "not before recovery"
    );
    assert_eq!(records(&stores, &disk.lib).unwrap(), ["{\"n\":1}"]);
    assert!(stores.journal_segment(&disk.lib, "seg-000000000001").unwrap().unwrap().torn);
    assert_eq!(stores.journal_recover(&disk.lib).unwrap(), (torn - whole.len()) as u64);
    assert_eq!(fs::read(disk.segment(1)).unwrap(), whole);
    assert_eq!(append(&stores, &disk.lib, "{\"n\":3}"), 2);
    let after = fs::read(disk.segment(1)).unwrap();
    let nonce = whole.len() + 8..whole.len() + 32;
    assert_ne!(after[nonce.clone()], longer[nonce]);
    assert_eq!(records(&stores, &disk.lib).unwrap(), ["{\"n\":1}", "{\"n\":3}"]);
}

#[test]
fn a_damaged_record_with_others_after_it_is_an_error_and_nothing_is_cut_off() {
    let (disk, stores) = Disk::new();
    append(&stores, &disk.lib, "{\"n\":1}");
    let before = fs::read(disk.segment(1)).unwrap().len();
    append(&stores, &disk.lib, "{\"n\":2}");
    append(&stores, &disk.lib, "{\"n\":3}");
    drop(stores);
    let sound = fs::read(disk.segment(1)).unwrap();
    // Its length, the check of its length, its nonce, its text and its tag.
    for at in [0, 5, 10, 33, 50] {
        let mut file = sound.clone();
        file[before + at] ^= 1;
        fs::write(disk.segment(1), &file).unwrap();
        let stores = disk.open();
        let refused = [
            stores.journal_recover(&disk.lib).map(|_| ()),
            stores.journal_append(&disk.lib, &[b"{}".to_vec()]).map(|_| ()),
            stores.journal_seal_segment(&disk.lib),
            records(&stores, &disk.lib).map(|_| ()),
        ];
        for one in refused {
            assert!(matches!(one, Err(StoreError::Journal { .. })), "byte {at}: {one:?}");
        }
        assert_eq!(fs::read(disk.segment(1)).unwrap(), file, "byte {at}");
    }
}

#[test]
fn a_program_stopped_between_closing_a_segment_and_beginning_the_next_goes_on() {
    for recover in [true, false] {
        let (disk, stores) = Disk::new();
        append(&stores, &disk.lib, "{\"n\":1}");
        stores.journal_seal_segment(&disk.lib).unwrap();
        drop(stores);
        fs::remove_file(disk.segment(2)).unwrap();

        let stores = disk.open();
        assert_eq!(stores.journal_info(&disk.lib).unwrap().last_seq, 1);
        assert_eq!(records(&stores, &disk.lib).unwrap(), ["{\"n\":1}"]);
        if recover {
            assert_eq!(stores.journal_recover(&disk.lib).unwrap(), 0);
        }
        assert_eq!(append(&stores, &disk.lib, "{\"n\":2}"), 2);
        assert_eq!(records(&stores, &disk.lib).unwrap(), ["{\"n\":1}", "{\"n\":2}"]);
        let closed = stores.journal_segment(&disk.lib, "seg-000000000001").unwrap().unwrap();
        let next = stores.journal_segment(&disk.lib, "seg-000000000002").unwrap().unwrap();
        let header = String::from_utf8(next.text).unwrap();
        assert!(header.contains(closed.digest.as_str()), "{header}");
        assert_eq!(closed.digest, hash(&fs::read(disk.segment(1)).unwrap()));
    }
}

#[test]
fn an_upload_goes_on_after_a_crash_in_the_middle_of_a_record() {
    let (disk, stores) = Disk::new();
    let area = stores.upload_area();
    let id = UploadId::from_bytes(&[5; 16]);
    let state = UploadState {
        owner: None,
        name: "a.jpg".into(),
        length: Some(6),
        stated_hash: None,
        group: None,
        parts: 1,
        created_ms: 1,
        updated_ms: 1,
        offset: 0,
        complete: false,
        hash: None,
        guest: None,
    };
    area.create(&disk.lib, &id, &state).unwrap();
    let write = |at: u64, bytes: &[u8]| {
        let mut w = area.open_append(&disk.lib, &id, at).unwrap();
        w.write_all(bytes).unwrap();
        w.sync().unwrap()
    };
    write(0, b"abc");
    let staging = disk.root().join("originals").join(disk.lib.as_str()).join(".staging");
    let path = staging.join(format!("u-{id}.upload"));
    let known = fs::read(&path).unwrap();
    write(3, b"def");
    let whole = fs::read(&path).unwrap();
    for torn in [known.len() + 3, known.len() + 20, whole.len() - 1] {
        fs::write(&path, &whole[..torn]).unwrap();
        // Its bytes after the last flush are unknown, so it is no whole file.
        let read = stores.stage_upload(&disk.lib, &id);
        assert!(read.is_err(), "{torn}");
        assert_eq!(write(3, b"xyz"), 6);
        let staged = stores.stage_upload(&disk.lib, &id).unwrap();
        assert_eq!(staged.content_hash(), &hash(b"abcxyz"));
        std::mem::forget(staged);
    }
}

#[test]
fn what_a_crash_before_the_sidecar_leaves_is_found_again_and_the_staging_folder_cleared() {
    let (disk, stores) = Disk::new();
    let staging = disk.root().join("originals").join(disk.lib.as_str()).join(".staging");
    let locator = put(&stores, &disk.lib, b"a photo", 0).locator;
    // The photo is in its place; its staged bytes and another photo's half-written container are left.
    std::mem::forget(stores.stage(&disk.lib, &mut &b"a photo"[..]).unwrap());
    fs::write(staging.join("c-left"), b"FOTELA").unwrap();
    assert_eq!(fs::read_dir(&staging).unwrap().count(), 2);
    let again = put(&stores, &disk.lib, b"a photo", 0);
    assert_eq!((&again.locator, again.already_present), (&locator, true));
    stores.clear_staging(&disk.lib).unwrap();
    assert_eq!(fs::read_dir(&staging).unwrap().count(), 0);
    assert_eq!(read(&stores, &disk.lib, &locator).unwrap(), b"a photo");
    assert_eq!(stores.list(&disk.lib).unwrap().count(), 1);
}

#[test]
fn a_closed_fence_stops_everything_that_writes_the_truth() {
    let (disk, stores) = Disk::new();
    let locator = put(&stores, &disk.lib, b"a photo", 0).locator;
    let key = stores.sidecar_key(&locator, &fotela_protocol::AssetId::from_u128(1));
    let staged = stores.stage(&disk.lib, &mut &b"another"[..]).unwrap();
    let scope = DocScope::System;
    drop(stores);
    let fence = Fence::new();
    let mut stores = disk.open_with(disk.keys.clone(), fence.clone()).unwrap();
    fence.lose();
    let before = disk.files();
    let refused = [
        stores.commit(&disk.lib, staged, &hint(0)).map(|_| ()),
        stores.stage(&disk.lib, &mut &b"x"[..]).map(|_| ()),
        stores.delete(&disk.lib, &locator),
        stores.clear_staging(&disk.lib),
        stores.put_sidecar(&disk.lib, &key, b"{}"),
        stores.delete_sidecar(&disk.lib, &key),
        stores.journal_append(&disk.lib, &[b"{}".to_vec()]).map(|_| ()),
        stores.journal_recover(&disk.lib).map(|_| ()),
        stores.journal_seal_segment(&disk.lib),
        stores.put_doc(&scope, "family.json", b"{}"),
        stores.delete_doc(&scope, "family.json"),
        stores.create_library(&doc(3, "pets")),
    ];
    for (n, one) in refused.into_iter().enumerate() {
        assert!(matches!(one, Err(StoreError::Fenced(_))), "{n}: {one:?}");
    }
    let gone: Vec<_> = before.iter().filter(|p| !p.exists()).collect();
    assert!(gone.iter().all(|p| p.to_string_lossy().contains(".staging")), "{gone:?}");
}

#[test]
fn watched_folders_external_libraries_and_the_backup_are_refused() {
    let (_disk, mut stores) = Disk::new();
    let refused = |r: fotela_store::Result<()>| assert!(matches!(r, Err(StoreError::Unsupported(_))), "{r:?}");
    refused(stores.put_doc(&DocScope::Instance, "watch.json", b"{}"));
    refused(stores.create_library(&LibraryDoc {
        external_root: Some("/photos".into()),
        ..doc(3, "trips")
    }));
    refused(stores.backup_source().map(|_| ()));
}

/// Runs only where `FOTELA_PYTHON` names a Python with the package `cryptography`; with
/// `FOTELA_TEST_VECTORS=works` it has to.
#[test]
fn the_second_implementation_opens_a_whole_data_directory() {
    let Some(python) = std::env::var_os("FOTELA_PYTHON") else {
        let required = std::env::var("FOTELA_TEST_VECTORS").is_ok_and(|v| v == "works");
        assert!(!required, "FOTELA_TEST_VECTORS=works, but FOTELA_PYTHON names no Python");
        eprintln!("a whole data directory by the second implementation: NOT TESTED (FOTELA_PYTHON is not set)");
        return;
    };
    let (disk, stores) = Disk::new();
    let photo: Vec<u8> = (0..20_000u32).map(|i| (i % 251) as u8).collect();
    let locator = put(&stores, &disk.lib, &photo, 0).locator;
    let purge = format!("{{\"op\":\"asset.purge\",\"content_hashes\":[\"{}\"]}}", hash(b"a photo"));
    append(&stores, &disk.lib, &purge);
    put(&stores, &disk.lib, b"a photo", 1);
    stores.journal_seal_segment(&disk.lib).unwrap();
    append(&stores, &disk.lib, "{\"op\":\"tag.add\"}");
    let key = stores.sidecar_key(&locator, &fotela_protocol::AssetId::from_u128(1));
    stores.put_sidecar(&disk.lib, &key, b"{\"v\":1}").unwrap();
    stores.put_doc(&DocScope::System, "accounts.json", b"{\"people\":1}").unwrap();
    stores.put_doc(&DocScope::Instance, "config.toml", b"# plain").unwrap();
    stores
        .put_doc(&DocScope::Library(disk.lib.clone()), "trash/a.json", b"[]")
        .unwrap();
    stores.put_derived(&disk.lib, "thumb256-v1", &hash(&photo), b"small").unwrap();
    let space = VectorSpace::new("eg2-00000001", 4).unwrap();
    let table = stores.vectors(&disk.lib, &space).unwrap();
    table.append(&hash(&photo), 1, 1, &[0.5; 4]).unwrap();
    std::mem::forget(stores.stage(&disk.lib, &mut &photo[..]).unwrap());

    let out = tempfile::tempdir().unwrap();
    let clear = out.path().join("clear");
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../fotela-seal/vectors/open.py");
    let open = |line: &str, args: &[&Path]| {
        let mut run = std::process::Command::new(&python);
        run.arg("-I").arg(&script).args(args);
        run.stdin(std::process::Stdio::piped());
        run.stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped());
        let mut run = run.spawn().unwrap();
        run.stdin.take().unwrap().write_all(line.as_bytes()).unwrap();
        let run = run.wait_with_output().unwrap();
        let said = String::from_utf8_lossy(&run.stdout).into_owned() + &String::from_utf8_lossy(&run.stderr);
        (run.status.success(), said)
    };
    let (fine, said) = open(&format!("{PASSPHRASE}\n"), &[disk.root(), &clear]);
    assert!(fine, "{said}");
    let expected = "opened: 1 derived, 3 document, 2 original, 2 segment, 1 sidecar, 1 upload, 2 vectors";
    assert_eq!(said.trim(), expected);
    let original = disk.original(&locator);
    assert!(fs::read(clear.join(original.strip_prefix(disk.root()).unwrap())).unwrap() == photo);
    let closed = disk.segment(1);
    let journal = fs::read_to_string(clear.join(closed.strip_prefix(disk.root()).unwrap())).unwrap();
    assert_eq!(journal.lines().last(), Some(purge.as_str()));

    assert!(!open("a wrong passphrase\n", &[disk.root()]).0);
    let mut file = fs::read(&original).unwrap();
    *file.last_mut().unwrap() ^= 1;
    fs::write(&original, file).unwrap();
    assert!(!open(&format!("{PASSPHRASE}\n"), &[disk.root()]).0);
}

/// Every way the store writes, each with words that must not be found on the disk: the design's
/// table of what `serve` writes, but for the database, which is not the store's.
#[test]
fn no_file_and_no_name_on_the_disk_holds_a_word_that_was_stored() {
    let (disk, stores) = Disk::new();
    let lib = &disk.lib;
    const WORD: &[u8] = b"Marmalade";
    let photo: Vec<u8> = WORD.iter().copied().cycle().take(3 << 20).collect();
    let text = b"{\"title\":\"Marmalade\"}";

    let locator = put(&stores, lib, &photo, 0).locator;
    let key = stores.sidecar_key(&locator, &fotela_protocol::AssetId::from_u128(1));
    stores.put_sidecar(lib, &key, text).unwrap();
    append(&stores, lib, std::str::from_utf8(text).unwrap());
    stores.journal_seal_segment(lib).unwrap();
    append(&stores, lib, std::str::from_utf8(text).unwrap());
    for (scope, name) in [
        (DocScope::Library(lib.clone()), ".importing"),
        (DocScope::Library(lib.clone()), "trash/01JDXK3M8Q4T7W2N5R9B6C0FHZ.json"),
        (DocScope::System, "accounts.json"),
        (DocScope::System, "links.json"),
        (DocScope::System, "family.json"),
        (DocScope::Instance, "backup.json"),
    ] {
        stores.put_doc(&scope, name, text).unwrap();
    }
    let content = hash(&photo);
    for kind in ["thumb256-v1", "faces-v1"] {
        stores.put_derived(lib, kind, &content, &photo[..5000]).unwrap();
    }
    let space = VectorSpace::new("eg2-00000001", 64).unwrap();
    let table = stores.vectors(lib, &space).unwrap();
    let vector = [0.125f32; 64];
    table.append(&content, 1, 1, &vector).unwrap();
    // An upload that is arriving, one staged by an import that was cut short.
    let area = stores.upload_area();
    let id = UploadId::from_bytes(&[5; 16]);
    let state = UploadState {
        owner: Some("Marmalade".into()),
        name: "Marmalade.jpg".into(),
        length: None,
        stated_hash: Some(content.clone()),
        group: None,
        parts: 1,
        created_ms: 1,
        updated_ms: 1,
        offset: 0,
        complete: false,
        hash: None,
        guest: None,
    };
    area.create(lib, &id, &state).unwrap();
    let mut upload = area.open_append(lib, &id, 0).unwrap();
    upload.write_all(&photo).unwrap();
    upload.sync().unwrap();
    std::mem::forget(stores.stage(lib, &mut &photo[..]).unwrap());
    let sessions = SessionsFile::in_cache(disk.root(), false).sealed(&disk.keys);
    sessions.replace(text).unwrap();
    assert_eq!(sessions.read().unwrap().as_deref(), Some(&text[..]));
    let search = SearchFolder::in_cache(disk.root(), false).sealed(&disk.keys);
    search.replace_settings(text).unwrap();
    assert_eq!(search.read_settings().unwrap().as_deref(), Some(&text[..]));

    let raw = content.to_bytes();
    let numbers: Vec<u8> = vector.iter().flat_map(|v| v.to_le_bytes()).collect();
    let words: [(&str, &[u8]); 7] = [
        ("a word", WORD),
        ("the word in small letters", b"marmalade"),
        ("a sidecar's or a record's field", b"\"title\""),
        ("a content hash", content.as_str().as_bytes()),
        ("the start of a content hash", &content.as_str().as_bytes()[..12]),
        ("the bytes of a content hash", &raw),
        ("a vector", &numbers),
    ];
    let files = disk.files();
    assert!(files.len() >= 20, "{files:#?}");
    for path in &files {
        let name = path.strip_prefix(disk.root()).unwrap().to_string_lossy().into_owned();
        let file = fs::read(path).unwrap();
        for (what, word) in words {
            let holds = |bytes: &[u8]| bytes.windows(word.len()).any(|w| w == word);
            assert!(!holds(&file), "{name} holds {what}");
            assert!(!holds(name.as_bytes()), "{name} is named after {what}");
        }
        assert!(
            file.starts_with(b"FOTELA\0") || name == "keys/keyring",
            "{name} is not a sealed file"
        );
    }
    // And the search finds such words where they are: in a plaintext data directory.
    let plain = tempfile::tempdir().unwrap();
    let mut stores = Stores::open_with(plain.path(), Durability::Skip).unwrap();
    stores.create_library(&doc(1, "marmalade")).unwrap();
    assert!(plain.path().join("meta/marmalade/library.json").is_file());
}

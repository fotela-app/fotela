//! What a backup consists of, pushed with the real restic and restored.

use fotela_protocol::{
    AssetId, BlobEntry, ContentHash, Exif, LibraryDoc, LibraryId, LocalDateTime, Locator, Sidecar, Slug, Stub, Timestamp,
};
use fotela_store::backup::{BackupSource, BackupTool, Cut, FileSet, Problem, PushedFiles, Repo, Run, Wrong, complete_restored};
use fotela_store::{BlobStore, DocScope, Durability, MetaStore, NameHint, Stores};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

fn tool() -> Option<BackupTool> {
    let dir = std::env::var_os("FOTELA_BACKUP_TOOL_DIR").map(PathBuf::from);
    let found = BackupTool::find(dir.as_deref());
    if found.is_none() {
        eprintln!("no restic found: NOT TESTED");
        assert!(
            std::env::var("FOTELA_TEST_BACKUP").as_deref() != Ok("works"),
            "no restic was found"
        );
    }
    found
}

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

fn hash(bytes: &[u8]) -> ContentHash {
    ContentHash::from_bytes(blake3::hash(bytes).as_bytes())
}

struct World {
    tmp: tempfile::TempDir,
    stores: Stores,
    lib: LibraryId,
    repo: Repo,
    next: u128,
}

impl World {
    /// A data directory with one library, and an empty repository.
    fn new(tool: BackupTool) -> World {
        let tmp = tempfile::tempdir().unwrap();
        let data = tmp.path().join("data");
        fs::create_dir_all(&data).unwrap();
        let mut stores = Stores::open_with(&data, Durability::Skip).unwrap();
        let d = doc(1, "family", None);
        stores.create_library(&d).unwrap();
        for (name, text) in [
            ("instance.json", "{}"),
            ("config.toml", "# c"),
            ("watch.json", "{\"v\":1}"),
            ("backup.json", "{\"secret\":1}"),
        ] {
            stores.put_doc(&DocScope::Instance, name, text.as_bytes()).unwrap();
        }
        stores.put_doc(&DocScope::System, "accounts.json", b"{}").unwrap();
        let repo = Repo::new(tool, &tmp.path().join("repo"), None);
        repo.init().unwrap();
        World {
            tmp,
            stores,
            lib: d.library_id,
            repo,
            next: 1,
        }
    }
    fn data(&self) -> PathBuf {
        self.tmp.path().join("data")
    }
    /// An asset with this content; where its original is.
    fn add(&mut self, bytes: &[u8]) -> PathBuf {
        let staged = self.stores.stage(&self.lib, &mut &bytes[..]).unwrap();
        let name = NameHint {
            captured: Some(LocalDateTime::parse("2019-06-12T08:31:00").unwrap()),
            ext: "jpg",
            stem_of: None,
            purged: 0,
        };
        let locator = self.stores.commit(&self.lib, staged, &name).unwrap().locator;
        self.sidecar(&self.lib.clone(), &locator, bytes);
        self.data()
            .join("originals/family")
            .join(locator.as_str().strip_prefix("p:").unwrap())
    }
    fn sidecar(&mut self, lib: &LibraryId, locator: &Locator, bytes: &[u8]) -> AssetId {
        let asset_id = AssetId::from_u128(self.next);
        self.next += 1;
        let sidecar = Sidecar {
            v: 1,
            asset_id: asset_id.clone(),
            imported_at: Timestamp::from_unix_seconds(0),
            extractor: 3,
            blobs: vec![BlobEntry {
                role: "primary".into(),
                content_hash: hash(bytes),
                size: bytes.len() as u64,
                mime: "image/jpeg".into(),
                locator: locator.clone(),
                original_name: None,
            }],
            exif: Exif::default(),
            sources: Vec::new(),
            extra: BTreeMap::new(),
        };
        let key = self.stores.sidecar_key(lib, locator, &asset_id).unwrap();
        self.stores.put_sidecar(lib, &key, &sidecar.to_bytes()).unwrap();
        asset_id
    }
    fn journal(&self, n: u32) {
        self.stores
            .journal_append(&self.lib, &[format!("{{\"n\":{n}}}").into_bytes()])
            .unwrap();
    }
    fn cut(&self) -> Cut {
        self.stores.take_cut(&self.tmp.path().join("scratch")).unwrap()
    }
    fn source(&self) -> BackupSource {
        self.stores.backup_source().unwrap()
    }
    fn push(&self, parent: Option<&str>) -> (PushedFiles, String) {
        let cut = self.cut();
        self.push_with(&cut, parent)
    }
    fn push_with(&self, cut: &Cut, parent: Option<&str>) -> (PushedFiles, String) {
        let source = self.source();
        let set = source.files(cut).unwrap();
        let stop = AtomicBool::new(false);
        let files = source.push_files(&self.repo, &set, &run(parent, &stop)).unwrap();
        let cut = source.push_cut(&self.repo, cut, &run(None, &stop)).unwrap();
        (files, cut.snapshot)
    }
    fn restore(&self, snapshots: &[&str]) -> PathBuf {
        let out = self.tmp.path().join("restored");
        let _ = fs::remove_dir_all(&out);
        for s in snapshots {
            self.repo.restore(s, &out, &AtomicBool::new(false)).unwrap();
        }
        out
    }
}

fn run<'a>(parent: Option<&'a str>, stop: &'a AtomicBool) -> Run<'a> {
    Run {
        tags: vec!["t".into()],
        parent,
        progress: &|_| {},
        stop,
    }
}

fn id(files: &PushedFiles) -> &str {
    &files.pushed.as_ref().unwrap().snapshot
}

fn wrongs(problems: &[Problem]) -> Vec<Wrong> {
    problems.iter().map(|p| p.wrong).collect()
}

/// Every file below `root`, with its bytes.
fn tree(root: &Path) -> BTreeMap<String, Vec<u8>> {
    walkdir::WalkDir::new(root)
        .into_iter()
        .map(|e| e.unwrap())
        .filter(|e| e.file_type().is_file())
        .map(|e| {
            let rel = e.path().strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/");
            (rel, fs::read(e.path()).unwrap())
        })
        .collect()
}

#[test]
fn a_restored_pair_is_the_data_directory_without_caches_staging_markers_and_the_backup_document() {
    let Some(tool) = tool() else { return };
    let mut w = World::new(tool);
    for n in 0..5u8 {
        w.add(&[n; 2000]);
    }
    w.journal(1);
    w.stores.journal_seal_segment(&w.lib).unwrap();
    w.journal(2);
    let scope = DocScope::Library(w.lib.clone());
    w.stores
        .put_doc(&scope, "trash/00000000000000000000000001.json", b"{}")
        .unwrap();
    let stub = Stub {
        v: 1,
        asset_id: AssetId::from_u128(99),
        merged_into: AssetId::from_u128(1),
    };
    let key = fotela_protocol::SidecarKey::from_raw("2019/06/20190612-083100-deadbeef.mov.json");
    w.stores
        .put_sidecar(&w.lib, &key, &serde_json::to_vec_pretty(&stub).unwrap())
        .unwrap();
    let expected = tree(&w.data());
    // What must stay out of it.
    for name in [
        "db/index.db",
        "derived/family/x/ab/abc",
        "LOCK",
        ".fotela-lock/mode",
        "meta/family/.importing",
        "meta/family/.merging",
        "meta/family/assets/.tmp-1",
        "originals/family/.staging/u-1.upload",
    ] {
        let path = w.data().join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, b"x").unwrap();
    }
    let (files, cut) = w.push(None);
    assert!(files.problems.is_empty(), "{:?}", files.problems);
    let out = w.restore(&[id(&files), &cut]);
    let mut got = tree(&out);
    got.insert("backup.json".into(), b"{\"secret\":1}".to_vec());
    assert_eq!(got.keys().collect::<Vec<_>>(), expected.keys().collect::<Vec<_>>());
    assert_eq!(got, expected);
    complete_restored(&out, None).unwrap();
    assert!(out.join("originals/family/.staging").is_dir());
    let again = Stores::open_with(&out, Durability::Skip).unwrap();
    assert_eq!(again.journal_info(&w.lib).unwrap().last_seq, 2);
}

#[test]
fn an_empty_library_can_be_backed_up_and_restored() {
    let Some(tool) = tool() else { return };
    let w = World::new(tool);
    let (files, cut) = w.push(None);
    assert!(files.pushed.is_none());
    let out = w.restore(&[&cut]);
    complete_restored(&out, None).unwrap();
    let again = Stores::open_with(&out, Durability::Skip).unwrap();
    assert_eq!(again.list(&w.lib).unwrap().count(), 0);
}

#[test]
fn an_asset_imported_after_the_cut_is_in_the_backup_and_a_record_written_after_it_is_not() {
    let Some(tool) = tool() else { return };
    let mut w = World::new(tool);
    w.add(b"before");
    w.journal(1);
    let cut = w.cut();
    let late = w.add(b"after");
    w.journal(2);
    // The segment that was current when the cut was taken is sealed meanwhile.
    w.stores.journal_seal_segment(&w.lib).unwrap();
    w.journal(3);
    let (files, cut) = w.push_with(&cut, None);
    assert!(files.problems.is_empty());
    let out = w.restore(&[id(&files), &cut]);
    let rel = late.strip_prefix(w.data()).unwrap();
    assert_eq!(fs::read(out.join(rel)).unwrap(), b"after");
    let again = Stores::open_with(&out, Durability::Skip).unwrap();
    assert_eq!(again.journal_info(&w.lib).unwrap().last_seq, 1);
}

#[test]
fn a_second_push_reads_only_what_is_new() {
    let Some(tool) = tool() else { return };
    let mut w = World::new(tool);
    for n in 0..6u8 {
        w.add(&[n; 4000]);
    }
    let (first, _) = w.push(None);
    let added = [w.add(b"one"), w.add(b"two"), w.add(b"three")];
    let (second, _) = w.push(Some(id(&first)));
    let mut read: Vec<String> = second
        .pushed
        .unwrap()
        .read
        .iter()
        .map(|n| n.to_str().unwrap().to_owned())
        .filter(|n| n.starts_with("originals/"))
        .collect();
    read.sort();
    let mut want: Vec<String> = added
        .iter()
        .map(|p| p.strip_prefix(w.data()).unwrap().to_string_lossy().replace('\\', "/"))
        .collect();
    want.sort();
    assert_eq!(read, want);
}

#[test]
fn a_missing_a_truncated_and_a_damaged_original_are_each_reported_and_a_touched_one_is_not() {
    let Some(tool) = tool() else { return };
    let mut w = World::new(tool);
    let missing = w.add(&[1; 900]);
    let short = w.add(&[2; 900]);
    let damaged = w.add(&[3; 900]);
    let touched = w.add(&[4; 900]);
    let (first, _) = w.push(None);
    assert!(first.problems.is_empty());
    fs::remove_file(&missing).unwrap();
    fs::write(&short, [2; 400]).unwrap();
    fs::write(&damaged, [9; 900]).unwrap();
    fs::write(&touched, [4; 900]).unwrap();
    let (second, _) = w.push(Some(id(&first)));
    let mut found: Vec<(String, Wrong)> = second
        .problems
        .iter()
        .map(|p| (p.asset_id.clone().unwrap(), p.wrong))
        .collect();
    found.sort_by(|a, b| a.0.cmp(&b.0));
    let id_of = |n: u128| AssetId::from_u128(n).to_string();
    assert_eq!(
        found,
        [
            (id_of(1), Wrong::Missing),
            (id_of(2), Wrong::Damaged),
            (id_of(3), Wrong::Damaged)
        ]
    );
    // The good bytes are still in the first one.
    let out = w.restore(&[id(&first)]);
    let rel = damaged.strip_prefix(w.data()).unwrap();
    assert_eq!(fs::read(out.join(rel)).unwrap(), [3; 900]);
}

#[test]
fn an_original_already_damaged_at_the_first_push_is_reported() {
    let Some(tool) = tool() else { return };
    let mut w = World::new(tool);
    let path = w.add(&[1; 900]);
    fs::write(path, [2; 900]).unwrap();
    assert_eq!(wrongs(&w.push(None).0.problems), [Wrong::Damaged]);
}

#[cfg(unix)]
#[test]
fn an_original_that_cannot_be_read_is_reported() {
    use std::os::unix::fs::PermissionsExt;
    let Some(tool) = tool() else { return };
    let mut w = World::new(tool);
    w.add(b"fine");
    let path = w.add(b"closed");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o000)).unwrap();
    if fs::File::open(&path).is_ok() {
        eprintln!("running as root: NOT TESTED");
        return;
    }
    let (files, _) = w.push(None);
    fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
    assert_eq!(wrongs(&files.problems), [Wrong::Unreadable]);
}

#[test]
fn a_sidecar_that_cannot_be_parsed_is_reported_and_still_backed_up() {
    let Some(tool) = tool() else { return };
    let mut w = World::new(tool);
    w.add(b"fine");
    let key = fotela_protocol::SidecarKey::from_raw("2019/06/20190612-083100-deadbeef.jpg.json");
    w.stores.put_sidecar(&w.lib, &key, b"not a sidecar").unwrap();
    let (files, _) = w.push(None);
    assert_eq!(wrongs(&files.problems), [Wrong::Unreadable]);
    let out = w.restore(&[id(&files)]);
    assert_eq!(
        fs::read(out.join("meta/family/assets").join(key.as_str())).unwrap(),
        b"not a sidecar"
    );
}

#[test]
fn a_sidecar_that_an_earlier_backup_has_and_the_data_directory_has_not_is_gone() {
    let Some(tool) = tool() else { return };
    let mut w = World::new(tool);
    w.add(b"stays");
    let lost = w.add(b"lost");
    let (first, _) = w.push(None);
    let check = |w: &World| {
        let (source, cut) = (w.source(), w.cut());
        let set: FileSet = source.files(&cut).unwrap();
        source.gone(&w.repo, id(&first), &set, &BTreeMap::new()).unwrap()
    };
    assert!(check(&w).is_empty());
    let name = lost.file_name().unwrap().to_str().unwrap();
    fs::remove_file(w.data().join("meta/family/assets/2019/06").join(format!("{name}.json"))).unwrap();
    let gone = check(&w);
    assert_eq!(gone.len(), 1);
    assert_eq!(gone[0].library.as_ref(), Some(&w.lib));
    assert_eq!(gone[0].file, format!("family/assets/2019/06/{name}.json"));
    // Purged is not lost.
    let (source, cut) = (w.source(), w.cut());
    let set = source.files(&cut).unwrap();
    let purged = BTreeMap::from([(w.lib.clone(), vec![(hash(b"lost"), 1)])]);
    assert_eq!(source.gone(&w.repo, id(&first), &set, &purged).unwrap(), []);
}

#[test]
fn a_sealed_segment_and_a_whole_library_that_are_not_there_any_more_are_gone() {
    let Some(tool) = tool() else { return };
    let mut w = World::new(tool);
    w.add(b"stays");
    w.journal(1);
    w.stores.journal_seal_segment(&w.lib).unwrap();
    let (first, _) = w.push(None);
    let check = |w: &World| {
        let source = w.source();
        let cut = Stores::open_with(w.data(), Durability::Skip)
            .unwrap()
            .take_cut(&w.tmp.path().join("scratch"))
            .unwrap();
        let set = source.files(&cut).unwrap();
        source.gone(&w.repo, id(&first), &set, &BTreeMap::new()).unwrap()
    };
    assert!(check(&w).is_empty());
    let segment = w.data().join("meta/family/journal/seg-000000000001.jsonl");
    fs::rename(&segment, w.tmp.path().join("segment")).unwrap();
    let gone = check(&w);
    assert_eq!(gone.len(), 1);
    assert_eq!(gone[0].file, "family/journal/seg-000000000001.jsonl");
    fs::remove_dir_all(w.data().join("meta/family")).unwrap();
    let gone = check(&w);
    assert_eq!(gone.len(), 2);
    assert!(gone.iter().all(|g| g.library.is_none()));
}

#[test]
fn the_cut_is_removed_when_dropped_and_what_a_killed_process_left_at_the_next_one() {
    let data = tempfile::tempdir().unwrap();
    let scratch = data.path().join("scratch");
    let mut stores = Stores::open_with(data.path(), Durability::Skip).unwrap();
    stores.create_library(&doc(1, "family", None)).unwrap();
    fs::create_dir_all(scratch.join("backup-cut-old/meta")).unwrap();
    fs::write(scratch.join("backup-cut-old/.fotela-cut"), b"").unwrap();
    // A folder of a person's that merely has such a name is not touched.
    fs::create_dir_all(scratch.join("backup-cut-holiday")).unwrap();
    fs::write(scratch.join("backup-cut-holiday/a.jpg"), b"x").unwrap();
    fs::write(scratch.join("other"), b"x").unwrap();
    let cut = stores.take_cut(&scratch).unwrap();
    let inside: Vec<PathBuf> = fs::read_dir(&scratch).unwrap().map(|e| e.unwrap().path()).collect();
    assert_eq!(inside.len(), 3, "{inside:?}");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let dir = inside.iter().find(|p| p.join(".fotela-cut").is_file()).unwrap();
        assert_eq!(fs::metadata(dir).unwrap().permissions().mode() & 0o777, 0o700);
    }
    drop(cut);
    let mut left: Vec<_> = fs::read_dir(&scratch).unwrap().map(|e| e.unwrap().file_name()).collect();
    left.sort();
    assert_eq!(left, ["backup-cut-holiday", "other"]);
    // An error while it is taken leaves nothing either.
    fs::write(
        data.path().join("meta/family/journal/seg-000000000001.jsonl"),
        b"not a header\n",
    )
    .unwrap();
    assert!(stores.take_cut(&scratch).is_err());
    let mut left: Vec<_> = fs::read_dir(&scratch).unwrap().map(|e| e.unwrap().file_name()).collect();
    left.sort();
    assert_eq!(left, ["backup-cut-holiday", "other"]);
}

#[test]
fn the_files_of_an_external_library_are_a_part_of_their_own_and_its_folder_is_left_as_it_was() {
    let Some(tool) = tool() else { return };
    let mut w = World::new(tool);
    w.add(b"own");
    let folder = w.tmp.path().join("folder");
    fs::create_dir_all(folder.join("trip")).unwrap();
    fs::write(folder.join("trip/a.jpg"), b"first").unwrap();
    fs::write(folder.join("trip/gone.jpg"), b"second").unwrap();
    fs::write(folder.join("trip/unknown.jpg"), b"no sidecar").unwrap();
    let ext = doc(2, "trips", Some(&folder));
    w.stores.create_library(&ext).unwrap();
    w.sidecar(&ext.library_id, &Locator::from_raw("x:1:trip/a.jpg"), b"first");
    w.sidecar(&ext.library_id, &Locator::from_raw("x:1:trip/gone.jpg"), b"second");
    let stamps = |root: &Path| {
        tree(root)
            .into_keys()
            .map(|k| (fs::metadata(root.join(&k)).unwrap().modified().unwrap(), k))
            .collect::<Vec<_>>()
    };
    fs::remove_file(folder.join("trip/gone.jpg")).unwrap();
    let (before, times) = (tree(&folder), stamps(&folder));

    let cut = w.cut();
    let source = w.source();
    let set = source.files(&cut).unwrap();
    let stop = AtomicBool::new(false);
    // Its files are not in the part of fotela's own, and what is wrong with them is no problem of it.
    let own = source.push_files(&w.repo, &set, &run(None, &stop)).unwrap();
    assert!(own.problems.is_empty(), "{:?}", own.problems);
    assert!(!tree(&w.restore(&[id(&own)])).keys().any(|k| k.contains("trip/")));

    let part = source
        .push_external(&w.repo, &ext.library_id, &set, &run(None, &stop))
        .unwrap()
        .unwrap();
    assert_eq!(wrongs(&part.problems), [Wrong::Missing]);
    let got = tree(&w.restore(&[id(&part)]));
    assert_eq!(got, BTreeMap::from([("trip/a.jpg".to_owned(), b"first".to_vec())]));
    assert_eq!((tree(&folder), stamps(&folder)), (before, times));

    fs::rename(&folder, w.tmp.path().join("away")).unwrap();
    let offline = source
        .push_external(&w.repo, &ext.library_id, &set, &run(None, &stop))
        .unwrap();
    assert!(offline.is_none());
}

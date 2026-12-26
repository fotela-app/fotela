//! `Stores`: blobs of an external library come from the user's folder,
//! everything else stays in the data directory.

use fotela_protocol::{AssetId, LibraryDoc, LibraryId, Locator, Slug, Timestamp};
use fotela_store::{BlobStore, Durability, MetaStore, Stores};
use std::collections::BTreeMap;
use std::fs;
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

fn snapshot(root: &Path) -> BTreeMap<String, (bool, u64, Option<std::time::SystemTime>)> {
    let mut out = BTreeMap::new();
    for e in walkdir::WalkDir::new(root).min_depth(1) {
        let e = e.unwrap();
        let m = e.path().symlink_metadata().unwrap();
        out.insert(
            e.path().strip_prefix(root).unwrap().to_string_lossy().into_owned(),
            (m.is_dir(), m.len(), m.modified().ok()),
        );
    }
    out
}

#[test]
fn stores_with_an_internal_library_pass_the_whole_conformance_suite() {
    let data = tempfile::tempdir().unwrap();
    let mut stores = Stores::open_with(data.path(), Durability::Skip).unwrap();
    let d = doc(1, "family", None);
    stores.create_library(&d).unwrap();
    fotela_store::conformance::run_all(&stores, &d.library_id);
    fotela_store::conformance::derived(&stores, &d.library_id);
    fotela_store::conformance::uploads(&stores, &d.library_id);
    fotela_store::conformance::vectors(&stores, &d.library_id);
}

#[test]
fn blobs_of_an_external_library_come_from_its_folder_and_pass_the_read_only_suite() {
    let data = tempfile::tempdir().unwrap();
    let folder = tempfile::tempdir().unwrap();
    write(folder.path(), "a.jpg", b"first picture");
    write(folder.path(), "trip/b.jpg", b"second picture, a bit longer");
    let mut stores = Stores::open_with(data.path(), Durability::Skip).unwrap();
    let d = doc(2, "trips", Some(folder.path()));
    stores.create_library(&d).unwrap();
    fotela_store::conformance::read_only(&stores, &d.library_id, &[b"first picture", b"second picture, a bit longer"]);
}

#[test]
fn an_external_library_keeps_its_sidecars_and_journal_in_the_data_directory() {
    let data = tempfile::tempdir().unwrap();
    let folder = tempfile::tempdir().unwrap();
    write(folder.path(), "a.jpg", b"picture");
    let before = snapshot(folder.path());
    let mut stores = Stores::open_with(data.path(), Durability::Skip).unwrap();
    let d = doc(2, "trips", Some(folder.path()));
    stores.create_library(&d).unwrap();
    let lib = &d.library_id;

    let key = stores
        .sidecar_key(lib, &Locator::from_raw("x:1:a.jpg"), &AssetId::from_u128(7))
        .unwrap();
    stores.put_sidecar(lib, &key, b"{}").unwrap();
    stores.journal_append(lib, &[b"{\"op\":\"x\"}".to_vec()]).unwrap();

    let meta = data.path().join("meta/trips");
    assert!(meta.join("assets").join(key.as_str()).is_file());
    assert!(fs::read_dir(meta.join("journal")).unwrap().next().is_some());
    assert_eq!(snapshot(folder.path()), before);
}

#[test]
fn the_sidecar_key_of_an_external_asset_is_its_id() {
    let data = tempfile::tempdir().unwrap();
    let stores = Stores::open_with(data.path(), Durability::Skip).unwrap();
    let (lib, id) = (LibraryId::from_u128(1), AssetId::from_u128(7));
    let key = stores.sidecar_key(&lib, &Locator::from_raw("x:1:Trips/a.jpg"), &id).unwrap();
    assert_eq!(key.as_str(), format!("by-id/{id}.json"));
    let key = stores.sidecar_key(&lib, &Locator::from_raw("p:2019/06/x.heic"), &id).unwrap();
    assert_eq!(key.as_str(), "2019/06/x.heic.json");
}

#[test]
fn creating_an_external_library_makes_no_originals_folder() {
    let data = tempfile::tempdir().unwrap();
    let folder = tempfile::tempdir().unwrap();
    let mut stores = Stores::open_with(data.path(), Durability::Skip).unwrap();
    stores.create_library(&doc(2, "trips", Some(folder.path()))).unwrap();
    assert!(!data.path().join("originals/trips").exists());
    assert!(data.path().join("meta/trips/assets").is_dir());
    assert!(data.path().join("meta/trips/journal").is_dir());
}

#[test]
fn an_external_library_is_found_again_when_the_stores_are_reopened_even_with_its_folder_gone() {
    let data = tempfile::tempdir().unwrap();
    let folder = tempfile::tempdir().unwrap();
    let d = doc(2, "trips", Some(folder.path()));
    {
        let mut stores = Stores::open_with(data.path(), Durability::Skip).unwrap();
        stores.create_library(&d).unwrap();
    }
    drop(folder);
    let stores = Stores::open_with(data.path(), Durability::Skip).unwrap();
    assert!(stores.external(&d.library_id).is_some());
    assert!(stores.stat(&d.library_id, &Locator::from_raw("x:1:a.jpg")).unwrap().is_none());
}

#[test]
fn capabilities_follow_the_library() {
    let data = tempfile::tempdir().unwrap();
    let folder = tempfile::tempdir().unwrap();
    let mut stores = Stores::open_with(data.path(), Durability::Skip).unwrap();
    let internal = doc(1, "family", None);
    let external = doc(2, "trips", Some(folder.path()));
    stores.create_library(&internal).unwrap();
    stores.create_library(&external).unwrap();
    let c = stores.capabilities(&internal.library_id);
    assert!(c.writable && c.deletable);
    let c = stores.capabilities(&external.library_id);
    assert!(!c.writable && !c.deletable);
}

#[test]
fn derived_bytes_counts_every_cache_entry_of_every_library_and_kind_and_nothing_of_the_truth() {
    use fotela_protocol::ContentHash;
    use fotela_store::DerivedStore;
    let data = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let mut stores = Stores::open_in(data.path(), cache.path(), Durability::Skip).unwrap();
    assert_eq!(stores.derived_bytes(), 0, "no derived/ folder yet");
    let (family, trips) = (doc(1, "family", None), doc(3, "trips", None));
    stores.create_library(&family).unwrap();
    stores.create_library(&trips).unwrap();
    let (one, two) = (ContentHash::from_bytes(&[1; 32]), ContentHash::from_bytes(&[2; 32]));
    stores.put_derived(&family.library_id, "thumb-256", &one, &[0; 1000]).unwrap();
    stores.put_derived(&family.library_id, "faces-1", &one, &[0; 300]).unwrap();
    stores.put_derived(&trips.library_id, "thumb-256", &two, &[0; 20]).unwrap();
    write(data.path(), "originals/family/2024/01/a.jpg", &[0; 5000]);
    assert_eq!(stores.derived_bytes(), 1320);
    stores.remove_derived(&family.library_id, &one).unwrap();
    assert_eq!(stores.derived_bytes(), 20);
}

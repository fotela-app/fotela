//! Where the index and the thumbnails live: in the data directory, or in a
//! cache folder under the instance id; and that neither may be on a network
//! file system.

use crate::common;

use common::{Sandbox, env, photo};
use fotela_core::{Env, Instance, LockChoice, StorageOptions, VerifyOptions, Viewer};
use std::path::{Path, PathBuf};

fn with(storage: &StorageOptions, n: u128) -> Env {
    Env {
        storage: storage.clone(),
        ..env(n)
    }
}

fn cached(cache: &Path) -> StorageOptions {
    StorageOptions {
        cache_root: Some(cache.to_owned()),
        ..StorageOptions::default()
    }
}

fn instance_id(data: &Path) -> String {
    let text = std::fs::read_to_string(data.join("instance.json")).unwrap();
    let v: serde_json::Value = serde_json::from_str(&text).unwrap();
    v["instance_id"].as_str().unwrap().to_owned()
}

fn data_and_cache() -> (tempfile::TempDir, PathBuf, PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    let data = tmp.path().join("data");
    let cache = tmp.path().join("cache");
    (tmp, data, cache)
}

#[test]
fn a_default_installation_keeps_db_and_derived_under_the_root() {
    let sb = Sandbox::new();
    assert!(sb.data().join("db/index.db").is_file());
    assert!(sb.data().join("derived").is_dir());
}

#[test]
fn a_cache_is_created_under_the_instance_id() {
    let (_tmp, data, cache) = data_and_cache();
    let storage = cached(&cache);
    Instance::init(&data, &with(&storage, 1)).unwrap();
    let id = instance_id(&data);
    assert!(cache.join(&id).join("db/index.db").is_file());
    assert!(cache.join(&id).join("derived").is_dir());
    assert!(!data.join("db").exists());
    assert!(!data.join("derived").exists());

    drop(Instance::open(&data, with(&storage, 2)).unwrap());
    assert!(cache.join(&id).join("db/index.db").is_file());
    assert!(!data.join("db").exists());
    assert!(!data.join("derived").exists());
}

#[test]
fn two_data_directories_in_one_cache_get_two_folders() {
    let tmp = tempfile::tempdir().unwrap();
    let cache = tmp.path().join("cache");
    let storage = cached(&cache);
    let (a, b) = (tmp.path().join("a"), tmp.path().join("b"));
    Instance::init(&a, &with(&storage, 1)).unwrap();
    Instance::init(&b, &with(&storage, 2)).unwrap();
    let (ida, idb) = (instance_id(&a), instance_id(&b));
    assert_ne!(ida, idb);
    assert!(cache.join(&ida).join("db/index.db").is_file());
    assert!(cache.join(&idb).join("db/index.db").is_file());
    let folders = std::fs::read_dir(&cache).unwrap().count();
    assert_eq!(folders, 2);
}

#[test]
fn an_index_in_a_cache_is_read_and_written_there() {
    let (tmp, data, cache) = data_and_cache();
    let storage = cached(&cache);
    Instance::init(&data, &with(&storage, 1)).unwrap();
    let mut writer = Instance::open(&data, with(&storage, 2)).unwrap();
    writer.create_library("family", Some("Family")).unwrap();
    let src = tmp.path().join("src");
    std::fs::create_dir_all(&src).unwrap();
    std::fs::write(src.join("a.jpg"), photo(1)).unwrap();
    writer.import("family", &src).unwrap();

    let viewer = Viewer::beside(&writer).unwrap();
    assert_eq!(viewer.timeline("family", false, None, 10).unwrap().items.len(), 1);
    drop(viewer);
    drop(writer);

    let reader = Instance::open_read_only(&data, with(&storage, 3)).unwrap();
    assert_eq!(reader.status().unwrap().libraries[0].assets, 1);
    drop(reader);

    // Without the cache the same data directory has no index at all.
    let bare = Instance::open_read_only(&data, env(4)).unwrap();
    let report = bare.verify(None, VerifyOptions::default()).unwrap();
    assert!(report.warnings.iter().any(|w| w.kind == "no-index"));
    assert!(!data.join("db").exists());
}

#[test]
fn verify_names_the_index_in_the_cache() {
    let (tmp, data, cache) = data_and_cache();
    let storage = cached(&cache);
    Instance::init(&data, &with(&storage, 1)).unwrap();
    let mut writer = Instance::open(&data, with(&storage, 2)).unwrap();
    writer.create_library("family", Some("Family")).unwrap();
    let src = tmp.path().join("src");
    std::fs::create_dir_all(&src).unwrap();
    std::fs::write(src.join("a.jpg"), photo(1)).unwrap();
    writer.import("family", &src).unwrap();
    drop(writer);

    let db = cache.join(instance_id(&data)).join("db");
    for name in ["index.db", "index.db-wal", "index.db-shm"] {
        let _ = std::fs::remove_file(db.join(name));
    }
    let reader = Instance::open_read_only(&data, with(&storage, 3)).unwrap();
    let report = reader.verify(None, VerifyOptions::default()).unwrap();
    let issue = report.warnings.iter().find(|w| w.kind == "no-index").unwrap();
    assert_eq!(issue.subject, db.join("index.db").display().to_string());
}

fn refused(result: fotela_core::Result<impl Sized>, needle: &str) {
    match result {
        Ok(_) => panic!("expected a refusal naming {needle}"),
        Err(e) => assert!(e.to_string().contains(needle), "{e}"),
    }
}

fn a_data_directory_on(fstype: &str) {
    let (_tmp, data, _cache) = data_and_cache();
    let storage = StorageOptions {
        fstype_data: Some(fstype.into()),
        ..StorageOptions::default()
    };
    refused(Instance::init(&data, &with(&storage, 1)), "FOTELA_CACHE");

    // A data directory that exists already, made on a local disk.
    Instance::init(&data, &env(2)).unwrap();
    refused(Instance::open(&data, with(&storage, 3)), "FOTELA_CACHE");
    refused(Instance::open_read_only(&data, with(&storage, 4)), "FOTELA_CACHE");
}

#[test]
fn a_network_data_directory_without_a_cache_is_refused() {
    a_data_directory_on("nfs");
}

#[test]
fn a_fuse_data_directory_without_a_cache_is_refused() {
    a_data_directory_on("fuse.shfs");
}

#[test]
fn a_cache_on_a_network_filesystem_is_refused_before_the_database_opens() {
    let (_tmp, data, cache) = data_and_cache();
    Instance::init(&data, &env(1)).unwrap();
    let id = instance_id(&data);
    let storage = StorageOptions {
        fstype_cache: Some("nfs".into()),
        ..cached(&cache)
    };
    refused(Instance::open(&data, with(&storage, 2)), "FOTELA_CACHE");
    assert!(!cache.join(&id).join("db/index.db").exists());
}

#[test]
fn a_network_data_directory_with_a_local_cache_opens() {
    let (tmp, data, cache) = data_and_cache();
    let storage = StorageOptions {
        lock: LockChoice::Flock,
        fstype_data: Some("nfs".into()),
        ..cached(&cache)
    };
    Instance::init(&data, &with(&storage, 1)).unwrap();
    let mut writer = Instance::open(&data, with(&storage, 2)).unwrap();
    writer.create_library("family", Some("Family")).unwrap();
    let src = tmp.path().join("src");
    std::fs::create_dir_all(&src).unwrap();
    std::fs::write(src.join("a.jpg"), photo(1)).unwrap();
    writer.import("family", &src).unwrap();
    drop(writer);

    let again = Instance::open(&data, with(&storage, 3)).unwrap();
    assert_eq!(again.status().unwrap().libraries[0].assets, 1);
}

//! The index epoch: a data directory whose index has been kept in more than
//! one place (a cache switched on or off, two caches, two computers) trusts
//! only the index its last writer kept up to date, and rebuilds any other.

use crate::common;

use common::{Sandbox, env, folder_snapshot, photo};
use fotela_core::{Env, Instance, StorageOptions, VerifyOptions, Viewer};
use std::path::{Path, PathBuf};

fn with_cache(cache: &Path, n: u128) -> Env {
    Env {
        storage: StorageOptions {
            cache_root: Some(cache.to_owned()),
            ..StorageOptions::default()
        },
        ..env(n)
    }
}

fn data_epoch(data: &Path) -> PathBuf {
    data.join(".fotela-lock").join("index_epoch")
}

fn cache_epoch(cache_dir: &Path) -> PathBuf {
    cache_dir.join("db").join("index_epoch")
}

fn instance_id(data: &Path) -> String {
    let text = std::fs::read_to_string(data.join("instance.json")).unwrap();
    let v: serde_json::Value = serde_json::from_str(&text).unwrap();
    v["instance_id"].as_str().unwrap().to_owned()
}

type Snapshot = Vec<(String, u64, std::time::SystemTime, Vec<u8>)>;

/// A folder as it is, leaving out what SQLite itself makes when a reader
/// opens an index in WAL mode (its `-wal` and `-shm` files, and so the time
/// of the folder that holds them).
fn without_sqlite_side_files(root: &Path) -> Snapshot {
    let mut all = folder_snapshot(root);
    all.retain(|(name, ..)| !(name.ends_with("db/") || name.ends_with(".db-wal") || name.ends_with(".db-shm")));
    all
}

fn rebuilt(inst: &Instance) -> bool {
    inst.recovery_notes().iter().any(|n| n.starts_with("rebuilding the index"))
}

fn assets(inst: &Instance) -> u64 {
    inst.status().unwrap().libraries[0].assets
}

/// Import `n` new photos, numbered from `first`, into `family`.
fn import(inst: &Instance, src: &Path, first: u32, n: u32) {
    let dir = src.join(format!("batch-{first}"));
    std::fs::create_dir_all(&dir).unwrap();
    for i in first..first + n {
        std::fs::write(dir.join(format!("{i}.jpg")), photo(i)).unwrap();
    }
    inst.import("family", &dir).unwrap();
}

#[test]
fn turning_the_cache_off_after_importing_through_it_rebuilds_the_index_at_the_root() {
    let sb = Sandbox::new();
    let cache = sb.dir.path().join("cache");
    let with = Instance::open(&sb.data(), with_cache(&cache, 20)).unwrap();
    import(&with, &sb.src(), 1, 3);
    assert_eq!(assets(&with), 3);
    drop(with);

    let without = Instance::open(&sb.data(), env(21)).unwrap();
    assert!(rebuilt(&without), "{:?}", without.recovery_notes());
    assert_eq!(assets(&without), 3);
}

#[test]
fn a_reader_of_the_stale_index_refuses_and_changes_nothing() {
    let sb = Sandbox::new();
    let cache = sb.dir.path().join("cache");
    let with = Instance::open(&sb.data(), with_cache(&cache, 20)).unwrap();
    import(&with, &sb.src(), 1, 3);
    drop(with);

    let (data_before, cache_before) = (without_sqlite_side_files(&sb.data()), without_sqlite_side_files(&cache));
    let refused = match Viewer::open(&sb.data(), env(21)) {
        Ok(_) => panic!("a viewer of the stale index was opened"),
        Err(e) => e.to_string(),
    };
    assert!(refused.contains("not the index the last writer"), "{refused}");

    let reader = Instance::open_read_only(&sb.data(), env(22)).unwrap();
    let report = reader.verify(None, VerifyOptions { full: true }).unwrap();
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    let stale = report.warnings.iter().find(|w| w.kind == "index-stale").unwrap();
    assert_eq!(stale.subject, "db/index.db");
    drop(reader);

    assert_eq!(without_sqlite_side_files(&sb.data()), data_before);
    assert_eq!(without_sqlite_side_files(&cache), cache_before);
}

#[test]
fn a_reader_of_the_stale_index_is_warned() {
    let sb = Sandbox::new();
    let cache = sb.dir.path().join("cache");
    drop(Instance::open(&sb.data(), with_cache(&cache, 20)).unwrap());
    let warnings = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let into = warnings.clone();
    let e = Env {
        warn: Box::new(move |m| into.lock().unwrap().push(m.to_owned())),
        ..env(21)
    };
    drop(Instance::open_read_only(&sb.data(), e).unwrap());
    let got = warnings.lock().unwrap().clone();
    assert_eq!(got.len(), 1, "{got:?}");
    assert!(got[0].contains("is stale") && got[0].contains("rebuilds it"), "{got:?}");
}

#[test]
fn two_caches_used_in_turn_each_rebuild_after_the_other() {
    let sb = Sandbox::new();
    let (a, b) = (sb.dir.path().join("cache-a"), sb.dir.path().join("cache-b"));
    let first = Instance::open(&sb.data(), with_cache(&a, 20)).unwrap();
    import(&first, &sb.src(), 1, 1);
    drop(first);
    let second = Instance::open(&sb.data(), with_cache(&b, 21)).unwrap();
    assert!(rebuilt(&second));
    import(&second, &sb.src(), 2, 2);
    drop(second);

    let again = Instance::open(&sb.data(), with_cache(&a, 22)).unwrap();
    assert!(rebuilt(&again), "{:?}", again.recovery_notes());
    assert_eq!(assets(&again), 3);
}

#[test]
fn reopening_with_the_same_index_does_not_rebuild_and_draws_a_new_epoch() {
    let sb = Sandbox::new();
    let cache = sb.dir.path().join("cache");
    let cache_dir = cache.join(instance_id(&sb.data()));
    drop(Instance::open(&sb.data(), with_cache(&cache, 20)).unwrap());
    let first = std::fs::read_to_string(data_epoch(&sb.data())).unwrap();
    assert_eq!(std::fs::read_to_string(cache_epoch(&cache_dir)).unwrap(), first);

    let inst = Instance::open(&sb.data(), with_cache(&cache, 21)).unwrap();
    assert!(!rebuilt(&inst), "{:?}", inst.recovery_notes());
    drop(inst);
    let second = std::fs::read_to_string(data_epoch(&sb.data())).unwrap();
    assert_ne!(second, first);
    assert_eq!(std::fs::read_to_string(cache_epoch(&cache_dir)).unwrap(), second);

    // The same without a cache: the index and its epoch are under the root.
    let inst = Instance::open(&sb.data(), env(22)).unwrap();
    assert!(rebuilt(&inst));
    drop(inst);
    let inst = Instance::open(&sb.data(), env(23)).unwrap();
    assert!(!rebuilt(&inst), "{:?}", inst.recovery_notes());
    drop(inst);
    assert_eq!(
        std::fs::read_to_string(data_epoch(&sb.data())).unwrap(),
        std::fs::read_to_string(cache_epoch(&sb.data())).unwrap()
    );
}

#[test]
fn a_directory_with_neither_epoch_opens_without_a_rebuild() {
    let sb = Sandbox::new();
    let before = sb.open();
    import(&before, &sb.src(), 1, 1);
    drop(before);
    // As a data directory from before epochs existed looks.
    std::fs::remove_file(data_epoch(&sb.data())).unwrap();
    std::fs::remove_file(cache_epoch(&sb.data())).unwrap();
    let inst = sb.open();
    assert!(!rebuilt(&inst), "{:?}", inst.recovery_notes());
    assert_eq!(assets(&inst), 1);
    drop(inst);
    assert!(data_epoch(&sb.data()).is_file());
    assert!(cache_epoch(&sb.data()).is_file());
}

#[test]
fn a_missing_or_different_epoch_on_either_side_forces_a_rebuild() {
    let sb = Sandbox::new();
    for (n, change) in [
        "remove the index's",
        "remove the data directory's",
        "change the index's",
        "change the data directory's",
    ]
    .into_iter()
    .enumerate()
    {
        let (data, cache) = (data_epoch(&sb.data()), cache_epoch(&sb.data()));
        match change {
            "remove the index's" => std::fs::remove_file(cache).unwrap(),
            "remove the data directory's" => std::fs::remove_file(data).unwrap(),
            "change the index's" => std::fs::write(cache, "01J0000000000000000000000\n").unwrap(),
            _ => std::fs::write(data, "01J0000000000000000000000\n").unwrap(),
        }
        let inst = Instance::open(&sb.data(), env(20 + n as u128)).unwrap();
        assert!(rebuilt(&inst), "{change}: {:?}", inst.recovery_notes());
        assert!(
            inst.recovery_notes()
                .iter()
                .any(|n| n.contains("not the index the last writer")),
            "{change}: {:?}",
            inst.recovery_notes()
        );
    }
}

#[test]
fn an_open_that_is_refused_writes_no_epoch() {
    let sb = Sandbox::new();
    let before = std::fs::read(data_epoch(&sb.data())).unwrap();
    let held = sb.open();
    let after_hold = std::fs::read(data_epoch(&sb.data())).unwrap();
    assert_ne!(after_hold, before);
    assert!(Instance::open(&sb.data(), env(50)).is_err());
    assert!(Instance::open_read_only(&sb.data(), env(51)).is_err());
    assert_eq!(std::fs::read(data_epoch(&sb.data())).unwrap(), after_hold);
    drop(held);
}

#[test]
fn a_reader_never_writes_an_epoch() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    Instance::init(&data, &env(1)).unwrap();
    drop(Instance::open_read_only(&data, env(2)).unwrap());
    drop(Viewer::open(&data, env(3)).unwrap());
    assert!(!data_epoch(&data).exists());
    assert!(!cache_epoch(&data).exists());
}

#[test]
fn an_open_whose_recovery_fails_leaves_the_index_untrusted() {
    let sb = Sandbox::new();
    drop(sb.open());
    // An unreadable record of an interrupted merge stops recovery partway.
    let marker = sb.data().join("meta").join(sb.family_folder()).join(".merging");
    std::fs::write(&marker, "not json").unwrap();
    assert!(Instance::open(&sb.data(), env(20)).is_err());
    assert_ne!(
        std::fs::read(data_epoch(&sb.data())).unwrap(),
        std::fs::read(cache_epoch(&sb.data())).unwrap()
    );
    std::fs::remove_file(&marker).unwrap();
    let inst = Instance::open(&sb.data(), env(21)).unwrap();
    assert!(rebuilt(&inst), "{:?}", inst.recovery_notes());
}

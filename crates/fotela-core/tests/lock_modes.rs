//! How a data directory is kept to one writer: which lock mode a place gets,
//! the file that records it, and the check that a network mount behaves.

use crate::common;

use common::{Sandbox, env, folder_snapshot};
use fotela_core::{Env, Instance, LockChoice, StorageOptions};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

type Warnings = Arc<Mutex<Vec<String>>>;

/// An environment for a data directory that claims to be on `fstype`, with a local cache next to it.
fn on(fstype: &str, lock: LockChoice, cache: &Path, n: u128) -> (Env, Warnings) {
    let sink: Warnings = Arc::default();
    let into = sink.clone();
    let env = Env {
        storage: StorageOptions {
            lock,
            cache_root: Some(cache.to_owned()),
            fstype_data: Some(fstype.to_owned()),
            ..StorageOptions::default()
        },
        warn: Box::new(move |m| into.lock().unwrap().push(m.to_owned())),
        ..env(n)
    };
    (env, sink)
}

fn locking(lock: LockChoice, n: u128) -> (Env, Warnings) {
    let sink: Warnings = Arc::default();
    let into = sink.clone();
    let env = Env {
        storage: StorageOptions {
            lock,
            ..StorageOptions::default()
        },
        warn: Box::new(move |m| into.lock().unwrap().push(m.to_owned())),
        ..env(n)
    };
    (env, sink)
}

/// An initialised data directory that has never been opened for writing.
struct Fresh(tempfile::TempDir);

impl Fresh {
    fn new() -> Self {
        let this = Fresh(tempfile::tempdir().unwrap());
        Instance::init(&this.data(), &env(1)).unwrap();
        this
    }
    fn data(&self) -> PathBuf {
        self.0.path().join("data")
    }
}

fn cache_of<T: HasRoot>(sb: &T) -> PathBuf {
    sb.root().join("cache")
}

fn mode_file<T: HasRoot>(sb: &T) -> PathBuf {
    sb.data().join(".fotela-lock").join("mode")
}

trait HasRoot {
    fn root(&self) -> &Path;
    fn data(&self) -> PathBuf;
}

impl HasRoot for Fresh {
    fn root(&self) -> &Path {
        self.0.path()
    }
    fn data(&self) -> PathBuf {
        Fresh::data(self)
    }
}

impl HasRoot for Sandbox {
    fn root(&self) -> &Path {
        self.dir.path()
    }
    fn data(&self) -> PathBuf {
        Sandbox::data(self)
    }
}

fn refusal(result: fotela_core::Result<Instance>) -> String {
    match result {
        Ok(_) => panic!("the open was expected to be refused"),
        Err(e) => e.to_string(),
    }
}

fn probe_files(root: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut stack = vec![root.to_owned()];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).unwrap() {
            let entry = entry.unwrap();
            if entry.file_name().to_string_lossy().starts_with(".fotela-probe-") {
                found.push(entry.path());
            }
            if entry.file_type().unwrap().is_dir() {
                stack.push(entry.path());
            }
        }
    }
    found
}

fn checked(inst: &Instance) -> bool {
    inst.recovery_notes()
        .iter()
        .any(|n| n.contains("checked how the file system behaves"))
}

#[test]
fn a_local_disk_keeps_one_flock_and_records_the_mode() {
    let sb = Sandbox::new();
    let first = sb.open();
    let mut names: Vec<String> = std::fs::read_dir(sb.data().join(".fotela-lock"))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    assert_eq!(names, vec!["index_epoch".to_owned(), "mode".to_owned()]);
    assert_eq!(std::fs::read_to_string(mode_file(&sb)).unwrap(), "flock\n");

    let second = refusal(Instance::open(&sb.data(), env(50)));
    assert!(second.contains("is in use by another fotela process"), "{second}");
    drop(first);

    let all = common::list(&sb.data());
    assert!(!all.iter().any(|n| n.contains("lease")), "{all:?}");
}

#[test]
fn a_local_disk_runs_no_probe() {
    let sb = Sandbox::new();
    let inst = sb.open();
    assert!(!checked(&inst), "{:?}", inst.recovery_notes());
    assert!(probe_files(&sb.data()).is_empty());
}

#[test]
fn auto_on_a_network_mount_picks_lease() {
    let sb = Fresh::new();
    let (e, warnings) = on("nfs", LockChoice::Auto, &cache_of(&sb), 20);
    let inst = Instance::open(&sb.data(), e).unwrap();
    assert!(inst.lease().is_some());
    assert_eq!(std::fs::read_to_string(mode_file(&sb)).unwrap(), "lease\n");
    assert!(sb.data().join(".fotela-lock/lease.1").is_file());
    assert!(warnings.lock().unwrap().is_empty(), "{:?}", warnings.lock().unwrap());
}

#[test]
fn auto_on_a_fuse_mount_is_refused() {
    let sb = Fresh::new();
    let (e, _) = on("fuse.shfs", LockChoice::Auto, &cache_of(&sb), 20);
    let msg = refusal(Instance::open(&sb.data(), e));
    assert!(msg.contains("FUSE"), "{msg}");
    assert!(!mode_file(&sb).exists());
}

#[test]
fn auto_on_an_unknown_network_type_is_refused() {
    let sb = Fresh::new();
    let (e, _) = on("afpfs", LockChoice::Auto, &cache_of(&sb), 20);
    let msg = refusal(Instance::open(&sb.data(), e));
    assert!(msg.contains("afpfs"), "{msg}");
    assert!(msg.contains("FOTELA_LOCK"), "{msg}");
    assert!(!mode_file(&sb).exists());
}

#[test]
fn an_explicit_flock_on_a_network_mount_warns() {
    let sb = Sandbox::new();
    let (e, warnings) = on("nfs", LockChoice::Flock, &cache_of(&sb), 20);
    let inst = Instance::open(&sb.data(), e).unwrap();
    let got = warnings.lock().unwrap().clone();
    assert_eq!(
        got.iter().filter(|w| w.contains("nfs") && w.contains("flock")).count(),
        1,
        "{got:?}"
    );
    assert_eq!(std::fs::read_to_string(mode_file(&sb)).unwrap(), "flock\n");
    drop(inst);
}

#[test]
fn the_probe_runs_off_a_local_disk_and_leaves_nothing_behind() {
    let sb = Sandbox::new();
    let (e, _) = on("nfs", LockChoice::Flock, &cache_of(&sb), 20);
    let inst = Instance::open(&sb.data(), e).unwrap();
    assert!(checked(&inst), "{:?}", inst.recovery_notes());
    assert!(probe_files(&sb.data()).is_empty());
}

#[test]
fn the_probe_never_touches_an_external_library() {
    let sb = Sandbox::with_external();
    std::fs::write(sb.external().join("a.jpg"), common::photo(1)).unwrap();
    let before = folder_snapshot(&sb.external());
    let (e, _) = on("nfs", LockChoice::Flock, &cache_of(&sb), 20);
    let inst = Instance::open(&sb.data(), e).unwrap();
    assert!(checked(&inst));
    drop(inst);
    assert_eq!(folder_snapshot(&sb.external()), before);
}

#[test]
fn a_read_only_open_runs_no_probe() {
    let sb = Sandbox::new();
    let (e, _) = on("nfs", LockChoice::Flock, &cache_of(&sb), 20);
    drop(Instance::open(&sb.data(), e).unwrap());
    // A probe removes its own files, but creating them moves the folders'
    // modification times: a data root that is exactly as it was saw none.
    let before = folder_snapshot(&sb.data());
    let (e, _) = on("nfs", LockChoice::Flock, &cache_of(&sb), 21);
    let inst = Instance::open_read_only(&sb.data(), e).unwrap();
    assert!(!checked(&inst), "{:?}", inst.recovery_notes());
    drop(inst);
    assert_eq!(folder_snapshot(&sb.data()), before);
}

#[test]
fn none_warns_at_every_start() {
    let sb = Fresh::new();
    for n in [20, 21] {
        let (e, warnings) = locking(LockChoice::None, n);
        drop(Instance::open(&sb.data(), e).unwrap());
        let got = warnings.lock().unwrap().clone();
        assert_eq!(got.iter().filter(|w| w.contains("FOTELA_LOCK=none")).count(), 1, "{got:?}");
    }
    assert_eq!(std::fs::read_to_string(mode_file(&sb)).unwrap(), "none\n");
}

#[test]
fn a_recorded_mode_is_not_replaced() {
    let sb = Sandbox::new();
    drop(sb.open());
    let (e, _) = locking(LockChoice::None, 20);
    let msg = refusal(Instance::open(&sb.data(), e));
    assert!(msg.contains("flock"), "{msg}");
    assert!(msg.contains(&mode_file(&sb).display().to_string()), "{msg}");
    assert_eq!(std::fs::read_to_string(mode_file(&sb)).unwrap(), "flock\n");
}

#[test]
fn auto_that_resolves_differently_is_refused_and_leaves_the_file() {
    let sb = Fresh::new();
    std::fs::create_dir_all(mode_file(&sb).parent().unwrap()).unwrap();
    std::fs::write(mode_file(&sb), "lease\n").unwrap();
    let msg = refusal(Instance::open(&sb.data(), env(20)));
    assert!(msg.contains("remove that file while nothing runs"), "{msg}");
    assert_eq!(std::fs::read_to_string(mode_file(&sb)).unwrap(), "lease\n");
}

#[test]
fn a_reader_never_writes_the_mode_file() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    Instance::init(&data, &env(1)).unwrap();
    drop(Instance::open_read_only(&data, env(2)).unwrap());
    assert!(!data.join(".fotela-lock").join("mode").exists());
}

#[test]
fn a_mode_file_with_other_text_is_refused() {
    let sb = Sandbox::new();
    std::fs::create_dir_all(mode_file(&sb).parent().unwrap()).unwrap();
    std::fs::write(mode_file(&sb), "banana\n").unwrap();
    let msg = refusal(Instance::open(&sb.data(), env(20)));
    assert!(msg.contains(&mode_file(&sb).display().to_string()), "{msg}");
    assert!(msg.contains("not a lock mode"), "{msg}");
}

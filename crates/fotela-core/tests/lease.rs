//! Lease mode, in one process: a data directory that says it is on NFS
//! (`FOTELA_DEBUG_FSTYPE`), with a local cache. Who may open it, when the
//! index is rebuilt after a takeover, and what a process that lost its lease
//! still writes. The lease lifetime is shortened to a fraction of a second.

use crate::common;

use common::{env, photo};
use fotela_core::watch::Entry;
use fotela_core::watch::remove::{Removal, remove_sources};
use fotela_core::{Env, FileOutcome, Instance, LockChoice, StorageOptions};
use fotela_protocol::Op;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

// Short, but not so short that a busy CI machine misses a heartbeat: at 600 ms a
// hosted macOS runner took 305 ms where a third of the lifetime was allowed.
const TTL_MS: u64 = 2000;
const TTL: Duration = Duration::from_millis(TTL_MS);

struct Nfs {
    dir: tempfile::TempDir,
    opens: std::cell::Cell<u128>,
    notices: Arc<Mutex<Vec<String>>>,
}

impl Nfs {
    /// An initialised data directory "on NFS" with one library, `family`,
    /// created through cache `a`.
    fn new() -> Self {
        let this = Self {
            dir: tempfile::tempdir().unwrap(),
            opens: std::cell::Cell::new(1),
            notices: Arc::default(),
        };
        Instance::init(&this.data(), &this.env("a")).unwrap();
        this.open("a").create_library("family", Some("Family")).unwrap();
        this
    }
    fn data(&self) -> PathBuf {
        self.dir.path().join("data")
    }
    fn cache(&self, name: &str) -> PathBuf {
        self.dir.path().join(format!("cache-{name}"))
    }
    /// The instance's folder in cache `name`.
    fn cache_dir(&self, name: &str) -> PathBuf {
        let doc: serde_json::Value = serde_json::from_slice(&std::fs::read(self.data().join("instance.json")).unwrap()).unwrap();
        self.cache(name).join(doc["instance_id"].as_str().unwrap())
    }
    fn env(&self, cache: &str) -> Env {
        let n = self.opens.get();
        self.opens.set(n + 1);
        let mut e = env(n);
        e.storage = StorageOptions {
            lock: LockChoice::Auto,
            cache_root: Some(self.cache(cache)),
            fstype_data: Some("nfs".into()),
            ..StorageOptions::default()
        };
        e.tuning.lease_ttl_ms = TTL_MS;
        e.warn = Box::new(|_| {});
        let notices = self.notices.clone();
        e.notice = Box::new(move |m| notices.lock().unwrap().push(m.to_owned()));
        e
    }
    fn open(&self, cache: &str) -> Instance {
        Instance::open(&self.data(), self.env(cache)).unwrap()
    }
    fn try_open(&self, cache: &str) -> fotela_core::Result<Instance> {
        Instance::open(&self.data(), self.env(cache))
    }
    fn read(&self, cache: &str) -> fotela_core::Result<Instance> {
        Instance::open_read_only(&self.data(), self.env(cache))
    }
    fn lock_dir(&self) -> PathBuf {
        self.data().join(".fotela-lock")
    }
    fn epochs(&self) -> Vec<u64> {
        fotela_store::lock_state::lease_epochs(&self.data()).unwrap()
    }
    fn record(&self, epoch: u64) -> serde_json::Value {
        serde_json::from_slice(&std::fs::read(self.lock_dir().join(format!("lease.{epoch}"))).unwrap()).unwrap()
    }
    fn newest(&self) -> serde_json::Value {
        self.record(*self.epochs().last().unwrap())
    }
}

fn rebuilt(inst: &Instance) -> bool {
    inst.recovery_notes().iter().any(|n| n.starts_with("rebuilding the index"))
}

fn refusal(result: fotela_core::Result<Instance>) -> String {
    match result {
        Ok(_) => panic!("the open was expected to be refused"),
        Err(e) => e.to_string(),
    }
}

fn until(what: &str, limit: Duration, done: impl Fn() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < limit, "{what} did not happen within {limit:?}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn auto_on_a_network_mount_picks_lease() {
    let nfs = Nfs::new();
    assert_eq!(std::fs::read_to_string(nfs.lock_dir().join("mode")).unwrap(), "lease\n");
    // `init` takes no lock; the open that created the library took epoch 1.
    assert_eq!(nfs.epochs(), vec![1]);
    let record = nfs.record(1);
    assert_eq!(record["kind"], "writer");
    assert_eq!(record["index_epoch"], 1, "{record}");
    assert_eq!(record["released"], true, "dropping the instance released it");
    assert_eq!(
        std::fs::read_to_string(nfs.cache_dir("a").join("db/lease_epoch")).unwrap(),
        "1\n"
    );
    let inst = nfs.open("a");
    assert_eq!(nfs.newest()["released"], false, "held while open");
    assert!(inst.lease().is_some());
}

#[test]
fn a_restart_on_one_host_does_not_rebuild() {
    let nfs = Nfs::new();
    assert!(!rebuilt(&nfs.open("a")));
    assert!(!rebuilt(&nfs.open("a")));
}

#[test]
fn a_second_cache_rebuilds_once() {
    let nfs = Nfs::new();
    assert!(rebuilt(&nfs.open("b")), "another computer's empty cache");
    assert!(!rebuilt(&nfs.open("b")));
    assert!(rebuilt(&nfs.open("a")), "the first cache is behind now");
}

#[test]
fn the_lease_epoch_alone_forces_a_rebuild() {
    // Without the data directory's own index epoch (both files gone counts
    // as the same), the lease record still tells the two indexes apart.
    let nfs = Nfs::new();
    drop(nfs.open("b"));
    for gone in [nfs.lock_dir().join("index_epoch"), nfs.cache_dir("a").join("db/index_epoch")] {
        std::fs::remove_file(gone).unwrap();
    }
    assert!(rebuilt(&nfs.open("a")));
}

#[test]
fn a_crash_during_recovery_rebuilds_on_the_next_open() {
    // A writer that died right after creating its record (before writing it)
    // leaves an empty newest record: taken over after one lifetime, not
    // sooner, and the index is rebuilt since nobody says which one is current.
    let nfs = Nfs::new();
    fotela_store::lock_state::create_lease(&nfs.data(), 2, false).unwrap();
    let start = Instant::now();
    let inst = nfs.open("a");
    assert!(start.elapsed() >= TTL, "{:?}", start.elapsed());
    assert!(rebuilt(&inst));
    assert_eq!(nfs.epochs(), vec![1, 2, 3]);
    let notices = nfs.notices.lock().unwrap();
    assert!(
        notices
            .iter()
            .any(|n| n.starts_with("waiting up to 1 s to see whether the holder of lease record 2")),
        "{notices:?}"
    );
}

#[test]
fn a_restored_snapshot_rebuilds() {
    let nfs = Nfs::new();
    let snapshot = nfs.dir.path().join("snapshot");
    std::fs::create_dir(&snapshot).unwrap();
    for e in std::fs::read_dir(nfs.lock_dir()).unwrap() {
        let e = e.unwrap();
        std::fs::copy(e.path(), snapshot.join(e.file_name())).unwrap();
    }
    drop(nfs.open("a"));
    std::fs::remove_dir_all(nfs.lock_dir()).unwrap();
    std::fs::rename(&snapshot, nfs.lock_dir()).unwrap();
    assert!(rebuilt(&nfs.open("a")), "the cache is newer than the restored lock directory");
}

#[test]
fn a_reader_between_two_writers_causes_no_rebuild() {
    let nfs = Nfs::new();
    let reader = nfs.read("a").unwrap();
    let record = nfs.newest();
    assert_eq!(record["kind"], "reader");
    assert_eq!(record["index_epoch"], 1, "carried forward");
    drop(reader);
    assert_eq!(nfs.newest()["released"], true);
    assert!(!rebuilt(&nfs.open("a")));
    // A reader writes no epoch beside the index.
    assert_eq!(
        std::fs::read_to_string(nfs.cache_dir("a").join("db/lease_epoch")).unwrap(),
        "3\n"
    );
}

#[test]
fn a_reader_with_a_stale_epoch_refuses() {
    let nfs = Nfs::new();
    let msg = refusal(nfs.read("b"));
    assert!(msg.contains("is stale") && msg.contains("run a command that writes"), "{msg}");
    assert!(!nfs.cache_dir("b").join("db/lease_epoch").exists());
    assert_eq!(nfs.newest()["released"], true, "the refused reader released its lease");
}

#[test]
fn a_reader_is_refused_while_a_writer_holds_the_lease() {
    let nfs = Nfs::new();
    let _writer = nfs.open("a");
    let start = Instant::now();
    let msg = refusal(nfs.read("a"));
    assert!(
        start.elapsed() < Duration::from_secs(1),
        "the flock refuses at once on one host"
    );
    assert!(msg.contains("is in use by `fotela` on "), "{msg}");
    assert!(msg.contains(&format!("(process {}, started ", std::process::id())), "{msg}");
}

#[test]
fn a_writer_is_refused_while_a_reader_holds_the_lease() {
    let nfs = Nfs::new();
    let _reader = nfs.read("a").unwrap();
    let msg = refusal(nfs.try_open("a"));
    assert!(
        msg.contains("is in use by `fotela` on ") && msg.contains(", reading)"),
        "{msg}"
    );
}

#[test]
fn two_readers_exclude_each_other() {
    let nfs = Nfs::new();
    let _first = nfs.read("a").unwrap();
    // A shared flock lets the second in; the lease does not: the first
    // reader's heartbeat changes its record within a third of the lifetime.
    let start = Instant::now();
    let msg = refusal(nfs.read("a"));
    assert!(start.elapsed() < TTL / 2, "{:?}", start.elapsed());
    assert!(msg.contains(", reading)"), "{msg}");
}

/// Take the lease away from `inst` as another computer would: a higher epoch.
fn take_over(nfs: &Nfs, inst: &Instance) {
    let next = nfs.epochs().last().unwrap() + 1;
    fotela_store::lock_state::create_lease(&nfs.data(), next, false).unwrap();
    let lease = inst.lease().unwrap();
    until("the loss of the lease", TTL, || lease.lost().is_some());
}

#[test]
fn a_tag_is_refused_after_a_takeover_and_nothing_changes() {
    let nfs = Nfs::new();
    let src = nfs.dir.path().join("src");
    std::fs::create_dir_all(&src).unwrap();
    std::fs::write(src.join("a.jpg"), photo(1)).unwrap();
    let inst = nfs.open("a");
    inst.import("family", &src).unwrap();
    let before = inst.status().unwrap();
    let asset = inst.dump().unwrap();
    take_over(&nfs, &inst);
    let lost = inst.lease().unwrap().lost().unwrap();
    assert!(lost.contains("lost its lease") && lost.contains("fotela verify"), "{lost}");
    let asset_id = common::list(&nfs.data().join("meta/family/assets"))
        .iter()
        .map(|rel| {
            let bytes = std::fs::read(nfs.data().join("meta/family/assets").join(rel)).unwrap();
            serde_json::from_slice::<serde_json::Value>(&bytes).unwrap()["asset_id"]
                .as_str()
                .unwrap()
                .to_owned()
        })
        .next()
        .unwrap();
    let tag = Op::TagAdd {
        assets: vec![asset_id],
        tag: "late".into(),
    };
    let err = inst.submit("family", tag, None, "test").unwrap_err().to_string();
    assert!(err.contains("lost its lease"), "{err}");
    assert_eq!(
        inst.status().unwrap().libraries[0].journal_seq,
        before.libraries[0].journal_seq
    );
    assert_eq!(inst.dump().unwrap(), asset, "the index is unchanged");
    // A lost lease is not released: the record of whoever took over counts.
    drop(inst);
    assert_eq!(nfs.record(2)["released"], false);
}

#[test]
fn a_lost_lease_keeps_a_watched_source_file() {
    let nfs = Nfs::new();
    let phone = nfs.dir.path().join("phone");
    std::fs::create_dir_all(&phone).unwrap();
    std::fs::write(phone.join("a.jpg"), photo(2)).unwrap();
    let inst = nfs.open("a");
    let lib = inst.library("family").unwrap().library_id.clone();
    let files = inst.import_units(&lib, vec![vec![phone.join("a.jpg")]]).unwrap();
    assert_eq!(files[0].outcome, FileOutcome::Imported);
    let meta = std::fs::metadata(phone.join("a.jpg")).unwrap();
    let listed = Entry {
        path: "a.jpg".into(),
        size: meta.len(),
        modified_ns: meta
            .modified()
            .unwrap()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos() as i64,
    };
    take_over(&nfs, &inst);
    let removed = remove_sources(&inst, &lib, &phone, &[(listed, files[0].content_hash.clone().unwrap())]).unwrap();
    assert!(
        matches!(&removed[0], Removal::Kept(why) if why.starts_with("skipped")),
        "{removed:?}"
    );
    assert!(phone.join("a.jpg").exists());
}

#[test]
fn a_local_disk_takes_no_lease() {
    let sb = common::Sandbox::new();
    let inst = sb.open();
    assert!(inst.lease().is_none());
    assert!(!sb.data().join(".fotela-lock/lease.1").exists());
    let lock: Vec<_> = std::fs::read_dir(sb.data().join(".fotela-lock"))
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    assert!(lock.iter().all(|n| n == "mode" || n == "index_epoch"), "{lock:?}");
}

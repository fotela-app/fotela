//! Lease mode on a real NFS mount (OpenSpec `lockless-filesystems` task 8.1).
//!
//! These need a folder on an NFS mount, which `scripts/test-nfs.sh` makes on
//! localhost (Linux, root) and passes as `FOTELA_TEST_NFS_DIR`, with
//! `FOTELA_TEST_NFS=works`. `FOTELA_TEST_NFS_DIR_B` may name the same folder
//! through a second mount of the export (`nosharecache`, so with caches of its
//! own), standing in for a second computer. Without `FOTELA_TEST_NFS` every
//! test says it exercised nothing; with it, a folder that is not on NFS fails.
//!
//! Nothing here pretends: no `FOTELA_DEBUG_FSTYPE`, so the file system is
//! classified by `statfs` and `FOTELA_LOCK=auto` must pick the lease itself.
//!
//! Linux only, like the script: elsewhere there is no mount to run them on.
#![cfg(target_os = "linux")]

use crate::common;

use common::Server;
use fotela_media::testkit::{JpegSpec, jpeg};
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

/// The folder on the mount, and the same folder through the second mount if
/// there is one; `None` (and a line saying so) when the test cannot run.
fn mounts() -> Option<(PathBuf, Option<PathBuf>)> {
    match std::env::var("FOTELA_TEST_NFS").ok().as_deref() {
        None | Some("") => {
            eprintln!("NOT TESTED: no NFS mount (scripts/test-nfs.sh runs these on one)");
            None
        }
        Some("works") => {
            let a = PathBuf::from(std::env::var("FOTELA_TEST_NFS_DIR").expect("FOTELA_TEST_NFS_DIR names the folder"));
            assert!(on_nfs(&a), "{} is not on an NFS mount", a.display());
            let b = std::env::var("FOTELA_TEST_NFS_DIR_B")
                .ok()
                .filter(|v| !v.is_empty())
                .map(PathBuf::from);
            if let Some(b) = &b {
                assert!(on_nfs(b), "{} is not on an NFS mount", b.display());
            }
            Some((a, b))
        }
        Some(other) => panic!("FOTELA_TEST_NFS={other:?}: expected works"),
    }
}

/// Whether the mount `dir` is on, by the longest matching mount point in
/// `/proc/mounts`, is NFS.
fn on_nfs(dir: &Path) -> bool {
    let Ok(dir) = std::fs::canonicalize(dir) else { return false };
    let Ok(mounts) = std::fs::read_to_string("/proc/mounts") else {
        return false;
    };
    mounts
        .lines()
        .filter_map(|line| {
            let mut f = line.split_whitespace();
            let (_, at, kind) = (f.next()?, f.next()?, f.next()?);
            dir.starts_with(at).then(|| (at.len(), kind.to_owned()))
        })
        .max()
        .is_some_and(|(_, kind)| kind.starts_with("nfs"))
}

/// A data directory in a fresh folder on the mount, with its cache on the local disk.
struct OnNfs {
    /// The data directory as the first "computer" sees it ...
    data: PathBuf,
    /// ... and as the second does (the same path when there is one mount).
    data_b: PathBuf,
    local: tempfile::TempDir,
    ttl_ms: u64,
}

struct Run {
    code: i32,
    stdout: String,
    stderr: String,
}

impl OnNfs {
    fn new(ttl_ms: u64) -> Option<Self> {
        let (a, b) = mounts()?;
        let name = format!("fotela-nfs-{}-{}", std::process::id(), unique());
        let this = Self {
            data: a.join(&name),
            data_b: b.unwrap_or(a).join(&name),
            local: tempfile::tempdir().unwrap(),
            ttl_ms,
        };
        let init = this.run(&["init", this.data.to_str().unwrap()]);
        assert_eq!(init.code, 0, "{}", init.stderr);
        let created = this.run(&["library", "create", "family"]);
        assert_eq!(created.code, 0, "{}", created.stderr);
        for n in 0..4u32 {
            let date = format!("2019:06:{:02} 08:00:00", 1 + n);
            let bytes = jpeg(&JpegSpec {
                date_time_original: Some(&date),
                payload: format!("photo {n}").as_bytes(),
                ..Default::default()
            });
            std::fs::create_dir_all(this.src()).unwrap();
            std::fs::write(this.src().join(format!("p{n}.jpg")), bytes).unwrap();
        }
        Some(this)
    }
    fn src(&self) -> PathBuf {
        self.local.path().join("src")
    }
    /// A command against the data directory through the first mount and its own cache.
    fn command(&self, args: &[&str]) -> Command {
        self.command_on(&self.data, "cache", args)
    }
    /// The same through the second mount, with another cache: another computer.
    fn command_b(&self, args: &[&str]) -> Command {
        self.command_on(&self.data_b, "cache-b", args)
    }
    fn command_on(&self, data: &Path, cache: &str, args: &[&str]) -> Command {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_fotela"));
        cmd.args(args)
            .env("FOTELA_DATA", data)
            .env("FOTELA_CACHE", self.local.path().join(cache))
            .env(
                "FOTELA_DEBUG_TUNING",
                format!("password_memory_kib=64,password_passes=1,lease_ttl_ms={}", self.ttl_ms),
            )
            .env_remove("FOTELA_LOCK")
            .env_remove("FOTELA_DEBUG_FSTYPE")
            .env_remove("FOTELA_FAILPOINT");
        cmd
    }
    fn run(&self, args: &[&str]) -> Run {
        finish(self.command(args).output().unwrap())
    }
    fn run_b(&self, args: &[&str]) -> Run {
        finish(self.command_b(args).output().unwrap())
    }
    fn import(&self) -> Run {
        self.run(&["import", self.src().to_str().unwrap(), "--library", "family"])
    }
    /// `serve` on a free port, once it has said where.
    fn serve(&self) -> Server {
        let mut child = self
            .command(&["serve", "--port", "0", "--json"])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut out = BufReader::new(child.stdout.take().unwrap());
        let mut announced = String::new();
        while !announced.trim_end().ends_with('}') {
            if out.read_line(&mut announced).unwrap() == 0 {
                panic!(
                    "the server exited before announcing itself: {announced}{}",
                    stderr_of(&mut child)
                );
            }
        }
        let url = serde_json::from_str::<serde_json::Value>(&announced).unwrap()["url"]
            .as_str()
            .unwrap()
            .to_owned();
        Server {
            child,
            addr: url.strip_prefix("http://").unwrap().to_owned(),
            lock: self.data.join("LOCK"),
        }
    }
    fn newest(&self) -> serde_json::Value {
        let lock = self.data.join(".fotela-lock");
        let n = std::fs::read_dir(&lock)
            .unwrap()
            .filter_map(|e| e.unwrap().file_name().to_str()?.strip_prefix("lease.")?.parse::<u64>().ok())
            .max()
            .unwrap();
        serde_json::from_slice(&std::fs::read(lock.join(format!("lease.{n}"))).unwrap()).unwrap()
    }
}

impl Drop for OnNfs {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.data);
    }
}

fn unique() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    N.fetch_add(1, Ordering::SeqCst)
}

fn finish(out: std::process::Output) -> Run {
    Run {
        code: out.status.code().unwrap_or(-1),
        stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
    }
}

fn stderr_of(child: &mut Child) -> String {
    let mut err = String::new();
    if let Some(mut e) = child.stderr.take() {
        let _ = e.read_to_string(&mut err);
    }
    err
}

fn exited(child: &mut Child, limit: Duration) -> Option<ExitStatus> {
    let start = Instant::now();
    loop {
        if let Some(status) = child.try_wait().unwrap() {
            return Some(status);
        }
        if start.elapsed() > limit {
            return None;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Stop a server so that it releases its lease (SIGTERM); dropping the
/// `Server` kills it, and the next open then waits a whole lifetime.
fn stop(mut server: Server) {
    let sent = Command::new("kill")
        .args(["-s", "TERM", &server.child.id().to_string()])
        .status()
        .is_ok_and(|s| s.success());
    if sent && exited(&mut server.child, Duration::from_secs(10)).is_some() {
        return;
    }
    drop(server);
}

#[test]
fn a_library_on_a_leased_nfs_directory_imports_and_serves() {
    let Some(nfs) = OnNfs::new(60_000) else { return };
    // statfs said NFS, so auto chose the lease without being told.
    assert_eq!(
        std::fs::read_to_string(nfs.data.join(".fotela-lock/mode")).unwrap(),
        "lease\n"
    );
    let imported = nfs.import();
    assert_eq!(imported.code, 0, "{}", imported.stderr);
    // The open checked the mount (create, flush, rename, flush a folder).
    assert!(
        imported.stderr.contains("checked how the file system behaves"),
        "{}",
        imported.stderr
    );
    let server = nfs.serve();
    let page = server.get("/api/v1/libraries/family/timeline?limit=10").json();
    assert_eq!(page["items"].as_array().unwrap().len(), 4, "{page}");
    let first = page["items"][0]["id"].as_str().unwrap().to_owned();
    let original = server.get(&format!("/o/{first}"));
    assert_eq!(original.status, 200);
    assert!(original.body.starts_with(&[0xFF, 0xD8]), "the original is a JPEG");
    assert_eq!(nfs.newest()["owner"]["command"], "serve");
    stop(server);
    let verify = nfs.run(&["verify", "--full"]);
    assert_eq!(verify.code, 0, "{}{}", verify.stdout, verify.stderr);
}

#[test]
fn a_second_serve_on_nfs_is_refused_and_names_the_first() {
    // A lifetime of 3 s: a heartbeat every second.
    let Some(nfs) = OnNfs::new(3000) else { return };
    let server = nfs.serve();
    let pid = server.child.id();
    for (mount, b) in [("the same mount", false), ("the other mount", true)] {
        let start = Instant::now();
        let second = if b {
            nfs.run_b(&["serve", "--port", "0"])
        } else {
            nfs.run(&["serve", "--port", "0"])
        };
        let took = start.elapsed();
        eprintln!("refused through {mount} after {took:?}");
        assert_eq!(second.code, 2, "{}", second.stderr);
        // Through the same mount the flock refuses at once. Through the
        // other one (its own superblock, in the same kernel) it does not
        // (measured 2026-11-30), so the lease refuses: within one heartbeat.
        let limit = if b {
            Duration::from_millis(1000 + 700)
        } else {
            Duration::from_millis(250 + 700)
        };
        assert!(took < limit, "through {mount}: {took:?}");
        assert!(second.stderr.contains("is in use by `fotela serve` on "), "{}", second.stderr);
        assert!(
            second.stderr.contains(&format!("(process {pid}, started ")),
            "{}",
            second.stderr
        );
    }
}

#[test]
fn a_killed_server_on_nfs_is_taken_over_through_the_other_mount_after_one_lifetime() {
    let Some(nfs) = OnNfs::new(3000) else { return };
    let imported = nfs.import();
    assert_eq!(imported.code, 0, "{}", imported.stderr);
    let mut server = nfs.serve();
    let _ = server.child.kill();
    let _ = server.child.wait();
    assert_eq!(nfs.newest()["released"], false);
    // The other "computer": its own mount and its own, empty cache.
    let start = Instant::now();
    let status = nfs.run_b(&["status", "--json"]);
    let took = start.elapsed();
    // A reader may not trust an index it never saw: it refuses ...
    assert_eq!(status.code, 2, "{}", status.stderr);
    assert!(status.stderr.contains("is stale"), "{}", status.stderr);
    assert!(took >= Duration::from_millis(3000), "not before one lifetime: {took:?}");
    // ... and a writer takes over and rebuilds the index from the truth.
    let repaired = nfs.run_b(&["repair"]);
    assert_eq!(repaired.code, 0, "{}", repaired.stderr);
    assert!(repaired.stderr.contains("rebuilding the index"), "{}", repaired.stderr);
    let status = nfs.run_b(&["status", "--json"]);
    assert_eq!(status.code, 0, "{}", status.stderr);
    let report: serde_json::Value = serde_json::from_str(&status.stdout).unwrap();
    assert_eq!(report["libraries"][0]["assets"], 4, "{report}");
}

#[test]
fn a_sigterm_on_nfs_releases_the_lease_and_a_restart_is_quick() {
    let Some(nfs) = OnNfs::new(60_000) else { return };
    let mut server = nfs.serve();
    let ok = Command::new("kill")
        .args(["-s", "TERM", &server.child.id().to_string()])
        .status()
        .unwrap()
        .success();
    assert!(ok);
    let status = exited(&mut server.child, Duration::from_secs(10)).expect("the server stops");
    assert_eq!(status.code(), Some(0), "{}", stderr_of(&mut server.child));
    assert_eq!(nfs.newest()["released"], true);
    let start = Instant::now();
    let again = nfs.serve();
    assert!(start.elapsed() < Duration::from_secs(5), "{:?}", start.elapsed());
    drop(again);
}

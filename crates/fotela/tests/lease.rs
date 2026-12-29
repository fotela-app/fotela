//! Lease mode through the real binary: a data directory that says it is on
//! NFS (`FOTELA_DEBUG_FSTYPE`), with a local cache. Who is refused and how,
//! what a server does when its lease is taken, a takeover after a crash, and
//! what Ctrl-C and SIGTERM release.

use crate::common;

use fotela_media::testkit::{JpegSpec, jpeg};
use std::io::{BufRead, BufReader, Read};
use std::path::PathBuf;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

struct Leased {
    dir: tempfile::TempDir,
    ttl_ms: Option<u64>,
    /// `FOTELA_DEBUG_FSTYPE`: NFS, and with `flock=none` no `flock` either,
    /// as another computer sees it: only the lease keeps processes apart.
    fstype: &'static str,
}

struct Run {
    code: i32,
    stderr: String,
}

impl Leased {
    /// A data directory "on NFS" with one library, `family`, and four photos
    /// to import in `src/`. `ttl_ms`: the lease lifetime (the real one when `None`).
    fn new(ttl_ms: Option<u64>) -> Self {
        Self::on("data=nfs", ttl_ms)
    }
    /// The same with no `flock`: every refusal comes from the lease.
    fn without_flock(ttl_ms: u64) -> Self {
        Self::on("data=nfs,flock=none", Some(ttl_ms))
    }
    fn on(fstype: &'static str, ttl_ms: Option<u64>) -> Self {
        // Made with the real lifetime: with a short one, a machine that stands still for half of it
        // has the lease lost here, before the test begins.
        let mut this = Self {
            dir: tempfile::tempdir().unwrap(),
            ttl_ms: None,
            fstype,
        };
        let data = this.data();
        assert_eq!(this.run(&["init", data.to_str().unwrap()]).code, 0);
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
        this.ttl_ms = ttl_ms;
        this
    }
    fn data(&self) -> PathBuf {
        self.dir.path().join("data")
    }
    fn src(&self) -> PathBuf {
        self.dir.path().join("src")
    }
    fn command(&self, args: &[&str]) -> Command {
        let mut tuning = "durable=0,password_memory_kib=64,password_passes=1".to_owned();
        if let Some(ms) = self.ttl_ms {
            tuning.push_str(&format!(",lease_ttl_ms={ms}"));
        }
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_fotela"));
        cmd.args(args)
            .env("FOTELA_DATA", self.data())
            .env("FOTELA_DEBUG_FSTYPE", self.fstype)
            .env("FOTELA_CACHE", self.dir.path().join("cache"))
            .env("FOTELA_DEBUG_TUNING", tuning)
            .env_remove("FOTELA_LOCK")
            .env_remove("FOTELA_FAILPOINT");
        cmd
    }
    fn run(&self, args: &[&str]) -> Run {
        let out = self.command(args).output().unwrap();
        Run {
            code: out.status.code().unwrap_or(-1),
            stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
        }
    }
    fn spawn(&self, args: &[&str], failpoint: Option<&str>) -> Child {
        let mut cmd = self.command(args);
        if let Some(f) = failpoint {
            cmd.env("FOTELA_FAILPOINT", f);
        }
        cmd.stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap()
    }
    fn import(&self, failpoint: Option<&str>) -> Child {
        self.spawn(&["import", self.src().to_str().unwrap(), "--library", "family"], failpoint)
    }
    /// `serve` on a free port, once it has said where.
    fn serve(&self) -> Child {
        let mut child = self.spawn(&["serve", "--port", "0", "--json"], None);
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
        child
    }
    fn lock_dir(&self) -> PathBuf {
        self.data().join(".fotela-lock")
    }
    fn epochs(&self) -> Vec<u64> {
        let mut out: Vec<u64> = std::fs::read_dir(self.lock_dir())
            .unwrap()
            .filter_map(|e| e.unwrap().file_name().to_str()?.strip_prefix("lease.")?.parse().ok())
            .collect();
        out.sort_unstable();
        out
    }
    fn newest(&self) -> serde_json::Value {
        let n = *self.epochs().last().unwrap();
        serde_json::from_slice(&std::fs::read(self.lock_dir().join(format!("lease.{n}"))).unwrap()).unwrap()
    }
    fn assets(&self) -> usize {
        common::list(&self.data().join("meta/family/assets")).len()
    }
    /// Files staged for an import (the signal tests, Unix only).
    #[cfg(unix)]
    fn staged(&self) -> usize {
        // Not the open-time probe's own files, which come and go there too.
        let staging = self.data().join("originals/family/.staging");
        std::fs::read_dir(staging).map_or(0, |d| {
            d.filter(|e| {
                e.as_ref()
                    .is_ok_and(|e| !e.file_name().to_string_lossy().starts_with(".fotela-probe-"))
            })
            .count()
        })
    }
}

fn stderr_of(child: &mut Child) -> String {
    let mut err = String::new();
    if let Some(mut e) = child.stderr.take() {
        let _ = e.read_to_string(&mut err);
    }
    err
}

/// Wait for `child` to exit, at most `limit`.
fn exited(child: &mut Child, limit: Duration) -> Option<ExitStatus> {
    let start = Instant::now();
    loop {
        if let Some(status) = child.try_wait().unwrap() {
            return Some(status);
        }
        if start.elapsed() > limit {
            return None;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[cfg(unix)]
fn until(what: &str, limit: Duration, done: impl Fn() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < limit, "{what} did not happen within {limit:?}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn verify_beside_a_server_on_a_leased_directory_names_fotela_serve() {
    let nfs = Leased::new(None);
    let mut server = nfs.serve();
    let run = nfs.run(&["verify"]);
    assert_eq!(run.code, 2, "{}", run.stderr);
    let pid = server.id();
    assert!(run.stderr.contains("is in use by `fotela serve` on "), "{}", run.stderr);
    assert!(run.stderr.contains(&format!("(process {pid}, started ")), "{}", run.stderr);
    let _ = server.kill();
    let _ = server.wait();
}

#[test]
fn a_second_serve_on_a_leased_directory_is_refused_and_names_the_first() {
    let nfs = Leased::new(None);
    let mut first = nfs.serve();
    let second = nfs.run(&["serve", "--port", "0"]);
    assert_eq!(second.code, 2, "{}", second.stderr);
    assert!(second.stderr.contains("`fotela serve` on "), "{}", second.stderr);
    let _ = first.kill();
    let _ = first.wait();
}

#[test]
fn without_flock_a_second_serve_is_refused_within_one_heartbeat_by_the_lease_alone() {
    // A lifetime of 3 s: the holder rewrites its record every second.
    let nfs = Leased::without_flock(3000);
    let mut first = nfs.serve();
    for args in [&["serve", "--port", "0"][..], &["verify"][..]] {
        let start = Instant::now();
        let refused = nfs.run(args);
        let took = start.elapsed();
        assert_eq!(refused.code, 2, "{args:?}: {}", refused.stderr);
        assert!(
            refused.stderr.contains("is in use by `fotela serve` on "),
            "{}",
            refused.stderr
        );
        assert!(took < Duration::from_millis(1500), "{args:?}: refused after {took:?}");
    }
    let _ = first.kill();
    let _ = first.wait();
}

#[test]
fn without_flock_a_killed_server_is_taken_over_after_one_lifetime() {
    let nfs = Leased::without_flock(1500);
    let mut server = nfs.serve();
    let _ = server.kill();
    let _ = server.wait();
    assert_eq!(nfs.newest()["released"], false);
    let start = Instant::now();
    let status = nfs.run(&["status"]);
    let took = start.elapsed();
    assert_eq!(status.code, 0, "{}", status.stderr);
    assert!(took >= Duration::from_millis(1500), "not before the lifetime: {took:?}");
    assert!(took < Duration::from_millis(1500 + 1500), "{took:?}");
    assert!(
        status.stderr.contains("waiting up to 2 s to see whether `fotela serve` on "),
        "{}",
        status.stderr
    );
}

#[test]
fn serve_exits_1_after_its_lease_is_taken_over() {
    let nfs = Leased::new(Some(900));
    let mut server = nfs.serve();
    let next = nfs.epochs().last().unwrap() + 1;
    std::fs::write(nfs.lock_dir().join(format!("lease.{next}")), b"").unwrap();
    let status = exited(&mut server, Duration::from_secs(5)).expect("the server stops");
    assert_eq!(status.code(), Some(1));
    let err = stderr_of(&mut server);
    assert!(err.contains("lost its lease") && err.contains("took the lease over"), "{err}");
    // No fallback: the directory is still in lease mode, and the newest
    // record is still the one that took over.
    assert_eq!(std::fs::read_to_string(nfs.lock_dir().join("mode")).unwrap(), "lease\n");
    assert_eq!(nfs.epochs().last(), Some(&next));
}

#[test]
fn takeover_after_a_crash_is_clean() {
    let nfs = Leased::new(Some(1500));
    // Killed in the middle of an import, without warning: the lease is not released.
    let mut crashed = nfs.import(Some("import.committed_one@2"));
    let status = exited(&mut crashed, Duration::from_secs(10)).unwrap();
    assert_eq!(
        status.code(),
        Some(fotela_core::failpoint::EXIT_CODE),
        "{}",
        stderr_of(&mut crashed)
    );
    assert_eq!(nfs.newest()["released"], false);
    let start = Instant::now();
    let mut again = nfs.import(None);
    let status = exited(&mut again, Duration::from_secs(20)).unwrap();
    assert!(status.success(), "{}", stderr_of(&mut again));
    let waited = start.elapsed();
    assert!(
        waited >= Duration::from_millis(1500),
        "taken over after one lifetime: {waited:?}"
    );
    let verify = nfs.run(&["verify", "--full"]);
    assert_eq!(verify.code, 0, "{}", verify.stderr);
    assert_eq!(nfs.assets(), 4, "every photo once");
}

#[cfg(unix)]
fn signal(child: &Child, name: &str) {
    let ok = Command::new("kill")
        .args(["-s", name, &child.id().to_string()])
        .status()
        .unwrap()
        .success();
    assert!(ok, "kill -s {name}");
}

#[cfg(unix)]
#[test]
fn a_sigterm_releases_the_lease_before_exit() {
    let nfs = Leased::new(None);
    let mut server = nfs.serve();
    assert_eq!(nfs.newest()["released"], false);
    signal(&server, "TERM");
    let status = exited(&mut server, Duration::from_secs(5)).expect("the server stops");
    assert_eq!(status.code(), Some(0), "{}", stderr_of(&mut server));
    let record = nfs.newest();
    assert_eq!(record["released"], true, "{record}");
    assert_eq!(record["owner"]["command"], "serve");
}

#[cfg(unix)]
#[test]
fn ctrl_c_then_restart_opens_in_under_two_seconds() {
    // The real lifetime, 60 s: only the release makes this quick.
    let nfs = Leased::new(None);
    let mut server = nfs.serve();
    signal(&server, "INT");
    assert!(exited(&mut server, Duration::from_secs(5)).is_some());
    let start = Instant::now();
    let mut again = nfs.serve();
    assert!(start.elapsed() < Duration::from_secs(2), "{:?}", start.elapsed());
    let _ = again.kill();
    let _ = again.wait();
}

#[cfg(unix)]
#[test]
fn the_release_comes_after_the_writer_has_stopped() {
    // SIGTERM while an import is between staging and committing: nothing
    // more is written, and the release is recorded only once the import has
    // given up.
    let nfs = Leased::new(None);
    let mut import = nfs.import(Some("import.staged:pause=1500"));
    until("the photos are staged", Duration::from_secs(10), || nfs.staged() > 0);
    signal(&import, "TERM");
    std::thread::sleep(Duration::from_millis(300));
    if let Some(status) = import.try_wait().unwrap() {
        panic!("the import ended: {status:?}\n{}", stderr_of(&mut import));
    }
    assert_eq!(nfs.newest()["released"], false, "not released while the writer works");
    let status = exited(&mut import, Duration::from_secs(10)).unwrap();
    let err = stderr_of(&mut import);
    assert_eq!(status.code(), Some(2), "{err}");
    assert!(err.contains("fotela is stopping"), "{err}");
    assert_eq!(nfs.newest()["released"], true);
    assert_eq!(nfs.assets(), 0, "no sidecar was written after the signal");
    assert!(
        common::list(&nfs.data().join("originals/family")).is_empty(),
        "no original was committed"
    );
    let start = Instant::now();
    let verify = nfs.run(&["verify", "--full"]);
    assert_eq!(verify.code, 0, "{}", verify.stderr);
    assert!(start.elapsed() < Duration::from_secs(5), "released: no wait");
}

#[cfg(unix)]
#[test]
fn a_second_signal_exits_without_releasing() {
    let nfs = Leased::new(None);
    let mut import = nfs.import(Some("import.staged:pause=30000"));
    until("the photos are staged", Duration::from_secs(10), || nfs.staged() > 0);
    signal(&import, "INT");
    std::thread::sleep(Duration::from_millis(300));
    assert!(import.try_wait().unwrap().is_none());
    signal(&import, "INT");
    let status = exited(&mut import, Duration::from_secs(5)).expect("the second signal ends it at once");
    assert_eq!(status.code(), Some(130));
    assert_eq!(nfs.newest()["released"], false, "the next open waits for the lease to expire");
}

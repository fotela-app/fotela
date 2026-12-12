//! The lease: how one writer holds a data directory on a file system whose
//! locks cannot be trusted (NFS, SMB). Design §29, OpenSpec change
//! `lockless-filesystems` D3–D9.
//!
//! The holder keeps a record, `.fotela-lock/lease.<epoch>`, and rewrites it
//! every third of the lease lifetime (a heartbeat). Another process decides
//! the holder is gone only by watching the record's bytes: the record is
//! abandoned when it says it was released, or when at least three samples
//! spread over the whole lifetime, each read afresh and each quick, found the
//! same bytes. No clocks are compared, only "did it change". A sample that
//! fails or is slow starts the watching again, so an outage of the server
//! never looks like silence. The next epoch is taken with `create_new`, so of
//! two processes taking over at once exactly one wins (measured on the real
//! target in design §29.5).
//!
//! The holder's own guard is the fence: once a higher epoch exists, its record
//! was taken away, or no heartbeat has succeeded for half the lifetime, the
//! fence closes and the store writes nothing more. A separate watchdog thread
//! decides the last case, since the heartbeat itself may be stuck in a `hard`
//! mount.

use crate::{Error, Result};
use fotela_store::Fence;
use fotela_store::lock_state as state;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

/// How long a lease lives without a heartbeat, and everything that follows from it.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Timing {
    pub ttl: Duration,
}

impl Timing {
    pub(crate) fn from_ms(ttl_ms: u64) -> Self {
        Self {
            ttl: Duration::from_millis(ttl_ms.max(12)),
        }
    }
    /// The holder rewrites its record this often.
    fn heartbeat(self) -> Duration {
        self.ttl / 3
    }
    /// A sample slower than this restarts the observation.
    fn sample_limit(self) -> Duration {
        self.ttl / 6
    }
    /// No heartbeat for this long and the holder fences itself.
    fn watchdog_limit(self) -> Duration {
        self.ttl / 2
    }
    fn watchdog_tick(self) -> Duration {
        self.ttl / 12
    }
    /// How often an observer samples: often enough that a live holder is
    /// seen within one heartbeat interval.
    fn sample_every(self) -> Duration {
        (self.ttl / 60).max(Duration::from_millis(1))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Kind {
    Writer,
    Reader,
}

/// Who holds a lease, for messages; not an identity.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Owner {
    pub host: String,
    pub pid: u32,
    pub started: String,
    pub command: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Previous {
    pub epoch: u64,
    pub owner: String,
}

/// One lease record, without its checksum.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Body {
    pub v: u32,
    pub epoch: u64,
    pub kind: Kind,
    pub seq: u64,
    pub owner: Owner,
    pub previous: Option<Previous>,
    /// The epoch whose session last finished recovery with its index:
    /// `null` until this writer's recovery has finished; a reader carries the
    /// previous record's value forward.
    pub index_epoch: Option<u64>,
    pub released: bool,
}

#[derive(Deserialize)]
struct Checksum {
    checksum: String,
}

/// The record's bytes: the body's JSON with `"checksum"` (BLAKE3 of that
/// JSON) added as its last member, and a newline.
pub(crate) fn encode(body: &Body) -> Vec<u8> {
    let mut bytes = serde_json::to_vec(body).expect("a lease record serialises");
    let sum = blake3::hash(&bytes).to_hex();
    bytes.pop(); // the closing brace
    bytes.extend_from_slice(format!(",\"checksum\":\"{sum}\"}}\n").as_bytes());
    bytes
}

/// The body of a record whose checksum holds; `None` for anything else
/// (empty, torn, edited, unreadable).
pub(crate) fn decode(bytes: &[u8]) -> Option<Body> {
    let body: Body = serde_json::from_slice(bytes).ok()?;
    let Checksum { checksum } = serde_json::from_slice(bytes).ok()?;
    let again = serde_json::to_vec(&body).ok()?;
    (blake3::hash(&again).to_hex().as_str() == checksum).then_some(body)
}

/// "`fotela serve` on nas (process 1234, started 2026-11-30T09:00:00Z)"
pub(crate) fn describe(body: &Body) -> String {
    let what = match body.kind {
        Kind::Writer => "",
        Kind::Reader => ", reading",
    };
    let command = match body.owner.command.as_str() {
        "" => "fotela".to_owned(),
        c => format!("fotela {c}"),
    };
    format!(
        "`{command}` on {} (process {}, started {}{what})",
        body.owner.host, body.owner.pid, body.owner.started
    )
}

/// The lease files, behind a seam so that tests can make them slow or fail.
pub(crate) trait LeaseIo: Send + Sync {
    fn epochs(&self) -> Result<Vec<u64>>;
    fn read(&self, epoch: u64) -> Result<Option<Vec<u8>>>;
    /// true when this call created the empty record.
    fn create(&self, epoch: u64) -> Result<bool>;
    fn write(&self, epoch: u64, bytes: &[u8]) -> Result<()>;
    fn remove(&self, epoch: u64) -> Result<()>;
    /// Remove temporary files other processes left behind.
    fn tidy(&self);
}

pub(crate) struct RealIo {
    pub root: PathBuf,
    pub flush: bool,
}

impl LeaseIo for RealIo {
    fn epochs(&self) -> Result<Vec<u64>> {
        Ok(state::lease_epochs(&self.root)?)
    }
    fn read(&self, epoch: u64) -> Result<Option<Vec<u8>>> {
        Ok(state::read_lease(&self.root, epoch)?)
    }
    fn create(&self, epoch: u64) -> Result<bool> {
        Ok(state::create_lease(&self.root, epoch, self.flush)?)
    }
    fn write(&self, epoch: u64, bytes: &[u8]) -> Result<()> {
        Ok(state::write_lease(&self.root, epoch, bytes, self.flush)?)
    }
    fn remove(&self, epoch: u64) -> Result<()> {
        Ok(state::remove_lease(&self.root, epoch)?)
    }
    fn tidy(&self) {
        state::remove_stray_temporaries(&self.root)
    }
}

/// Elapsed time on this process's own clock, behind a seam so that tests of
/// the observation need not wait a lifetime.
pub(crate) trait Pace: Send + Sync {
    fn now(&self) -> Duration;
    fn sleep(&self, d: Duration);
}

pub(crate) struct RealPace(Instant);

impl RealPace {
    pub(crate) fn new() -> Self {
        Self(Instant::now())
    }
}

impl Pace for RealPace {
    fn now(&self) -> Duration {
        self.0.elapsed()
    }
    fn sleep(&self, d: Duration) {
        std::thread::sleep(d)
    }
}

/// What watching the newest record found.
#[derive(Debug)]
pub(crate) enum Seen {
    /// There is no record at all.
    Free,
    /// The newest record may be taken over: it says it was released, or it
    /// stayed the same for a whole lifetime. `body` is `None` when it does
    /// not parse (empty, torn, damaged, unreadable).
    Abandoned { epoch: u64, body: Option<Body> },
    /// Someone holds it: the record changed while it was watched.
    Held { epoch: u64, body: Option<Body> },
}

/// Watch the newest record until it is free, abandoned or held.
/// `waiting(text)` is told, at each sample, who is waited for and how long
/// the wait may still take.
pub(crate) fn observe(
    io: &dyn LeaseIo,
    pace: &dyn Pace,
    timing: Timing,
    waiting: &mut dyn FnMut(&str, Duration),
) -> Result<Seen> {
    let mut restarts = 0;
    'observe: loop {
        let start = pace.now();
        let mut first: Option<(u64, Option<Vec<u8>>)> = None;
        let mut samples = 0u32;
        loop {
            let before = pace.now();
            let got = (|| -> Result<Option<(u64, Option<Vec<u8>>)>> {
                let Some(&n) = io.epochs()?.last() else { return Ok(None) };
                Ok(Some((n, io.read(n)?)))
            })();
            let slow = pace.now().saturating_sub(before) > timing.sample_limit();
            let got = match got {
                Ok(got) if !slow => got,
                _ => {
                    restarts += 1;
                    if restarts >= 3 {
                        return Err(Error::Environment(
                            "cannot observe the lease: reading its record failed or was too slow three times in a row (is the file server reachable?)".into(),
                        ));
                    }
                    continue 'observe;
                }
            };
            let Some((epoch, bytes)) = got else { return Ok(Seen::Free) };
            let body = bytes.as_deref().and_then(decode);
            if body.as_ref().is_some_and(|b| b.released) {
                return Ok(Seen::Abandoned { epoch, body });
            }
            match &first {
                None => first = Some((epoch, bytes)),
                Some((e, b)) if *e != epoch || *b != bytes => return Ok(Seen::Held { epoch, body }),
                Some(_) => {}
            }
            samples += 1;
            let elapsed = pace.now().saturating_sub(start);
            if samples >= 3 && elapsed >= timing.ttl {
                return Ok(Seen::Abandoned { epoch, body });
            }
            let who = match &body {
                Some(b) => describe(b),
                None => format!("the holder of lease record {epoch} (its record cannot be read)"),
            };
            waiting(&who, timing.ttl.saturating_sub(elapsed));
            pace.sleep(timing.sample_every());
        }
    }
}

/// What the previous holder said about the index, for the takeover check.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PreviousIndex {
    /// No previous record, or one that cannot be read.
    Unknown,
    /// The previous record's `index_epoch`.
    Known(Option<u64>),
}

pub(crate) struct Taken {
    pub lease: Lease,
    pub previous: PreviousIndex,
}

/// Take the lease of the data directory at `dir` (for messages): watch the
/// newest record, refuse when it is held, otherwise create the next epoch and
/// start the heartbeat and the watchdog.
#[allow(
    clippy::too_many_arguments,
    reason = "the clock, the files and the pace are passed in so that tests can replace them"
)]
pub(crate) fn acquire(
    dir: &Path,
    io: Arc<dyn LeaseIo>,
    pace: &dyn Pace,
    timing: Timing,
    kind: Kind,
    owner: Owner,
    fence: Fence,
    waiting: &mut dyn FnMut(&str, Duration),
) -> Result<Taken> {
    for _ in 0..3 {
        let (newest, previous_body) = match observe(io.as_ref(), pace, timing, waiting)? {
            Seen::Free => (0, None),
            Seen::Held { epoch, body } => {
                let who = match &body {
                    Some(b) => describe(b),
                    None => format!("another fotela process (lease record {epoch} is being written)"),
                };
                return Err(Error::Environment(format!("{} is in use by {who}", dir.display())));
            }
            Seen::Abandoned { epoch, body } => (epoch, body),
        };
        let epoch = newest + 1;
        if !io.create(epoch)? {
            // Another process took this epoch first: watch it.
            continue;
        }
        let previous = match (newest, &previous_body) {
            (0, _) => PreviousIndex::Unknown,
            (_, Some(b)) => PreviousIndex::Known(b.index_epoch),
            (_, None) => PreviousIndex::Unknown,
        };
        let body = Body {
            v: 1,
            epoch,
            kind,
            seq: 0,
            owner,
            previous: (newest > 0).then(|| Previous {
                epoch: newest,
                owner: previous_body
                    .as_ref()
                    .map_or_else(|| "unknown".to_owned(), |b| format!("{}:{}", b.owner.host, b.owner.pid)),
            }),
            index_epoch: match (kind, previous) {
                (Kind::Reader, PreviousIndex::Known(e)) => e,
                _ => None,
            },
            released: false,
        };
        let bytes = encode(&body);
        io.write(epoch, &bytes)?;
        // Old records go, three below the newest and further; the newest is
        // never removed, so an epoch number is never used twice.
        for old in io.epochs()? {
            if old + 3 < epoch {
                let _ = io.remove(old);
            }
        }
        io.tidy();
        let lease = Lease::start(io, timing, fence, body, bytes);
        return Ok(Taken { lease, previous });
    }
    Err(Error::Environment(format!(
        "could not take the lease of {}: another process took the next one first, three times in a row",
        dir.display()
    )))
}

struct Record {
    body: Body,
    /// The bytes last written, to tell our record from someone else's.
    written: Vec<u8>,
}

struct Inner {
    io: Arc<dyn LeaseIo>,
    timing: Timing,
    fence: Fence,
    /// Fixed for the life of the lease; kept outside `record`, which a
    /// heartbeat stuck in a `hard` mount may hold for good.
    epoch: u64,
    kind: Kind,
    record: Mutex<Record>,
    last_ok: Mutex<Instant>,
    stop: Mutex<bool>,
    wake: Condvar,
    released: AtomicBool,
    lost: OnceLock<String>,
}

impl Inner {
    fn stopping(&self) -> bool {
        *self.stop.lock().unwrap()
    }

    fn lose(&self, why: String) {
        let _ = self.lost.set(why);
        self.fence.lose();
    }

    /// Rewrite the record with `change` applied and the next `seq`.
    fn rewrite(&self, record: &mut Record, change: impl FnOnce(&mut Body)) -> Result<()> {
        let mut body = record.body.clone();
        change(&mut body);
        body.seq += 1;
        let bytes = encode(&body);
        self.io.write(body.epoch, &bytes)?;
        record.body = body;
        record.written = bytes;
        *self.last_ok.lock().unwrap() = Instant::now();
        Ok(())
    }

    /// Wait up to `d` or until asked to stop; true when asked to stop.
    fn wait(&self, d: Duration) -> bool {
        let stop = self.stop.lock().unwrap();
        let (stop, _) = self.wake.wait_timeout_while(stop, d, |s| !*s).unwrap();
        *stop
    }

    fn heartbeat(&self) {
        loop {
            if self.wait(self.timing.heartbeat()) || self.fence.is_lost() {
                return;
            }
            let epoch = self.epoch;
            match self.io.epochs() {
                Ok(list) => {
                    if let Some(&newest) = list.last()
                        && newest > epoch
                    {
                        self.lose(format!("another process took the lease over (lease record {newest})"));
                        return;
                    }
                }
                // A failed heartbeat; the watchdog decides when that is too many.
                Err(_) => continue,
            }
            let mut record = self.record.lock().unwrap();
            // Released meanwhile: the release was the last write.
            if self.stopping() {
                return;
            }
            match self.io.read(epoch) {
                Ok(Some(bytes)) if bytes == record.written => {}
                Ok(_) => {
                    self.lose(format!(
                        "its lease record ({}) was removed or rewritten by another process",
                        epoch
                    ));
                    return;
                }
                Err(_) => continue,
            }
            let _ = self.rewrite(&mut record, |_| {});
        }
    }

    fn watchdog(&self) {
        loop {
            if self.wait(self.timing.watchdog_tick()) || self.fence.is_lost() {
                return;
            }
            let since = self.last_ok.lock().unwrap().elapsed();
            if since > self.timing.watchdog_limit() {
                self.lose(format!(
                    "no heartbeat has succeeded for {:.1} s (the lease lifetime is {:.1} s)",
                    since.as_secs_f64(),
                    self.timing.ttl.as_secs_f64()
                ));
                return;
            }
        }
    }

    /// Stop the heartbeat and the watchdog (without waiting for them: either
    /// may be stuck in a `hard` mount), then, unless the lease is lost, write
    /// the release. A heartbeat in the middle of its write holds the record;
    /// the release waits for it at most half the lifetime, by when the
    /// watchdog has called the lease lost if that write is stuck.
    fn release(&self) {
        if self.released.swap(true, Ordering::SeqCst) {
            return;
        }
        *self.stop.lock().unwrap() = true;
        self.wake.notify_all();
        // A lost lease is not ours to release.
        if self.fence.is_lost() {
            return;
        }
        let deadline = Instant::now() + self.timing.watchdog_limit();
        let mut record = loop {
            match self.record.try_lock() {
                Ok(r) => break r,
                Err(std::sync::TryLockError::Poisoned(p)) => break p.into_inner(),
                Err(std::sync::TryLockError::WouldBlock) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(5));
                }
                Err(std::sync::TryLockError::WouldBlock) => return,
            }
        };
        if self.fence.is_lost() {
            return;
        }
        let _ = self.rewrite(&mut record, |b| b.released = true);
    }
}

/// A handle on a held lease, for whoever must stop the process cleanly (the
/// command line's signal handling, `serve`'s shutdown). Cheap to clone.
#[derive(Clone)]
pub struct LeaseHandle(Arc<Inner>);

impl LeaseHandle {
    /// From now on the store writes nothing more (a signal asked the process to stop).
    pub fn stop_writes(&self) {
        self.0.fence.stop();
    }

    /// Mark the lease released, so that the next process takes over at once.
    /// Only once, and never for a lost lease. For a writer it must come after
    /// the last write; dropping the instance does it in that order.
    pub fn release(&self) {
        self.0.release()
    }

    /// Whether this is a read-only command's lease.
    pub fn is_reader(&self) -> bool {
        self.0.kind == Kind::Reader
    }

    /// Why the lease was lost, once it is: the reason and what it means.
    pub fn lost(&self) -> Option<String> {
        self.0.lost.get().map(|why| format!("{}: {why}", fotela_store::LEASE_LOST))
    }
}

/// A held lease. Dropping it releases it.
pub(crate) struct Lease(LeaseHandle);

impl Lease {
    fn start(io: Arc<dyn LeaseIo>, timing: Timing, fence: Fence, body: Body, written: Vec<u8>) -> Lease {
        let inner = Arc::new(Inner {
            io,
            timing,
            fence,
            epoch: body.epoch,
            kind: body.kind,
            record: Mutex::new(Record { body, written }),
            last_ok: Mutex::new(Instant::now()),
            stop: Mutex::new(false),
            wake: Condvar::new(),
            released: AtomicBool::new(false),
            lost: OnceLock::new(),
        });
        // Not joined: they end at their next wake-up once asked to stop, and
        // one stuck in a `hard` mount must not hold the process.
        let beat = inner.clone();
        std::thread::Builder::new()
            .name("fotela-heartbeat".into())
            .spawn(move || beat.heartbeat())
            .expect("start the heartbeat thread");
        let watch = inner.clone();
        std::thread::Builder::new()
            .name("fotela-watchdog".into())
            .spawn(move || watch.watchdog())
            .expect("start the watchdog thread");
        Lease(LeaseHandle(inner))
    }

    pub(crate) fn handle(&self) -> LeaseHandle {
        self.0.clone()
    }

    pub(crate) fn epoch(&self) -> u64 {
        self.0.0.epoch
    }

    /// Record that this writer's recovery has finished with the index of epoch `epoch`.
    pub(crate) fn set_index_epoch(&self, epoch: u64) -> Result<()> {
        let inner = &self.0.0;
        let mut record = inner.record.lock().unwrap();
        inner.rewrite(&mut record, |b| b.index_epoch = Some(epoch))
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        self.0.release();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    const TTL: Duration = Duration::from_secs(60);

    fn owner(pid: u32) -> Owner {
        Owner {
            host: "nas".into(),
            pid,
            started: "2026-11-30T09:00:00Z".into(),
            command: "serve".into(),
        }
    }

    fn body(epoch: u64, seq: u64) -> Body {
        Body {
            v: 1,
            epoch,
            kind: Kind::Writer,
            seq,
            owner: owner(1234),
            previous: None,
            index_epoch: Some(epoch),
            released: false,
        }
    }

    /// Elapsed time that moves only when slept or pushed.
    #[derive(Default)]
    struct FakePace(Mutex<Duration>);
    impl FakePace {
        fn push(&self, d: Duration) {
            *self.0.lock().unwrap() += d;
        }
    }
    impl Pace for FakePace {
        fn now(&self) -> Duration {
            *self.0.lock().unwrap()
        }
        fn sleep(&self, d: Duration) {
            self.push(d)
        }
    }

    type OnRead = Box<dyn Fn(u64, &mut BTreeMap<u64, Vec<u8>>, &FakePace) -> Result<()> + Send + Sync>;

    /// Lease files in memory; `on_read` runs before every read (a holder
    /// that heartbeats, a stall, a failure).
    struct MemIo {
        files: Mutex<BTreeMap<u64, Vec<u8>>>,
        pace: Arc<FakePace>,
        on_read: OnRead,
    }
    impl MemIo {
        fn new(pace: Arc<FakePace>, files: &[(u64, Vec<u8>)], on_read: OnRead) -> Arc<Self> {
            Arc::new(Self {
                files: Mutex::new(files.iter().cloned().collect()),
                pace,
                on_read,
            })
        }
    }
    impl LeaseIo for MemIo {
        fn epochs(&self) -> Result<Vec<u64>> {
            Ok(self.files.lock().unwrap().keys().copied().collect())
        }
        fn read(&self, epoch: u64) -> Result<Option<Vec<u8>>> {
            let mut files = self.files.lock().unwrap();
            (self.on_read)(epoch, &mut files, &self.pace)?;
            Ok(files.get(&epoch).cloned())
        }
        fn create(&self, epoch: u64) -> Result<bool> {
            let mut files = self.files.lock().unwrap();
            if files.contains_key(&epoch) {
                return Ok(false);
            }
            files.insert(epoch, Vec::new());
            Ok(true)
        }
        fn write(&self, epoch: u64, bytes: &[u8]) -> Result<()> {
            self.files.lock().unwrap().insert(epoch, bytes.to_vec());
            Ok(())
        }
        fn remove(&self, epoch: u64) -> Result<()> {
            self.files.lock().unwrap().remove(&epoch);
            Ok(())
        }
        fn tidy(&self) {}
    }

    fn quiet() -> impl FnMut(&str, Duration) {
        |_, _| {}
    }

    fn watch(io: &MemIo, pace: &FakePace) -> Result<Seen> {
        observe(io, pace, Timing { ttl: TTL }, &mut quiet())
    }

    #[test]
    fn a_record_round_trips() {
        let b = body(7, 41);
        let bytes = encode(&b);
        assert!(bytes.ends_with(b"\"}\n"));
        let text = String::from_utf8(bytes.clone()).unwrap();
        assert!(
            text.starts_with("{\"v\":1,\"epoch\":7,\"kind\":\"writer\",\"seq\":41,"),
            "{text}"
        );
        assert!(text.contains(",\"checksum\":\""), "{text}");
        assert_eq!(decode(&bytes), Some(b));
        assert_eq!(
            describe(&body(7, 41)),
            "`fotela serve` on nas (process 1234, started 2026-11-30T09:00:00Z)"
        );
    }

    #[test]
    fn a_record_with_a_wrong_checksum_does_not_parse() {
        let bytes = encode(&body(7, 41));
        let edited = String::from_utf8(bytes.clone()).unwrap().replace("\"seq\":41", "\"seq\":42");
        assert_eq!(decode(edited.as_bytes()), None, "an edited body");
        assert_eq!(decode(&bytes[..bytes.len() / 2]), None, "a torn record");
        assert_eq!(decode(b""), None, "an empty one");
        let unsummed = serde_json::to_vec(&body(7, 41)).unwrap();
        assert_eq!(decode(&unsummed), None, "one without a checksum");
    }

    #[test]
    fn a_fresh_record_refuses() {
        let pace = Arc::new(FakePace::default());
        let heartbeat = TTL / 3;
        // The holder rewrites its record every heartbeat interval.
        let io = MemIo::new(
            pace.clone(),
            &[(3, encode(&body(3, 0)))],
            Box::new(move |_, files, pace| {
                let seq = (pace.now().as_millis() / heartbeat.as_millis()) as u64;
                files.insert(3, encode(&body(3, seq)));
                Ok(())
            }),
        );
        let seen = watch(&io, &pace).unwrap();
        assert!(
            matches!(&seen, Seen::Held { epoch: 3, body: Some(b) } if b.owner.pid == 1234),
            "{seen:?}"
        );
        assert!(
            pace.now() <= heartbeat + Timing { ttl: TTL }.sample_every(),
            "{:?}",
            pace.now()
        );

        let fence = Fence::new();
        let err = acquire(
            Path::new("/data"),
            io,
            pace.as_ref(),
            Timing { ttl: TTL },
            Kind::Writer,
            owner(99),
            fence,
            &mut quiet(),
        )
        .err()
        .unwrap();
        assert_eq!(
            err.to_string(),
            "/data is in use by `fotela serve` on nas (process 1234, started 2026-11-30T09:00:00Z)"
        );
    }

    #[test]
    fn a_released_record_is_taken_at_once() {
        let pace = Arc::new(FakePace::default());
        let mut released = body(3, 9);
        released.released = true;
        let io = MemIo::new(pace.clone(), &[(3, encode(&released))], Box::new(|_, _, _| Ok(())));
        assert!(matches!(
            watch(&io, &pace).unwrap(),
            Seen::Abandoned { epoch: 3, body: Some(_) }
        ));
        assert_eq!(pace.now(), Duration::ZERO);
    }

    #[test]
    fn an_unrefreshed_record_is_stale_after_the_lifetime() {
        let pace = Arc::new(FakePace::default());
        let io = MemIo::new(pace.clone(), &[(3, encode(&body(3, 0)))], Box::new(|_, _, _| Ok(())));
        let mut said = Vec::new();
        let seen = observe(io.as_ref(), pace.as_ref(), Timing { ttl: TTL }, &mut |who, left| {
            said.push((who.to_owned(), left))
        })
        .unwrap();
        assert!(matches!(seen, Seen::Abandoned { epoch: 3, body: Some(_) }), "{seen:?}");
        assert!(pace.now() >= TTL && pace.now() <= TTL + TTL / 60, "{:?}", pace.now());
        assert!(said.len() >= 3, "it said it was waiting at every sample");
        assert!(said[0].0.contains("process 1234") && said[0].1 == TTL, "{:?}", said[0]);
    }

    #[test]
    fn an_empty_or_torn_record_is_stale_after_the_lifetime_and_not_before() {
        let torn = encode(&body(3, 0));
        for bytes in [Vec::new(), torn[..torn.len() - 9].to_vec(), b"not json".to_vec()] {
            let pace = Arc::new(FakePace::default());
            let io = MemIo::new(pace.clone(), &[(3, bytes.clone())], Box::new(|_, _, _| Ok(())));
            let seen = watch(&io, &pace).unwrap();
            assert!(matches!(seen, Seen::Abandoned { epoch: 3, body: None }), "{seen:?}");
            assert!(pace.now() >= TTL, "not before the lifetime: {:?}", pace.now());
        }
    }

    #[test]
    fn a_stalled_sample_restarts_the_observation() {
        let pace = Arc::new(FakePace::default());
        let stalls = Arc::new(Mutex::new(0));
        let count = stalls.clone();
        // The tenth read takes longer than a sixth of the lifetime.
        let reads = Mutex::new(0);
        let io = MemIo::new(
            pace.clone(),
            &[(3, encode(&body(3, 0)))],
            Box::new(move |_, _, pace| {
                let mut n = reads.lock().unwrap();
                *n += 1;
                if *n == 10 {
                    *count.lock().unwrap() += 1;
                    pace.push(TTL / 6 + Duration::from_millis(1));
                }
                Ok(())
            }),
        );
        let seen = watch(&io, &pace).unwrap();
        assert!(matches!(seen, Seen::Abandoned { .. }));
        assert_eq!(*stalls.lock().unwrap(), 1);
        // Nine quick samples, the stall, then a whole lifetime again.
        assert!(pace.now() >= TTL + TTL / 6, "the lifetime started again: {:?}", pace.now());
    }

    #[test]
    fn three_stalls_end_the_open() {
        let pace = Arc::new(FakePace::default());
        let io = MemIo::new(
            pace.clone(),
            &[(3, encode(&body(3, 0)))],
            Box::new(|_, _, _| Err(Error::Environment("the server does not answer".into()))),
        );
        let err = watch(&io, &pace).unwrap_err().to_string();
        assert!(err.starts_with("cannot observe the lease"), "{err}");
    }

    #[test]
    fn no_record_is_free_and_the_first_lease_is_epoch_one() {
        let pace = Arc::new(FakePace::default());
        let io = MemIo::new(pace.clone(), &[], Box::new(|_, _, _| Ok(())));
        assert!(matches!(watch(&io, &pace).unwrap(), Seen::Free));
        let fence = Fence::new();
        let taken = acquire(
            Path::new("/data"),
            io.clone(),
            pace.as_ref(),
            Timing { ttl: TTL },
            Kind::Writer,
            owner(1),
            fence,
            &mut quiet(),
        )
        .unwrap();
        assert_eq!(taken.previous, PreviousIndex::Unknown);
        assert_eq!(taken.lease.epoch(), 1);
        let record = decode(&io.files.lock().unwrap()[&1]).unwrap();
        assert_eq!((record.kind, record.index_epoch, record.previous), (Kind::Writer, None, None));
    }

    #[test]
    fn a_reader_carries_the_previous_index_epoch_and_a_writer_starts_with_none() {
        for (kind, expected) in [(Kind::Reader, Some(3)), (Kind::Writer, None)] {
            let pace = Arc::new(FakePace::default());
            let mut released = body(3, 9);
            released.released = true;
            let io = MemIo::new(pace.clone(), &[(3, encode(&released))], Box::new(|_, _, _| Ok(())));
            let taken = acquire(
                Path::new("/data"),
                io.clone(),
                pace.as_ref(),
                Timing { ttl: TTL },
                kind,
                owner(2),
                Fence::new(),
                &mut quiet(),
            )
            .unwrap();
            assert_eq!(taken.previous, PreviousIndex::Known(Some(3)));
            let record = decode(&io.files.lock().unwrap()[&4]).unwrap();
            assert_eq!(record.index_epoch, expected, "{kind:?}");
            assert_eq!(
                record.previous,
                Some(Previous {
                    epoch: 3,
                    owner: "nas:1234".into()
                })
            );
        }
    }

    #[test]
    fn cleanup_stops_at_three_below_the_highest() {
        let pace = Arc::new(FakePace::default());
        let mut released = body(9, 0);
        released.released = true;
        let files: Vec<_> = (1..=8)
            .map(|e| (e, b"old".to_vec()))
            .chain([(9, encode(&released))])
            .collect();
        let io = MemIo::new(pace.clone(), &files, Box::new(|_, _, _| Ok(())));
        let taken = acquire(
            Path::new("/data"),
            io.clone(),
            pace.as_ref(),
            Timing { ttl: TTL },
            Kind::Writer,
            owner(2),
            Fence::new(),
            &mut quiet(),
        )
        .unwrap();
        assert_eq!(taken.lease.epoch(), 10);
        assert_eq!(io.epochs().unwrap(), vec![7, 8, 9, 10]);
    }

    #[test]
    fn the_highest_record_is_never_deleted() {
        // A record that cannot be read still counts by its number and stays.
        let dir = tempfile::tempdir().unwrap();
        state::create_lease(dir.path(), 5, false).unwrap();
        let io: Arc<dyn LeaseIo> = Arc::new(RealIo {
            root: dir.path().to_owned(),
            flush: false,
        });
        let pace = FakePace::default();
        let taken = acquire(
            dir.path(),
            io,
            &pace,
            Timing { ttl: TTL },
            Kind::Writer,
            owner(2),
            Fence::new(),
            &mut quiet(),
        )
        .unwrap();
        assert_eq!(taken.previous, PreviousIndex::Unknown);
        assert_eq!(taken.lease.epoch(), 6);
        drop(taken);
        assert_eq!(state::lease_epochs(dir.path()).unwrap(), vec![5, 6]);
    }

    // --- on real files, with a short lifetime

    // Not shorter: at 600 ms a busy hosted macOS runner let half a lifetime pass
    // without a heartbeat, and the lease was lost before the test looked.
    const SHORT: Duration = Duration::from_millis(2000);

    fn real(dir: &Path) -> Arc<dyn LeaseIo> {
        Arc::new(RealIo {
            root: dir.to_owned(),
            flush: false,
        })
    }

    fn take(dir: &Path, io: Arc<dyn LeaseIo>, kind: Kind, fence: Fence) -> Result<Taken> {
        acquire(
            dir,
            io,
            &RealPace::new(),
            Timing { ttl: SHORT },
            kind,
            owner(std::process::id()),
            fence,
            &mut quiet(),
        )
    }

    fn until(what: &str, limit: Duration, done: impl Fn() -> bool) {
        let start = Instant::now();
        while !done() {
            assert!(start.elapsed() < limit, "{what} did not happen within {limit:?}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn two_takeovers_in_one_moment_leave_one_owner() {
        for _ in 0..5 {
            let dir = tempfile::tempdir().unwrap();
            let start = Arc::new(std::sync::Barrier::new(2));
            let both: Vec<_> = (0..2)
                .map(|_| {
                    let (root, start) = (dir.path().to_owned(), start.clone());
                    std::thread::spawn(move || {
                        start.wait();
                        let fence = Fence::new();
                        take(&root, real(&root), Kind::Writer, fence.clone()).map(|t| (t, fence))
                    })
                })
                .collect();
            let results: Vec<_> = both.into_iter().map(|t| t.join().unwrap()).collect();
            let held: Vec<_> = results.iter().filter_map(|r| r.as_ref().ok()).collect();
            assert_eq!(held.len(), 1, "exactly one holds the lease");
            let refused = results.iter().find_map(|r| r.as_ref().err()).unwrap().to_string();
            assert!(refused.contains("is in use by"), "{refused}");
            assert_eq!(state::lease_epochs(dir.path()).unwrap(), vec![1]);
        }
    }

    #[test]
    fn a_higher_epoch_marks_the_lease_lost() {
        let dir = tempfile::tempdir().unwrap();
        let fence = Fence::new();
        let taken = take(dir.path(), real(dir.path()), Kind::Writer, fence.clone()).unwrap();
        state::create_lease(dir.path(), 2, false).unwrap();
        until("the loss", SHORT, || fence.is_lost());
        let why = taken.lease.handle().lost().unwrap();
        assert!(why.contains("took the lease over (lease record 2)"), "{why}");
        drop(taken);
        let record = decode(&state::read_lease(dir.path(), 1).unwrap().unwrap()).unwrap();
        assert!(!record.released, "a lost lease is not released");
    }

    #[test]
    fn a_removed_lock_directory_marks_the_lease_lost() {
        let dir = tempfile::tempdir().unwrap();
        let fence = Fence::new();
        let _taken = take(dir.path(), real(dir.path()), Kind::Writer, fence.clone()).unwrap();
        std::fs::remove_dir_all(dir.path().join(state::LOCK_DIR)).unwrap();
        until("the loss", SHORT, || fence.is_lost());
    }

    /// Real files whose writes block once `blocked` is set, as a `hard` mount
    /// does while the server is away.
    struct Stuck {
        real: RealIo,
        blocked: Arc<AtomicBool>,
    }
    impl LeaseIo for Stuck {
        fn epochs(&self) -> Result<Vec<u64>> {
            self.real.epochs()
        }
        fn read(&self, epoch: u64) -> Result<Option<Vec<u8>>> {
            self.real.read(epoch)
        }
        fn create(&self, epoch: u64) -> Result<bool> {
            self.real.create(epoch)
        }
        fn write(&self, epoch: u64, bytes: &[u8]) -> Result<()> {
            while self.blocked.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(5));
            }
            self.real.write(epoch, bytes)
        }
        fn remove(&self, epoch: u64) -> Result<()> {
            self.real.remove(epoch)
        }
        fn tidy(&self) {}
    }

    #[test]
    fn a_blocked_heartbeat_marks_the_lease_lost() {
        let dir = tempfile::tempdir().unwrap();
        let blocked = Arc::new(AtomicBool::new(false));
        let io = Arc::new(Stuck {
            real: RealIo {
                root: dir.path().to_owned(),
                flush: false,
            },
            blocked: blocked.clone(),
        });
        let fence = Fence::new();
        let taken = take(dir.path(), io, Kind::Writer, fence.clone()).unwrap();
        // Heartbeats go on while the server answers ...
        std::thread::sleep(SHORT);
        assert!(fence.is_open());
        // ... and once the heartbeat is stuck, the watchdog fences within half the lifetime.
        let stuck_at = Instant::now();
        blocked.store(true, Ordering::SeqCst);
        until("the loss", SHORT, || fence.is_lost());
        assert!(stuck_at.elapsed() <= SHORT / 2 + SHORT / 3 + SHORT / 12 + Duration::from_millis(50));
        assert!(taken.lease.handle().lost().unwrap().contains("no heartbeat has succeeded"));
        // The heartbeat is still stuck; letting go of the lease must not wait for it.
        let handle = taken.lease.handle();
        let dropping = Instant::now();
        drop(taken);
        assert!(dropping.elapsed() < Duration::from_millis(100), "{:?}", dropping.elapsed());
        assert!(!handle.is_reader());
        blocked.store(false, Ordering::SeqCst);
    }

    #[test]
    fn heartbeats_change_the_record_and_dropping_the_lease_releases_it() {
        let dir = tempfile::tempdir().unwrap();
        let fence = Fence::new();
        let taken = take(dir.path(), real(dir.path()), Kind::Writer, fence.clone()).unwrap();
        let first = state::read_lease(dir.path(), 1).unwrap().unwrap();
        until("a heartbeat", SHORT, || {
            state::read_lease(dir.path(), 1).unwrap().unwrap() != first
        });
        taken.lease.set_index_epoch(1).unwrap();
        drop(taken);
        let record = decode(&state::read_lease(dir.path(), 1).unwrap().unwrap()).unwrap();
        assert!(
            record.released && record.seq >= 2 && record.index_epoch == Some(1),
            "{record:?}"
        );
        assert!(fence.is_open());
        // Released: the next one takes over without waiting.
        let started = Instant::now();
        let next = take(dir.path(), real(dir.path()), Kind::Writer, Fence::new()).unwrap();
        assert_eq!(next.lease.epoch(), 2);
        assert!(started.elapsed() < SHORT / 3);
    }
}

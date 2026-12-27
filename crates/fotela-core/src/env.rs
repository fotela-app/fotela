//! Everything non-deterministic or tunable, injected so that tests can pin it.

use fotela_protocol::Timestamp;
use std::path::PathBuf;
use std::sync::Mutex;

pub trait Clock: Send + Sync {
    fn now(&self) -> Timestamp;
}

pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> Timestamp {
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        Timestamp::from_unix_seconds(secs)
    }
}

/// Source of new ULIDs (as 128-bit values).
pub trait IdSource: Send {
    fn next(&mut self) -> u128;
}

/// Monotonic ULIDs: time-ordered, and strictly increasing within a process
/// even inside one millisecond.
#[derive(Default)]
pub struct SystemIds(ulid::Generator);

impl IdSource for SystemIds {
    fn next(&mut self) -> u128 {
        match self.0.generate() {
            Ok(id) => id.0,
            // Only when 2^80 ids were drawn in one millisecond.
            Err(_) => ulid::Ulid::generate().0,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Tuning {
    /// An import batch is flushed after this many files ...
    pub batch_files: usize,
    /// ... or this many bytes, whichever comes first.
    pub batch_bytes: u64,
    /// An import from another service keeps this many bytes of the library's
    /// disk free, for the journal, the index and everybody else.
    pub bring_room: u64,
    /// Threads that hash and extract metadata.
    pub workers: usize,
    /// A journal segment is sealed after this many records ...
    pub segment_max_records: u64,
    /// ... or this many bytes.
    pub segment_max_bytes: u64,
    /// Idempotency keys are remembered for this many most recent records.
    pub op_window: u64,
    /// Flush writes to stable storage. Turning this off gives up every
    /// crash-safety guarantee; it exists for tests and benchmarks.
    pub durable: bool,
    /// A file in a watched folder is imported once two looks at least this
    /// far apart found it with the same size and modification time.
    pub watch_settle_ms: u64,
    /// A watched folder is listed in full at least this often, whatever the
    /// file-system notifications say.
    pub watch_scan_every_ms: u64,
    /// The watcher hands the writer about this many files at a time, so
    /// that other writes get in between.
    pub watch_batch_files: usize,
    /// Argon2id memory for a password hash, in KiB.
    pub password_memory_kib: u32,
    /// Argon2id passes for a password hash.
    pub password_passes: u32,
    /// A new encrypted data directory opens at once, its passphrase unprotected. For tests: a
    /// release build does not listen.
    pub keyring_costs_nothing: bool,
    /// From this many failed logins in a row on, the next attempt must wait ...
    pub login_delay_after: u32,
    /// ... at most this long.
    pub login_delay_max_ms: u64,
    /// At this many failed logins in a row the login name is refused from
    /// that address ...
    pub login_lock_after: u32,
    /// ... for this long.
    pub login_lock_ms: u64,
    /// A session not used for this long is gone.
    pub session_idle_ms: u64,
    /// A change of where `serve` listens, made from the page, is undone
    /// unless the page keeps it from the new address within this long:
    /// two minutes, for the page to get there and the person to log in
    /// again by hand when the port changed.
    pub listen_keep_ms: u64,
    /// A browser waiting to be signed in by a phone waits this long, then its request ends; a
    /// code that logs a phone in lives as long.
    pub sign_in_life_ms: u64,
    /// One long poll of such a browser is held open this long, then answers "still waiting".
    pub sign_in_wait_ms: u64,
    /// A browser sent to the sign-in service has this long to come back with its answer.
    pub outside_life_ms: u64,
    /// Signing in there again stands in for the password this long, for a person who has none here.
    pub outside_confirm_ms: u64,
    /// At most this many logins wait for a hashing permit; one more is refused.
    pub login_queue: usize,
    /// A complete upload whose Live Photo partner has not come waits this long, then is imported alone.
    pub upload_pair_wait_ms: u64,
    /// An unfinished upload untouched for this long is removed.
    pub upload_abandon_ms: u64,
    /// `serve` sweeps the uploads in the staging folders this often.
    pub upload_sweep_every_ms: u64,
    /// A complete upload changed less than this long ago is left to the
    /// request that completed it, except by the sweep at start.
    pub upload_recent_ms: u64,
    /// How long the mover pauses once a storage failed three times in a row; then twice as long
    /// each time, up to an hour.
    pub originals_pause_ms: u64,
    /// A restore that takes a folder in a storage over waits this long, so that the server that had
    /// it sees that and stops.
    pub restore_wait_ms: u64,
    /// A restore looks this often whether the folders it works in are still its own.
    pub restore_look_ms: u64,
    /// How much may wait to be moved, in place of what `config.toml` says; for tests.
    pub originals_waiting_bytes: Option<u64>,
    /// How much room a backup folder has, in place of what its disk says; for tests.
    pub backup_room: Option<u64>,
    /// A collect link takes at most this many files ...
    pub guest_files_per_link: u64,
    /// ... and this many bytes.
    pub guest_bytes_per_link: u64,
    /// A guest's file is refused when it would leave less than this much free
    /// on the disk, or the percentage below of its size, whichever is more.
    pub guest_floor_bytes: u64,
    pub guest_floor_percent: u64,
    /// At most this many of one link's uploads arrive at once (read by the server).
    pub guest_uploads_at_once: u64,
    /// At most this many files an hour from one guest (read by the server).
    pub guest_files_per_hour: u64,
    /// A guest's staged upload that has gone this long without a byte is over: it counts for
    /// nothing, cannot be taken up again, and the next sweep removes it.
    pub guest_idle_ms: u64,
    /// `serve --empty-trash` waits this long after start before its first emptying.
    pub trash_empty_first_ms: u64,
    /// ... and empties the trash this often after that.
    pub trash_empty_every_ms: u64,
    /// What has been in the trash this many seconds is emptied.
    pub trash_retention_s: u64,
    /// In lease mode, how long a lease lives without a heartbeat. The
    /// heartbeat (a third of it), the slowest sample an observer accepts (a
    /// sixth) and the watchdog's limit (a half) follow from it. A constant
    /// for users; tests shorten it.
    pub lease_ttl_ms: u64,
    /// `serve` leaves a photo worker that cannot be used alone this long, six times as long the
    /// second time in a row, and sixty times from then on.
    pub worker_again_ms: u64,
    /// A connection to a photo worker with nothing to do is closed after this long.
    pub worker_idle_ms: u64,
}

impl Default for Tuning {
    fn default() -> Self {
        Self {
            batch_files: 64,
            batch_bytes: 256 << 20,
            bring_room: 256 << 20,
            workers: std::thread::available_parallelism().map(|n| n.get().min(8)).unwrap_or(2),
            segment_max_records: 4096,
            segment_max_bytes: 8 << 20,
            op_window: 100_000,
            durable: true,
            watch_settle_ms: 10_000,
            watch_scan_every_ms: 60_000,
            watch_batch_files: 64,
            password_memory_kib: 19_456,
            password_passes: 2,
            keyring_costs_nothing: false,
            login_delay_after: 5,
            login_delay_max_ms: 30_000,
            login_lock_after: 20,
            login_lock_ms: 900_000,
            session_idle_ms: 30 * 24 * 3600 * 1000,
            listen_keep_ms: 120_000,
            sign_in_life_ms: 300_000,
            sign_in_wait_ms: 25_000,
            outside_life_ms: 600_000,
            outside_confirm_ms: 300_000,
            login_queue: 32,
            upload_pair_wait_ms: 24 * 3600 * 1000,
            upload_abandon_ms: 7 * 24 * 3600 * 1000,
            upload_sweep_every_ms: 3600 * 1000,
            upload_recent_ms: 60_000,
            originals_pause_ms: 60_000,
            restore_wait_ms: 120_000,
            restore_look_ms: 60_000,
            originals_waiting_bytes: None,
            backup_room: None,
            guest_files_per_link: 500,
            guest_bytes_per_link: 20 * 1000 * 1000 * 1000,
            guest_floor_bytes: 10 * 1000 * 1000 * 1000,
            guest_floor_percent: 5,
            guest_uploads_at_once: 4,
            guest_files_per_hour: 120,
            guest_idle_ms: 15 * 60 * 1000,
            trash_empty_first_ms: 60_000,
            trash_empty_every_ms: 24 * 3600 * 1000,
            trash_retention_s: 30 * 24 * 3600,
            lease_ttl_ms: 60_000,
            worker_again_ms: 10_000,
            worker_idle_ms: 10_000,
        }
    }
}

/// How the data directory is kept to one writer (`FOTELA_LOCK`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LockChoice {
    #[default]
    Auto,
    Flock,
    Lease,
    None,
}

/// Where things live and how opening checks them. Filled in by the command line.
/// Until originals in a storage are whole, only the tests have them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum OriginalsChoice {
    #[default]
    Refused,
    /// `on`: the mover of `serve` moves them.
    Moved,
    /// `at_once`: each is moved before the call that wrote it returns.
    AtOnce,
}

#[derive(Debug, Clone, Default)]
pub struct StorageOptions {
    pub lock: LockChoice,
    /// `FOTELA_CACHE`: the index and thumbnails go under `<cache_root>/<instance_id>/`.
    pub cache_root: Option<PathBuf>,
    pub fs_checks: fotela_store::FsChecks,
    /// Test override for the data root's filesystem type (`FOTELA_DEBUG_FSTYPE=data=<name>`).
    pub fstype_data: Option<String>,
    /// Test override for the cache root's filesystem type (`cache=<name>`).
    pub fstype_cache: Option<String>,
    /// Test override (`FOTELA_DEBUG_FSTYPE=flock=none`): in lease mode, behave
    /// as if the file system had no `flock`, as one computer sees another's.
    pub no_flock: bool,
    /// The command that opens the data directory (`serve`, `verify`, ...), so
    /// that a lease record can say who holds it.
    pub command: Option<String>,
    /// `FOTELA_BACKUP_TOOL_DIR`, made absolute: the only folder restic is looked for in; when
    /// unset, `fotela-backup/` beside the executable.
    pub backup_tool: Option<PathBuf>,
    /// `FOTELA_MEMORY_DIR`: where the decoders of an encrypted data directory get their files, on
    /// Linux; when unset, `/dev/shm`.
    pub memory_dir: Option<PathBuf>,
    /// `FOTELA_DEBUG_ORIGINALS`, for tests: what is done with `[originals]` of `config.toml`.
    pub originals: OriginalsChoice,
}

pub struct Env {
    pub clock: Box<dyn Clock>,
    pub ids: Mutex<Box<dyn IdSource>>,
    pub tuning: Tuning,
    pub storage: StorageOptions,
    pub warn: Box<dyn Fn(&str) + Send + Sync>,
    /// Progress worth a line on the terminal: who an open is waiting for.
    pub notice: Box<dyn Fn(&str) + Send + Sync>,
    /// Told once a lease is taken (lease mode only), so that the command line
    /// can release it when a signal stops the process.
    pub on_lease: Option<Box<dyn Fn(crate::LeaseHandle) + Send + Sync>>,
    /// Asked for the passphrase, once, when the data directory is encrypted.
    pub passphrase: Option<AskPassphrase>,
}

/// Gets a passphrase from whoever runs fotela, or says why there is none.
pub type AskPassphrase = Box<dyn Fn() -> crate::Result<fotela_store::Typed> + Send + Sync>;

impl Default for Env {
    fn default() -> Self {
        Self {
            clock: Box::new(SystemClock),
            ids: Mutex::new(Box::new(SystemIds::default())),
            tuning: Tuning::default(),
            storage: StorageOptions::default(),
            warn: Box::new(|m| eprintln!("warning: {m}")),
            notice: Box::new(|m| eprintln!("{m}")),
            on_lease: None,
            passphrase: None,
        }
    }
}

impl Env {
    pub(crate) fn warning(&self, message: &str) {
        (self.warn)(message)
    }

    pub(crate) fn say(&self, message: &str) {
        (self.notice)(message)
    }

    pub(crate) fn new_id(&self) -> u128 {
        self.ids.lock().unwrap().next()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Tests hash cheaply; nobody else may.
    #[test]
    fn a_password_hash_costs_19_mib_and_two_passes_unless_told_otherwise() {
        let t = Tuning::default();
        assert_eq!((t.password_memory_kib, t.password_passes), (19_456, 2));
        assert!(!t.keyring_costs_nothing);
    }

    #[test]
    fn guessing_is_slowed_from_the_fifth_failure_and_locked_out_at_the_twentieth_for_a_quarter_of_an_hour() {
        let t = Tuning::default();
        assert_eq!((t.login_delay_after, t.login_delay_max_ms), (5, 30_000));
        assert_eq!((t.login_lock_after, t.login_lock_ms), (20, 900_000));
        assert_eq!(t.login_queue, 32);
    }

    #[test]
    fn a_session_lasts_thirty_days_without_use() {
        assert_eq!(Tuning::default().session_idle_ms, 2_592_000_000);
    }
}

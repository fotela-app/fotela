//! Crash injection for tests (design doc §12).
//!
//! `FOTELA_FAILPOINT=<name>` makes the process exit, without any cleanup, the
//! first time it reaches that point; `<name>@<n>` on the n-th time. Exit code
//! [`EXIT_CODE`] tells the test harness the crash was the injected one.
//! `<name>[@<n>]:pause=<ms>` waits there that long instead, and goes on: a
//! process caught in the middle of a write, for the tests of signals.
//!
//! This simulates a killed process. It does not simulate lost power: data
//! the kernel has accepted but not yet flushed survives a process exit.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, Ordering};

pub const EXIT_CODE: i32 = 86;
pub const ENV_VAR: &str = "FOTELA_FAILPOINT";

/// Every failpoint, in the order a run passes them.
pub const ALL: &[&str] = &[
    "import.staged",
    "import.synced",
    "import.committed_one",
    "import.committed",
    "import.sidecar_one",
    "import.sidecars",
    "op.validated",
    "op.appended",
    "purge.blob_deleted",
    "purge.sidecar_deleted",
    "trash.run_written",
    "trash.batch_done",
    "reextract.sidecar_one",
    "reextract.sidecars",
    "merge.marked",
    "merge.kept_written",
    "merge.stub_written",
    "merge.rebuilt",
    "scan.sidecar_one",
    "scan.sidecars",
    "verify.part",
    "watch.before_delete",
    "upload.recorded",
    "upload.completed",
    "backup.copied_one",
    "backup.copied",
    "backup.cut_taken",
    "backup.files_pushed",
    "backup.external_pushed",
    "backup.cut_pushed",
    "backup.restored_files",
    "backup.originals_restored",
    "backup.restored_cut",
    "restore.storage_tried",
    "restore.taken_over",
    "restore.original_sent",
    "restore.originals_sent",
    "restore.instance_written",
    "backup.put_back_batch",
    "backup.sidecars_returned",
    "join.library_made",
    "join.library_recorded",
    "join.account_written",
    "join.family_written",
    "guest.imported",
    "mover.sent",
];

/// The point, which time it is reached, and the pause instead of an exit.
type Armed = Option<(String, u32, Option<u64>)>;

static ARMED: OnceLock<Armed> = OnceLock::new();
static HITS: AtomicU32 = AtomicU32::new(0);

pub fn hit(name: &str) {
    let armed = ARMED.get_or_init(|| {
        let spec = std::env::var(ENV_VAR).ok()?;
        let (spec, pause) = match spec.split_once(":pause=") {
            Some((point, ms)) => (point.to_owned(), ms.parse().ok()),
            None => (spec, None),
        };
        Some(match spec.split_once('@') {
            Some((name, n)) => (name.to_owned(), n.parse().unwrap_or(1), pause),
            None => (spec, 1, pause),
        })
    });
    if let Some((wanted, nth, pause)) = armed
        && wanted == name
        && HITS.fetch_add(1, Ordering::SeqCst) + 1 == *nth
    {
        if let Some(ms) = pause {
            eprintln!("failpoint {name} reached: pausing {ms} ms");
            std::thread::sleep(std::time::Duration::from_millis(*ms));
            return;
        }
        eprintln!("failpoint {name} reached: exiting");
        std::process::exit(EXIT_CODE);
    }
}

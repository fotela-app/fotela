//! The watcher thread and the one-shot scan.
//!
//! The thread lists the watched folders over and over and hands ready files
//! to the writer in small batches. Notifications from the file system only
//! wake it early; the periodic scan is what makes it correct. It holds maps
//! and lists folders: everything that touches the library goes through the
//! [`Writer`]. It runs even with no folder, and reads `watch.json` again when
//! asked ([`WatchHandle::reload`]).

use super::settle::{Pending, list_folder, look};
use super::{DUPLICATE, FAILED, FolderStatus, IMPORTED, WatchFolder};
use crate::{Error, Instance, Result, Writer};
use fotela_index::WatchSeen;
use fotela_protocol::Timestamp;
use notify::Watcher as _;
use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Passes `run_once` makes at most.
const MAX_PASSES: usize = 100;

enum Msg {
    Stop,
    Changed,
    /// Read `watch.json` again.
    Reload,
}

/// What the watcher keeps of one folder.
struct Folder {
    cfg: WatchFolder,
    /// path -> (size, modified_ns) of files dealt with.
    seen: HashMap<String, (u64, i64)>,
    /// The folder was gone through completely before: a file whose path is
    /// not known is newly seen, and restores what it finds in the trash.
    baseline: bool,
    /// Files with a `failed` row at start. They are not in `seen` (they are
    /// tried again), yet their row must go when the file does.
    failed_at_start: Vec<String>,
    pending: Pending,
    /// As the index has it, with the last look overlaid.
    status: FolderStatus,
    /// What the last listing could not read.
    unlisted: Vec<crate::Skipped>,
}

struct State {
    folders: Vec<Folder>,
    settle_ms: u64,
    scan_every_ms: u64,
    batch_files: usize,
    start: Instant,
    /// Why `watch.json` could not be read again at the last reload; the
    /// folders watched before are watched still.
    reload_problem: Option<String>,
}

impl State {
    fn statuses(&self) -> Vec<FolderStatus> {
        self.folders
            .iter()
            .map(|f| {
                let mut status = f.status.clone();
                status.failed.extend(f.unlisted.iter().cloned());
                if let Some(why) = &self.reload_problem {
                    status
                        .problem
                        .get_or_insert_with(|| format!("the watched folders could not be read again: {why}"));
                }
                status
            })
            .collect()
    }
}

/// The folders of `watch.json` and what the index remembers of each.
struct Remembered {
    cfgs: Vec<WatchFolder>,
    statuses: Vec<FolderStatus>,
    rows: Vec<Vec<(String, WatchSeen)>>,
    baselines: Vec<bool>,
}

/// Read on the writer thread, by the watcher only between two passes, so
/// that the rows are the ones its own passes left (or none, for a folder
/// `watch_remove` forgot).
fn remembered(inst: &Instance) -> Result<Remembered> {
    let cfgs = inst.watch_folders()?;
    let (mut rows, mut baselines) = (Vec::new(), Vec::new());
    for cfg in &cfgs {
        rows.push(inst.watch_seen(&cfg.dir)?);
        baselines.push(inst.watch_baseline(&cfg.dir)?);
    }
    Ok(Remembered {
        statuses: inst.watch_status()?,
        cfgs,
        rows,
        baselines,
    })
}

/// The folders of `now`, each from what the index remembers. A folder that
/// was watched `before` keeps what only a running watcher knows: the files
/// settling, whether notifications work, and that a file that failed since
/// the start is not tried again until the next start.
fn folders(now: Remembered, before: &mut Vec<Folder>) -> Vec<Folder> {
    let mut statuses = now.statuses.into_iter();
    now.cfgs
        .into_iter()
        .zip(now.rows)
        .zip(now.baselines)
        .map(|((cfg, rows), baseline)| {
            let mut status = statuses.next().unwrap_or_default();
            let before = before
                .iter()
                .position(|f| f.cfg.dir == cfg.dir)
                .map(|at| before.swap_remove(at));
            let tried = |path: &str| before.as_ref().is_some_and(|b| b.seen.contains_key(path));
            // Failed files are tried again once per start.
            let (failed, rows): (Vec<_>, Vec<_>) = rows.into_iter().partition(|(path, s)| s.outcome == FAILED && !tried(path));
            let failed_at_start = failed.into_iter().map(|(path, _)| path).collect();
            let seen = rows.into_iter().map(|(path, s)| (path, (s.size, s.modified_ns))).collect();
            let (pending, unlisted) = match before {
                Some(b) => {
                    status.waiting = b.status.waiting;
                    status.notifications = b.status.notifications;
                    status.last_scan = b.status.last_scan;
                    (b.pending, b.unlisted)
                }
                None => (Pending::default(), Vec::new()),
            };
            Folder {
                cfg,
                seen,
                baseline,
                failed_at_start,
                pending,
                status,
                unlisted,
            }
        })
        .collect()
}

/// Read the folders and what is remembered of them, on the writer thread.
fn setup(writer: &Writer) -> Result<State> {
    let start = Instant::now();
    let ((settle_ms, scan_every_ms, batch_files), now) = writer.run(|inst| Ok((inst.watch_tuning(), remembered(inst)?)))?;
    Ok(State {
        folders: folders(now, &mut Vec::new()),
        settle_ms,
        scan_every_ms,
        batch_files,
        start,
        reload_problem: None,
    })
}

/// An error of reading `watch.json` while the watcher runs, as a refusal:
/// inside [`Writer::run`] any other error would stop the writer for good.
fn refused(e: Error) -> Error {
    match e {
        Error::Rejected(why) => Error::Rejected(why),
        other => Error::Rejected(other.to_string()),
    }
}

/// Read `watch.json` again: stop watching the folders that left it, start
/// those that came, and keep what is known of those that stay. Nothing here
/// may stop the writer, so whatever goes wrong reading is refused, and the
/// folders watched before are watched still.
fn reload(writer: &Writer, state: &mut State, watcher: &mut Option<notify::RecommendedWatcher>) {
    let read = writer.run(|inst| remembered(inst).map_err(refused));
    let now = match read {
        Ok(now) => now,
        Err(e) => {
            state.reload_problem = Some(e.to_string());
            return;
        }
    };
    state.reload_problem = None;
    let mut left = std::mem::take(&mut state.folders);
    state.folders = folders(now, &mut left);
    for folder in left {
        if folder.status.notifications == Some(true)
            && let Some(w) = watcher.as_mut()
        {
            let _ = w.unwatch(Path::new(&folder.cfg.dir));
        }
    }
    watch_folders(watcher, state);
}

fn now_timestamp() -> Timestamp {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
        .unwrap_or(0);
    Timestamp::from_unix_seconds(secs)
}

/// One look at every folder. Returns whether any folder has files waiting.
/// `progress` is given the statuses after every batch, so that a long import
/// can be watched while it runs.
fn pass(writer: &Writer, state: &mut State, stop: &AtomicBool, progress: &dyn Fn(Vec<FolderStatus>)) -> Result<bool> {
    let now_ms = u64::try_from(state.start.elapsed().as_millis()).unwrap_or(u64::MAX);
    let (settle_ms, batch_files) = (state.settle_ms, state.batch_files);
    let mut any_waiting = false;
    for at in 0..state.folders.len() {
        let folder = &mut state.folders[at];
        let listing = match list_folder(Path::new(&folder.cfg.dir)) {
            Ok(l) => l,
            Err(e) => {
                folder.status.reachable = false;
                folder.status.problem = Some(format!("the folder cannot be read: {e}"));
                folder.status.waiting = 0;
                // Whatever watched it is watching something else by now:
                // ask again when the folder is back.
                if folder.status.notifications == Some(true) {
                    folder.status.notifications = Some(false);
                }
                continue;
            }
        };
        let mut seen_now = look(&listing.entries, &folder.seen, &mut folder.pending, now_ms, settle_ms);
        // A failed row of an earlier run whose file is no longer there.
        let listed: std::collections::HashSet<&str> = listing.entries.iter().map(|e| e.path.as_str()).collect();
        let (still, vanished): (Vec<String>, Vec<String>) = std::mem::take(&mut folder.failed_at_start)
            .into_iter()
            .partition(|path| listed.contains(path.as_str()));
        folder.failed_at_start = still;
        seen_now.gone.extend(vanished);
        seen_now.gone.sort();
        seen_now.gone.dedup();
        let mut changed = false;
        let mut problem: Option<String> = None;
        let mut deferred = 0u64;

        if !seen_now.gone.is_empty() {
            let (dir, gone) = (folder.cfg.dir.clone(), seen_now.gone.clone());
            writer.run(move |inst| inst.watch_forget(&dir, &gone))?;
            for path in &seen_now.gone {
                folder.seen.remove(path);
            }
            changed = true;
        }

        // A unit is newly seen when nothing was known of any of its paths: not
        // an old file that was touched, nor one that failed before.
        let (new, known): (Vec<_>, Vec<_>) = seen_now.ready.into_iter().partition(|unit: &Vec<super::Entry>| {
            folder.baseline
                && unit
                    .iter()
                    .all(|e| !folder.seen.contains_key(&e.path) && !folder.failed_at_start.contains(&e.path))
        });

        // Chunks of whole units, each holding at least `batch_files` files,
        // and whether they restore from the trash.
        let mut chunks: Vec<(Vec<Vec<super::Entry>>, bool)> = Vec::new();
        for (units, restore) in [(new, true), (known, false)] {
            let (mut current, mut files) = (Vec::new(), 0);
            for unit in units {
                files += unit.len();
                current.push(unit);
                if files >= batch_files {
                    chunks.push((std::mem::take(&mut current), restore));
                    files = 0;
                }
            }
            if !current.is_empty() {
                chunks.push((current, restore));
            }
        }
        for (chunk, restore) in chunks {
            if stop.load(Ordering::Relaxed) {
                break;
            }
            let folder = &mut state.folders[at];
            let cfg = folder.cfg.clone();
            match writer.run(move |inst| inst.watch_import_as(&cfg, &chunk, restore)) {
                Ok(report) => {
                    changed |= !report.recorded.is_empty() || !report.removed.is_empty();
                    deferred += report.deferred.len() as u64;
                    for (path, row) in report.recorded {
                        match row.outcome.as_str() {
                            IMPORTED => folder.status.imported += 1,
                            DUPLICATE => folder.status.duplicates += 1,
                            _ => {}
                        }
                        folder.seen.insert(path, (row.size, row.modified_ns));
                    }
                    progress(state.statuses());
                }
                Err(Error::Rejected(message)) => {
                    problem = Some(message);
                    break;
                }
                Err(e) => return Err(e),
            }
        }

        let folder = &mut state.folders[at];
        if changed {
            let dir = folder.cfg.dir.clone();
            // It reads `watch.json`; when that fails the counts wait for the next change.
            let fresh = writer.run(|inst| inst.watch_status().map_err(refused)).unwrap_or_default();
            if let Some(fresh) = fresh.into_iter().find(|s| s.dir == dir) {
                let notifications = folder.status.notifications;
                folder.status = fresh;
                folder.status.notifications = notifications;
            }
        }
        folder.status.reachable = true;
        folder.status.problem = problem;
        folder.status.waiting = seen_now.waiting as u64 + deferred;
        folder.status.last_scan = Some(now_timestamp());
        folder.unlisted = listing.unlisted;
        // Everything the folder holds has been dealt with once.
        let complete = folder.unlisted.is_empty() && folder.status.waiting == 0 && folder.status.problem.is_none();
        if !folder.baseline && complete && !stop.load(Ordering::Relaxed) {
            let dir = folder.cfg.dir.clone();
            writer.run(move |inst| inst.watch_set_baseline(&dir))?;
            folder.baseline = true;
        }
        any_waiting |= folder.status.waiting > 0;
    }
    Ok(any_waiting)
}

/// Start a notify watcher on every folder not asked yet, and again on one
/// where it failed and that can be reached now.
fn watch_folders(watcher: &mut Option<notify::RecommendedWatcher>, state: &mut State) {
    for folder in &mut state.folders {
        let ask = match folder.status.notifications {
            None => true,
            Some(false) => folder.status.reachable,
            Some(true) => false,
        };
        if !ask {
            continue;
        }
        let ok = watcher
            .as_mut()
            .is_some_and(|w| w.watch(Path::new(&folder.cfg.dir), notify::RecursiveMode::Recursive).is_ok());
        folder.status.notifications = Some(ok);
    }
}

/// The running watcher. Dropping it stops the thread and waits for it.
pub struct WatchHandle {
    tx: Sender<Msg>,
    stop: Arc<AtomicBool>,
    statuses: Arc<Mutex<Vec<FolderStatus>>>,
    thread: Option<JoinHandle<()>>,
}

impl WatchHandle {
    /// Start watching the folders in watch.json, none or more: the thread
    /// runs either way, and takes the folders added later on [`WatchHandle::reload`].
    pub fn start(writer: Writer) -> Result<WatchHandle> {
        let mut state = setup(&writer)?;
        let (tx, rx) = mpsc::channel();
        let callback_tx = tx.clone();
        let mut watcher = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
            use notify::EventKind::{Any, Create, Modify, Other, Remove};
            if let Ok(event) = res
                && matches!(event.kind, Create(_) | Modify(_) | Remove(_) | Any | Other)
            {
                let _ = callback_tx.send(Msg::Changed);
            }
        })
        .ok();
        watch_folders(&mut watcher, &mut state);

        let statuses = Arc::new(Mutex::new(state.statuses()));
        let stop = Arc::new(AtomicBool::new(false));
        let (thread_statuses, thread_stop) = (statuses.clone(), stop.clone());
        let thread = std::thread::Builder::new()
            .name("fotela-watch".into())
            .spawn(move || {
                let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    watch_loop(&writer, &mut state, &mut watcher, &rx, &thread_statuses, &thread_stop)
                }));
                let why = match outcome {
                    Ok(Ok(())) => return,
                    Ok(Err(e)) => e.to_string(),
                    Err(_) => "the watcher thread panicked".to_owned(),
                };
                let mut last = state.statuses();
                for status in &mut last {
                    status.problem = Some(format!("the watcher has stopped: {why}"));
                }
                publish(&thread_statuses, last);
            })
            .map_err(|e| Error::Environment(format!("cannot start the watcher thread: {e}")))?;
        Ok(WatchHandle {
            tx,
            stop,
            statuses,
            thread: Some(thread),
        })
    }

    /// The latest status of every folder.
    pub fn status(&self) -> Vec<FolderStatus> {
        self.statuses.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// How many folders are watched.
    pub fn folders(&self) -> usize {
        self.statuses.lock().unwrap_or_else(|e| e.into_inner()).len()
    }

    /// Read `watch.json` again, once the pass under way has ended: the
    /// folders that left it are no longer watched, those that came are, and
    /// those that stay keep what was known of them. The status shows the new
    /// set once it is read, or, when it cannot be read, says why on every
    /// folder of the old set, which is watched still. `false` when the
    /// watcher thread has stopped.
    pub fn reload(&self) -> bool {
        self.tx.send(Msg::Reload).is_ok()
    }
}

impl Drop for WatchHandle {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let _ = self.tx.send(Msg::Stop);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn publish(slot: &Mutex<Vec<FolderStatus>>, statuses: Vec<FolderStatus>) {
    *slot.lock().unwrap_or_else(|e| e.into_inner()) = statuses;
}

fn watch_loop(
    writer: &Writer,
    state: &mut State,
    watcher: &mut Option<notify::RecommendedWatcher>,
    rx: &Receiver<Msg>,
    statuses: &Mutex<Vec<FolderStatus>>,
    stop: &AtomicBool,
) -> Result<()> {
    let mut again = false;
    while !stop.load(Ordering::Relaxed) {
        if std::mem::take(&mut again) {
            reload(writer, state, watcher);
            publish(statuses, state.statuses());
        }
        let started = Instant::now();
        let waiting = pass(writer, state, stop, &|now| publish(statuses, now))?;
        watch_folders(watcher, state);
        publish(statuses, state.statuses());

        let timeout = Duration::from_millis(if waiting { state.settle_ms } else { state.scan_every_ms });
        match rx.recv_timeout(timeout) {
            Ok(Msg::Stop) | Err(RecvTimeoutError::Disconnected) => break,
            Err(RecvTimeoutError::Timeout) => {}
            Ok(Msg::Reload) => again = true,
            Ok(Msg::Changed) => {
                // Whatever else is queued is part of the same wake-up.
                let mut stopped = false;
                while let Ok(msg) = rx.try_recv() {
                    match msg {
                        Msg::Stop => stopped = true,
                        Msg::Reload => again = true,
                        Msg::Changed => {}
                    }
                }
                // Not more often than once a second (or the settle period, if
                // shorter); a reload, asked by a person, does not wait.
                let least = Duration::from_millis(state.settle_ms.min(1000));
                while !stopped && !again && started.elapsed() < least {
                    match rx.recv_timeout(least - started.elapsed()) {
                        Ok(Msg::Stop) | Err(RecvTimeoutError::Disconnected) => stopped = true,
                        Ok(Msg::Reload) => again = true,
                        Ok(Msg::Changed) | Err(RecvTimeoutError::Timeout) => {}
                    }
                }
                if stopped {
                    break;
                }
            }
        }
    }
    Ok(())
}

/// Scan every watched folder until nothing is waiting, on the calling thread, without notifications.
/// Returns the final status. `Ok(vec![])` when there are no folders.
pub fn run_once(writer: &Writer) -> Result<Vec<FolderStatus>> {
    let mut state = setup(writer)?;
    if state.folders.is_empty() {
        return Ok(Vec::new());
    }
    let never = AtomicBool::new(false);
    for _ in 0..MAX_PASSES {
        if !pass(writer, &mut state, &never, &|_| {})? {
            break;
        }
        std::thread::sleep(Duration::from_millis(state.settle_ms));
    }
    let mut statuses = state.statuses();
    for status in &mut statuses {
        status.notifications = None;
    }
    Ok(statuses)
}

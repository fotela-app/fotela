//! The originals of an encrypted library that has a storage. restic is not given them: they are
//! sealed, so it could neither shrink nor share them, and it would fetch each of them again to
//! look at it. They are copied as they are into `originals/` beside its files, and the cut has a
//! list of them ([`fotela_protocol::OriginalsList`]).
//!
//! Fetching a library takes hours the first time. [`Ahead`] does it before the cut is taken, while
//! everything else goes on; what came since is copied after it, by the same code. One program at a
//! time works in the folder's copies ([`Busy`](fotela_store::backup::Busy)).

use super::push::{Step, repository};
use super::{Claim, Progress, Shared, Target, tool_error};
use crate::{Error, Instance, Result, Tuning, failpoint};
use fotela_protocol::{BackupDoc, CopyState, LibraryId, ListedOriginal, ORIGINALS_LIST, OriginalsList};
use fotela_store::backup::{BackupSource, Copies, CopyDone, Have, Original, Problem, Repo, ToolError, Wrong};
use fotela_store::{Known, StoreError, Stores};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

const AT_ONCE: usize = 4;
/// A storage that failed this often in a row, with a pause after each time, is away.
const FAILURES: u32 = 3;
const STOP_LOOK: Duration = Duration::from_millis(50);

type Report<'a> = &'a (dyn Fn(Step, Progress) + Sync);
/// The library, and the name of the copy.
type Key = (LibraryId, String);

/// What the data directory says of how to go about it.
#[derive(Debug, Clone, Copy)]
pub(super) struct How {
    pause: Duration,
    durable: bool,
    /// Room in the folder, in place of what the disk says.
    room: Option<u64>,
}

impl How {
    pub fn of(tuning: &Tuning) -> How {
        How {
            pause: Duration::from_millis(tuning.originals_pause_ms),
            durable: tuning.durable,
            room: tuning.backup_room,
        }
    }
}

/// The originals, to be copied before the cut is taken. Nothing in it touches the index or the
/// instance.
pub struct Ahead {
    source: BackupSource,
    tool_dir: Option<PathBuf>,
    doc: BackupDoc,
    how: How,
    wanted: Option<Vec<Original>>,
    claim: Claim,
}

/// What a backup has to copy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ToFetch {
    pub originals: u64,
    pub bytes: u64,
    /// Free in the backup folder, where that is known.
    pub room: Option<u64>,
}

impl Instance {
    /// What has to be copied before a backup; `None` where restic takes the originals. Quick.
    pub fn backup_ahead(&self) -> Result<Option<Ahead>> {
        // Where restic takes them nothing is asked here, so that `backup_begin` refuses as it does.
        if !self.store.is_storing() {
            return Ok(None);
        }
        self.writable()?;
        let Some(doc) = self.backup_doc()? else {
            return Ok(None);
        };
        Ok(Some(Ahead {
            source: self.store.backup_source()?,
            tool_dir: self.env.storage.backup_tool.clone(),
            doc,
            how: How::of(&self.env.tuning),
            wanted: None,
            claim: Claim::default(),
        }))
    }
}

impl Ahead {
    /// For a server that may put files back from the same folder meanwhile: `target` is what that
    /// reads, and the two hold the copies together.
    pub fn beside(mut self, target: &Target) -> Ahead {
        self.claim = target.claim.clone();
        self
    }

    fn wanted(&mut self) -> Result<Vec<Original>> {
        match self.wanted.take() {
            Some(wanted) => Ok(wanted),
            None => Ok(self.source.originals_beside()?),
        }
    }

    /// Looked at without holding the folder, so for a person to read.
    pub fn to_fetch(&mut self) -> Result<ToFetch> {
        let wanted = self.wanted()?;
        let copies = Copies::at(Path::new(&self.doc.dir), self.how.durable);
        let (named, _) = named(self.source.stores(), &wanted);
        let there = there(&copies, &named)?;
        let lacking: Vec<_> = named.iter().filter(|one| !there.has_whole(one)).collect();
        let to_fetch = ToFetch {
            originals: lacking.len() as u64,
            bytes: lacking.iter().map(|one| one.original.sealed).sum(),
            room: room(&copies, self.how)?,
        };
        // Read once: what comes meanwhile is copied after the cut.
        self.wanted = Some(wanted);
        Ok(to_fetch)
    }

    /// Copies them. Runs anywhere, as long as the storage takes.
    pub fn run(mut self, progress: Report<'_>, stop: &AtomicBool) -> Result<Copied> {
        // Before anything is written: the disk may be another one, or not there.
        repository(self.tool_dir.as_deref(), &self.doc)?;
        let mut copied = Copied::take(&self.source, &self.doc.dir, self.how, &self.claim)?;
        let wanted = self.wanted()?;
        let (named, _) = named(self.source.stores(), &wanted);
        copied.copy_lacking(self.source.stores(), &named, progress, stop)?;
        copied.copies.sync()?;
        failpoint::hit("backup.copied");
        Ok(copied)
    }
}

/// An original and its copy's name.
#[derive(Clone)]
struct Named {
    key: Key,
    original: Original,
}

/// Each once, in the order given, and those whose sidecar names no original there can be.
fn named(stores: &Stores, wanted: &[Original]) -> (Vec<Named>, Vec<Problem>) {
    let mut seen = BTreeSet::new();
    let (mut all, mut wrong) = (Vec::new(), Vec::new());
    for original in wanted {
        match stores.copy_name(&original.locator) {
            Ok(name) => {
                let key = (original.library.clone(), name);
                if seen.insert(key.clone()) {
                    all.push(Named {
                        key,
                        original: original.clone(),
                    });
                }
            }
            Err(_) => wrong.push(problem(original, Wrong::Unreadable)),
        }
    }
    (all, wrong)
}

fn problem(of: &Original, wrong: Wrong) -> Problem {
    Problem {
        library: Some(of.library.clone()),
        asset_id: Some(of.asset_id.clone()),
        file: of.locator.to_string(),
        wrong,
    }
}

fn room(copies: &Copies, how: How) -> Result<Option<u64>> {
    match how.room {
        Some(room) => Ok(Some(room)),
        None => Ok(copies.room()?),
    }
}

/// What the folder has.
#[derive(Default)]
struct There(BTreeMap<LibraryId, BTreeMap<String, Have>>);

impl There {
    fn have(&self, key: &Key) -> Have {
        self.0
            .get(&key.0)
            .and_then(|lib| lib.get(&key.1))
            .copied()
            .unwrap_or_default()
    }

    fn has_whole(&self, one: &Named) -> bool {
        self.have(&one.key).whole == Some(one.original.sealed)
    }
}

fn there(copies: &Copies, named: &[Named]) -> Result<There> {
    let libraries: BTreeSet<&LibraryId> = named.iter().map(|one| &one.key.0).collect();
    let mut there = There::default();
    for lib in libraries {
        there.0.insert(lib.clone(), copies.have(lib)?);
    }
    Ok(there)
}

/// What is known of one original's copy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Got {
    Whole {
        len: u64,
        blake3: [u8; 32],
    },
    Damaged {
        len: u64,
        blake3: [u8; 32],
    },
    Missing,
    /// Its storage did not answer.
    Away,
    /// The file in the data directory could not be read.
    Unreadable,
}

impl From<CopyDone> for Got {
    fn from(done: CopyDone) -> Got {
        match done {
            CopyDone::Whole { len, blake3 } => Got::Whole { len, blake3 },
            CopyDone::Damaged { len, blake3 } => Got::Damaged { len, blake3 },
            CopyDone::Missing => Got::Missing,
        }
    }
}

/// The folder's copies, held, and what is known of them so far.
pub struct Copied {
    copies: Copies,
    /// After `copies`, which has it too.
    busy: Shared,
    dir: String,
    how: How,
    got: BTreeMap<Key, Got>,
    /// The storage did not answer: it is not asked again for this backup.
    away: bool,
    pub(super) originals: u64,
    pub(super) bytes: u64,
}

#[derive(Clone, Copy)]
enum Work {
    Copy,
    Check,
}

impl Copied {
    /// Waits for nobody: refused while another program works in the copies.
    pub(super) fn take(source: &BackupSource, dir: &str, how: How, claim: &Claim) -> Result<Copied> {
        let busy = claim.take(dir, "backup")?.map_err(|held| super::held(dir, &held))?;
        let copies = Copies::held(Path::new(dir), how.durable, busy.busy().clone());
        for lib in source.stores().libraries()? {
            if source.stores().has_storage(&lib.library_id) {
                copies.tidy(&lib.library_id)?;
            }
        }
        Ok(Copied {
            copies,
            busy,
            dir: dir.to_owned(),
            how,
            got: BTreeMap::new(),
            away: false,
            originals: 0,
            bytes: 0,
        })
    }

    /// Whether what it holds and knows is of this backup folder.
    pub(super) fn is_in(&self, dir: &str) -> bool {
        self.dir == dir
    }

    pub(super) fn still_ours(&self) -> Result<()> {
        match self.busy.busy().is_ours()? {
            true => Ok(()),
            false => Err(Error::Environment(format!(
                "backup folder {}: this backup stood still for so long that another program took the folder over; it was not finished",
                self.dir
            ))),
        }
    }

    /// Copies those that have no copy of the right length and were not tried in vain.
    fn copy_lacking(&mut self, stores: &Stores, named: &[Named], progress: Report<'_>, stop: &AtomicBool) -> Result<There> {
        let there = there(&self.copies, named)?;
        let lacking: Vec<Named> = (named.iter())
            .filter(|one| !there.has_whole(one))
            .filter(|one| {
                !matches!(
                    self.got.get(&one.key),
                    Some(Got::Damaged { .. } | Got::Away | Got::Unreadable)
                )
            })
            .cloned()
            .collect();
        self.copy(stores, &lacking, progress, stop)?;
        Ok(there)
    }

    /// Those that still wait in the data directory go first, and also when the storage is away: they
    /// may be nowhere else.
    fn copy(&mut self, stores: &Stores, all: &[Named], progress: Report<'_>, stop: &AtomicBool) -> Result<()> {
        // An error is one of a file that lies here.
        let is_here = |one: &Named| {
            let known = stores.known(&one.key.0, &one.original.locator);
            !matches!(known, Ok(Known::There | Known::Lost))
        };
        let (mut all, there): (Vec<_>, Vec<_>) = all.iter().cloned().partition(is_here);
        let here = all.len();
        all.extend(there);
        if all.is_empty() {
            return Ok(());
        }
        let needed: u64 = all.iter().map(|one| one.original.sealed).sum();
        if let Some(room) = room(&self.copies, self.how)?
            && room < needed
        {
            return Err(Error::Rejected(format!(
                "backup folder {}: the originals still to be copied need {needed} bytes, and {room} are free",
                self.dir
            )));
        }
        for (one, got) in all.iter().zip(self.work(stores, &all, here, Work::Copy, progress, stop)?) {
            if let Got::Whole { len, .. } = got {
                self.originals += 1;
                self.bytes += len;
            }
            self.away |= got == Got::Away;
            self.got.insert(one.key.clone(), got);
        }
        Ok(())
    }

    /// Several at a time. What became of each, in order. The first `here` need no storage.
    fn work(
        &self,
        stores: &Stores,
        all: &[Named],
        here: usize,
        what: Work,
        progress: Report<'_>,
        stop: &AtomicBool,
    ) -> Result<Vec<Got>> {
        let desk = Desk {
            pause: self.how.pause,
            here,
            state: Mutex::new(State {
                next: 0,
                away: self.away,
                failures: 0,
                until: None,
                fatal: None,
                got: vec![Got::Away; all.len()],
                progress: Progress {
                    files_total: all.len() as u64,
                    bytes_total: all.iter().map(|one| one.original.sealed).sum(),
                    ..Default::default()
                },
            }),
        };
        progress(Step::Originals, desk.lock().progress.clone());
        std::thread::scope(|scope| {
            for _ in 0..AT_ONCE.min(all.len()) {
                scope.spawn(|| {
                    while let Some(n) = desk.next() {
                        match self.one(stores, &all[n], n >= here, what, &desk, stop) {
                            Ok(got) => {
                                let mut state = desk.lock();
                                state.got[n] = got;
                                state.progress.files_done += 1;
                                state.progress.bytes_done += all[n].original.sealed;
                                progress(Step::Originals, state.progress.clone());
                            }
                            Err(e) => {
                                desk.lock().fatal.get_or_insert(e);
                            }
                        }
                    }
                });
            }
        });
        desk.end()
    }

    /// An error is one that ends the backup.
    fn one(
        &self,
        stores: &Stores,
        one: &Named,
        mut needs_storage: bool,
        what: Work,
        desk: &Desk<Got>,
        stop: &AtomicBool,
    ) -> Result<Got> {
        let Original {
            library, locator, hash, ..
        } = &one.original;
        let stopped = || tool_error(&self.dir, ToolError::Stopped);
        loop {
            let waited = needs_storage && desk.wait(stop);
            if stop.load(Ordering::SeqCst) {
                return Err(stopped());
            }
            // Nobody waits any more once the backup has failed: asked again, the storage would be
            // asked without a pause.
            if desk.is_over(needs_storage) {
                return Ok(Got::Away);
            }
            if waited {
                // It keeps those who read waiting for a while after it failed once.
                stores.greet_storage();
            }
            // Whoever took the folder over may be writing this very copy.
            self.still_ours()?;
            let done = match what {
                Work::Copy => stores.copy_original(&self.copies, library, locator, hash, stop),
                Work::Check => stores.check_copy(&self.copies, library, locator, hash, stop),
            };
            if done.is_err() {
                self.still_ours()?;
            }
            match done {
                Ok(None) => return Err(stopped()),
                Ok(Some(done)) => {
                    // One from this disk says nothing about the storage.
                    if needs_storage {
                        desk.worked();
                    }
                    if matches!(what, Work::Copy) {
                        failpoint::hit("backup.copied_one");
                    }
                    return Ok(done.into());
                }
                Err(StoreError::Unreachable(_)) => {
                    // One that was here has been moved meanwhile.
                    needs_storage = true;
                    desk.failed();
                }
                // One that is only looked at is copied again instead.
                Err(StoreError::Io { path, source }) if matches!(what, Work::Copy) && path.starts_with(&self.dir) => {
                    return Err(StoreError::Io { path, source }.into());
                }
                Err(_) => return Ok(Got::Unreadable),
            }
        }
    }
}

/// What those who copy share.
pub(super) struct Desk<T> {
    pause: Duration,
    /// So many at the beginning need no storage.
    here: usize,
    state: Mutex<State<T>>,
}

pub(super) struct State<T> {
    next: usize,
    pub away: bool,
    failures: u32,
    /// Nobody asks the storage before then.
    until: Option<Instant>,
    pub fatal: Option<Error>,
    pub got: Vec<T>,
    progress: Progress,
}

impl<T> Desk<T> {
    /// For work that all needs the storage. `got`: what stands for each until it is done.
    pub fn new(pause: Duration, got: Vec<T>) -> Self {
        Desk {
            pause,
            here: 0,
            state: Mutex::new(State {
                next: 0,
                away: false,
                failures: 0,
                until: None,
                fatal: None,
                got,
                progress: Progress::default(),
            }),
        }
    }

    pub fn end(self) -> Result<Vec<T>> {
        let state = self.state.into_inner().unwrap();
        match state.fatal {
            Some(e) => Err(e),
            None => Ok(state.got),
        }
    }

    pub fn lock(&self) -> MutexGuard<'_, State<T>> {
        self.state.lock().unwrap()
    }

    pub fn next(&self) -> Option<usize> {
        let mut state = self.lock();
        if state.fatal.is_some() || state.next == state.got.len() || (state.away && state.next >= self.here) {
            return None;
        }
        state.next += 1;
        Some(state.next - 1)
    }

    /// Nothing more is done, or nothing for which the storage is needed.
    pub fn is_over(&self, needs_storage: bool) -> bool {
        let state = self.lock();
        state.fatal.is_some() || (state.away && needs_storage)
    }

    pub fn worked(&self) {
        let mut state = self.lock();
        (state.failures, state.until) = (0, None);
    }

    /// Several that fail at the same time are one failure.
    pub fn failed(&self) {
        let mut state = self.lock();
        let now = Instant::now();
        if state.until.is_none_or(|until| now >= until) {
            state.failures += 1;
            state.away |= state.failures >= FAILURES;
            state.until = Some(now + self.pause);
        }
    }

    /// Until the storage may be asked again; whether that took any time.
    pub fn wait(&self, stop: &AtomicBool) -> bool {
        let mut waited = false;
        loop {
            let left = {
                let state = self.lock();
                match state.until.map(|until| until.saturating_duration_since(Instant::now())) {
                    Some(left) if !left.is_zero() && !state.away && state.fatal.is_none() => left,
                    _ => return waited,
                }
            };
            if stop.load(Ordering::SeqCst) {
                return waited;
            }
            waited = true;
            std::thread::sleep(left.min(STOP_LOOK));
        }
    }
}

/// The copies of one backup, after its cut was taken.
pub(super) struct Beside {
    copied: Copied,
    named: Vec<Named>,
    nameless: Vec<Problem>,
    /// Damaged copies that an earlier backup listed, of originals that cannot be had now.
    kept: BTreeMap<Key, (u64, [u8; 32])>,
}

impl Beside {
    /// Copies what came since, and finds out of every copy which bytes it has. `lists`: the cuts
    /// that have a list, the newest first.
    pub fn copy(
        mut copied: Copied,
        source: &BackupSource,
        repo: &Repo,
        lists: &[&str],
        wanted: &[Original],
        progress: Report<'_>,
        stop: &AtomicBool,
    ) -> Result<Beside> {
        let stores = source.stores();
        let (named, nameless) = named(stores, wanted);
        let there = copied.copy_lacking(stores, &named, progress, stop)?;

        // Those there from before, and damaged ones that stand in for what cannot be had.
        let mut open: BTreeMap<&Key, u64> = BTreeMap::new();
        let mut open_damaged: BTreeMap<&Key, u64> = BTreeMap::new();
        for one in &named {
            match copied.got.get(&one.key) {
                None => {
                    open.insert(&one.key, one.original.sealed);
                }
                Some(Got::Missing | Got::Away | Got::Unreadable) => {
                    if let Some(len) = there.have(&one.key).damaged {
                        open_damaged.insert(&one.key, len);
                    }
                }
                Some(Got::Whole { .. } | Got::Damaged { .. }) => {}
            }
        }
        let mut kept = BTreeMap::new();
        for cut in lists {
            if open.is_empty() && open_damaged.is_empty() {
                break;
            }
            let list = match repo.read(cut, ORIGINALS_LIST, stop) {
                Ok(bytes) => OriginalsList::parse(&bytes),
                Err(ToolError::Stopped) => return Err(tool_error(&copied.dir, ToolError::Stopped)),
                // What it would have said is found out by reading the copies.
                Err(_) => continue,
            };
            for line in list.map(|list| list.0).unwrap_or_default() {
                let key = (line.library, line.name);
                match line.state {
                    CopyState::Whole(blake3) if open.get(&key) == Some(&line.len) => {
                        open.remove(&key);
                        copied.got.insert(key, Got::Whole { len: line.len, blake3 });
                    }
                    CopyState::Damaged(blake3) if open_damaged.get(&key) == Some(&line.len) => {
                        open_damaged.remove(&key);
                        kept.insert(key, (line.len, blake3));
                    }
                    _ => {}
                }
            }
        }

        // A backup that was cut short left these, or a disk did what it liked with them.
        let unlisted: Vec<Named> = named.iter().filter(|one| open.contains_key(&one.key)).cloned().collect();
        let mut again = Vec::new();
        for (one, got) in (unlisted.iter()).zip(copied.work(stores, &unlisted, unlisted.len(), Work::Check, progress, stop)?) {
            match got {
                Got::Whole { .. } => {
                    copied.got.insert(one.key.clone(), got);
                }
                _ => again.push(one.clone()),
            }
        }
        copied.copy(stores, &again, progress, stop)?;
        copied.copies.sync()?;
        Ok(Beside {
            copied,
            named,
            nameless,
            kept,
        })
    }

    pub fn copied(&self) -> &Copied {
        &self.copied
    }

    /// Whether every copy is still there, just before the backup says so; one that is not is
    /// copied again.
    pub fn last_look(
        &mut self,
        source: &BackupSource,
        progress: Report<'_>,
        stop: &AtomicBool,
    ) -> Result<(OriginalsList, Vec<Problem>)> {
        let before = self.copied.originals;
        let there = self.copied.copy_lacking(source.stores(), &self.named, progress, stop)?;
        if self.copied.originals != before {
            self.copied.copies.sync()?;
        }
        let mut problems = self.nameless.clone();
        let mut list = Vec::new();
        for one in &self.named {
            let (state, len, wrong) = match self.copied.got.get(&one.key) {
                Some(Got::Whole { len, blake3 }) => (CopyState::Whole(*blake3), *len, None),
                Some(Got::Damaged { len, blake3 }) => (CopyState::Damaged(*blake3), *len, Some(Wrong::Damaged)),
                other => {
                    let wrong = match other {
                        Some(Got::Missing) => Wrong::Missing,
                        _ => Wrong::Unreadable,
                    };
                    match self.kept.get(&one.key) {
                        Some((len, blake3)) if there.have(&one.key).damaged == Some(*len) => {
                            (CopyState::Damaged(*blake3), *len, Some(wrong))
                        }
                        _ => (CopyState::Absent, one.original.sealed, Some(wrong)),
                    }
                }
            };
            problems.extend(wrong.map(|wrong| problem(&one.original, wrong)));
            list.push(ListedOriginal {
                library: one.key.0.clone(),
                name: one.key.1.clone(),
                len,
                state,
            });
        }
        Ok((OriginalsList(list), problems))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_storage_that_was_given_up_stays_given_up() {
        let desk = Desk {
            pause: Duration::ZERO,
            here: 1,
            state: Mutex::new(State {
                next: 0,
                away: false,
                failures: 0,
                until: None,
                fatal: None,
                got: vec![Got::Away; 3],
                progress: Progress::default(),
            }),
        };
        for _ in 0..FAILURES {
            assert!(!desk.is_over(true));
            desk.failed();
        }
        // Those that were asked for before end only now, one well and one not.
        desk.worked();
        desk.failed();
        assert!(desk.is_over(true));
        assert!(!desk.is_over(false), "what lies here is still copied");
        assert_eq!((desk.next(), desk.next()), (Some(0), None));
    }
}

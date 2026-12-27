//! The mover: a thread of its own that sends the originals of an encrypted data directory to its
//! storage and later removes the local copies, and deletes there what was purged or put back (OpenSpec
//! `s3-originals`). Nobody waits for it, and it alone changes the storage.
//!
//! It keeps no list. What still lies in the data directory is what still has to go, and a note is
//! what still has to be deleted, so a restart goes on where the last run ended.

use crate::watch::remove::{ReadBack, read_back};
use crate::{Error, Instance, Result, Writer, failpoint};
use fotela_index as index;
use fotela_protocol::{ContentHash, LibraryDoc, LibraryId, Locator, Timestamp};
use fotela_store::{Moved, Owner, StoreError, Stores, Waiting, Waits};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime};

/// Originals sent before the notes and the waiting area are looked at again.
const PART: usize = 64;
/// Asked about at once whether a sidecar names them.
const ASKED: usize = 1000;
/// Failures in a row before the pauses get long.
const TRIES: u32 = 3;
/// A look without anybody having asked for one.
const LOOK_EVERY: Duration = Duration::from_secs(60);
/// An original that was sent stays no longer than this for what is still to be made from it.
const STAYS: i64 = 24 * 3600;

/// What waits for the storage.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MoverStatus {
    pub waits: Waits,
    /// Why nothing is sent or deleted at the moment, in words.
    pub problem: Option<String>,
}

/// Whether nothing more is to be made from an original, so that it need not stay in the data
/// directory once it is in the storage.
pub type IsUsedUp = Box<dyn Fn(&LibraryId, &ContentHash) -> bool + Send>;

/// The running mover. Dropping it has the thread end, without waiting for it: it may stand in the
/// middle of a long video, and may be stopped anywhere.
pub struct MoverHandle {
    stop: Arc<AtomicBool>,
    problem: Arc<Mutex<Option<String>>>,
    stores: Arc<Stores>,
    pause: Duration,
    taken_over: Arc<AtomicBool>,
    thread: JoinHandle<()>,
}

impl MoverHandle {
    /// None where the originals stay in the data directory.
    pub fn start(writer: &Writer, is_used_up: IsUsedUp) -> Result<Option<Self>> {
        let made = writer.run(|inst| {
            let pause = Duration::from_millis(inst.tuning().originals_pause_ms);
            if inst.stores().moves_at_once() {
                return Ok((None, pause));
            }
            Ok((inst.stores().moving()?, pause))
        })?;
        let (Some(stores), pause) = made else {
            return Ok(None);
        };
        let (stop, problem) = (Arc::<AtomicBool>::default(), Arc::<Mutex<Option<String>>>::default());
        let stores = Arc::new(stores);
        let owned = match stores.owner() {
            Ok(Owner::This) => Some(Instant::now()),
            Ok(Owner::Another) => {
                return Err(Error::Environment(format!(
                    "{ANOTHERS}. If this one takes its place, stop the other server and run: fotela originals take-over"
                )));
            }
            // It is asked again before anything is sent or deleted.
            Err(StoreError::Unreachable(_)) => None,
            Err(e) => return Err(e.into()),
        };
        let taken_over = Arc::<AtomicBool>::default();
        let mover = Mover {
            owned,
            pause,
            taken_over: taken_over.clone(),
            writer: writer.clone(),
            stores: stores.clone(),
            is_used_up,
            stop: stop.clone(),
            problem: problem.clone(),
            asking: Pace::new(pause),
            sending: Pace::new(pause),
            deleting: Pace::new(pause),
            tidied: false,
            failed: HashMap::new(),
        };
        let thread = std::thread::Builder::new()
            .name("fotela-mover".into())
            .spawn(move || mover.run())
            .map_err(|e| Error::Environment(format!("cannot start the mover: {e}")))?;
        Ok(Some(Self {
            stop,
            problem,
            stores,
            pause,
            taken_over,
            thread,
        }))
    }

    /// Counts what waits now: the mover may stand in one long video.
    pub fn status(&self) -> Result<MoverStatus> {
        let problem = match self.thread.is_finished() {
            true => Some("the mover has ended; start the server again".into()),
            false => self.problem.lock().unwrap_or_else(|e| e.into_inner()).clone(),
        };
        Ok(MoverStatus {
            waits: self.stores.waits()?,
            problem,
        })
    }

    /// Why this server has to end, once another data directory has taken the folder over.
    pub fn taken_over(&self) -> Option<&'static str> {
        self.taken_over.load(Ordering::SeqCst).then_some(ANOTHERS)
    }

    /// How long anybody waits before trying a storage again that is away.
    pub fn pause(&self) -> Duration {
        self.pause
    }

    /// Has it look again now: some originals may be used up.
    pub fn stir(&self) {
        self.stores.stir_mover();
    }
}

impl Drop for MoverHandle {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        self.stores.stir_mover();
    }
}

/// When to ask again after failures.
struct Pace {
    /// The first long pause; each further one is twice as long, up to an hour.
    pause: Duration,
    failures: u32,
    until: Option<Instant>,
    why: String,
}

impl Pace {
    fn new(pause: Duration) -> Self {
        Self {
            pause,
            failures: 0,
            until: None,
            why: String::new(),
        }
    }

    fn is_due(&self) -> bool {
        self.until.is_none_or(|until| Instant::now() >= until)
    }

    fn worked(&mut self) {
        (self.failures, self.until) = (0, None);
    }

    fn failed(&mut self, why: String) {
        self.failures += 1;
        self.until = Some(Instant::now() + self.length());
        self.why = why;
    }

    fn length(&self) -> Duration {
        match self.failures.checked_sub(TRIES) {
            None => self.pause / 30,
            Some(more) => (self.pause * 2_u32.pow(more.min(10))).min(Duration::from_secs(3600).max(self.pause)),
        }
    }

    fn given_up_for_now(&self) -> bool {
        self.failures >= TRIES
    }
}

/// Two that delete in one folder would delete each other's photos.
const ANOTHERS: &str = "the folder in the storage of the originals belongs to another data directory";

const NOT_MOVED: &str = "originals cannot be moved to the storage";
const NOT_ASKED: &str = "the storage does not say whose its folder is";

/// The thread is to end: it was asked to, or this process may write no more.
struct Ended;

struct Mover {
    /// When the folder in the storage was last seen to be this data directory's.
    owned: Option<Instant>,
    pause: Duration,
    taken_over: Arc<AtomicBool>,
    writer: Writer,
    stores: Arc<Stores>,
    is_used_up: IsUsedUp,
    stop: Arc<AtomicBool>,
    problem: Arc<Mutex<Option<String>>>,
    /// Whose the folder is.
    asking: Pace,
    sending: Pace,
    deleting: Pace,
    /// The parts an earlier run left in the storage are gone.
    tidied: bool,
    /// How often each original failed, so that one that cannot go does not hold up the others.
    failed: HashMap<(LibraryId, Locator), u32>,
}

impl Mover {
    fn run(mut self) {
        while self.round().is_ok() {
            let asks = self.asking.until.or(self.owned.map(|at| at + self.pause));
            let due = [asks, self.sending.until, self.deleting.until];
            let wait = due
                .into_iter()
                .flatten()
                .min()
                .map(|until| until.saturating_duration_since(Instant::now()));
            self.stores.wait_for_mover(wait.unwrap_or(LOOK_EVERY).min(LOOK_EVERY));
        }
    }

    fn go_on(&self) -> std::result::Result<(), Ended> {
        match self.stop.load(Ordering::SeqCst) {
            true => Err(Ended),
            false => Ok(()),
        }
    }

    /// The notes, then some of what waits, until nothing is left that is due.
    fn round(&mut self) -> std::result::Result<(), Ended> {
        loop {
            self.go_on()?;
            let libraries = self.writer.run(|inst| Ok(own_libraries(inst))).map_err(|_| Ended)?;
            // One of them may be new since these stores were opened.
            for library in &libraries {
                self.stores.open_own_library(library);
            }
            let libraries: Vec<LibraryId> = libraries.into_iter().map(|l| l.library_id).collect();
            if self.may_delete(&libraries)? {
                self.delete(&libraries)?;
            }
            // To send takes no photo from anybody. It only has to be known that this server is to.
            let more = self.owned.is_some() && self.send(&libraries)?;
            self.drop_sent(&libraries)?;
            self.publish();
            if !more {
                return Ok(());
            }
        }
    }

    /// Whether something is to be deleted and the folder is this data directory's, which is asked
    /// then, and else once in a while so that a server that was replaced ends.
    fn may_delete(&mut self, libraries: &[LibraryId]) -> std::result::Result<bool, Ended> {
        let has_notes = |lib| self.stores.leaving(lib).map_or(true, |notes| !notes.is_empty());
        let deletes = self.deleting.is_due() && (!self.tidied || libraries.iter().any(has_notes));
        let recently = self.owned.is_some_and(|at| at.elapsed() < self.pause);
        if (recently && !deletes) || !self.asking.is_due() {
            return Ok(false);
        }
        match self.stores.owner() {
            Ok(Owner::This) => {
                self.owned = Some(Instant::now());
                self.asking.worked();
                Ok(deletes)
            }
            Ok(Owner::Another) => {
                self.taken_over.store(true, Ordering::SeqCst);
                Err(Ended)
            }
            Err(e) => {
                self.asking.failed(told(e)?);
                Ok(false)
            }
        }
    }

    fn delete(&mut self, libraries: &[LibraryId]) -> std::result::Result<(), Ended> {
        if !self.tidied {
            match self.stores.give_up_parts(libraries) {
                Ok(()) => self.tidied = true,
                Err(e) => {
                    self.deleting.failed(told(e)?);
                    return Ok(());
                }
            }
        }
        for lib in libraries {
            let notes = match self.stores.leaving(lib) {
                Ok(notes) => notes,
                Err(e) => {
                    self.deleting.failed(told(e)?);
                    return Ok(());
                }
            };
            for original in notes {
                self.go_on()?;
                if let Err(e) = self.stores.let_go(lib, &original) {
                    self.deleting.failed(told(e)?);
                    return Ok(());
                }
            }
        }
        self.deleting.worked();
        Ok(())
    }

    /// Whether some that can go are left.
    fn send(&mut self, libraries: &[LibraryId]) -> std::result::Result<bool, Ended> {
        if !self.sending.is_due() {
            return Ok(false);
        }
        let mut waiting = match self.waiting(libraries) {
            Ok(waiting) => waiting,
            Err(e) => {
                self.sending.failed(told(e)?);
                return Ok(false);
            }
        };
        waiting.retain(|(_, w)| !w.sent);
        self.failed
            .retain(|one, _| waiting.iter().any(|(lib, w)| (lib, &w.original) == (&one.0, &one.1)));
        let failed = &self.failed;
        waiting.sort_by_cached_key(|(lib, w)| {
            let failures = failed.get(&(lib.clone(), w.original.clone())).copied().unwrap_or(0);
            (failures, w.since, w.original.clone())
        });
        let mut ready = Vec::new();
        while ready.len() <= PART && !waiting.is_empty() {
            let rest = waiting.split_off(waiting.len().min(ASKED));
            let asked = std::mem::replace(&mut waiting, rest);
            ready.extend(self.writer.run(|inst| named(inst, asked)).map_err(|_| Ended)?);
        }
        let more = ready.len() > PART;
        for (lib, original, hash) in ready.into_iter().take(PART) {
            self.go_on()?;
            let moved = self.stores.send_original(&lib, &original);
            let why = match moved {
                Ok(Moved::Done) => {
                    failpoint::hit("mover.sent");
                    self.failed.remove(&(lib, original));
                    self.sending.worked();
                    continue;
                }
                // Gone or changed meanwhile: its note is seen at the next look.
                Ok(Moved::NothingHere) => continue,
                Ok(Moved::Overtaken) => {
                    self.stores.stir_mover();
                    continue;
                }
                Ok(Moved::Differs) => self.send_anew(&lib, &original, &hash)?,
                Err(e) => told(e)?,
            };
            *self.failed.entry((lib, original)).or_default() += 1;
            self.sending.failed(why);
            if self.sending.given_up_for_now() {
                return Ok(false);
            }
        }
        // After a failure the short pause comes first.
        Ok(more && self.sending.until.is_none())
    }

    /// Removes what is in the storage as well, once nothing more is to be made from it, it has
    /// stayed for a day, or the room is needed.
    fn drop_sent(&self, libraries: &[LibraryId]) -> std::result::Result<(), Ended> {
        let sent = |mut all: Vec<(LibraryId, Waiting)>| {
            all.retain(|(_, w)| w.sent);
            all.sort_by_key(|(_, w)| w.since);
            all
        };
        let mut rest = self.waiting(libraries).map(sent).or_else(|e| told(e).map(|_| Vec::new()))?;
        let now = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs() as i64);
        while !rest.is_empty() {
            let later = rest.split_off(rest.len().min(ASKED));
            let asked = std::mem::replace(&mut rest, later);
            let since: HashMap<Locator, Option<Timestamp>> = asked.iter().map(|(_, w)| (w.original.clone(), w.since)).collect();
            for (lib, original, hash) in self.writer.run(|inst| named(inst, asked)).map_err(|_| Ended)? {
                self.go_on()?;
                let day = since[&original].is_none_or(|t| now - t.unix_seconds() > STAYS);
                let goes = day || self.stores.is_tight().or_else(|e| told(e).map(|_| false))? || (self.is_used_up)(&lib, &hash);
                if goes && let Err(e) = self.stores.drop_sent(&lib, &original) {
                    told(e)?;
                }
            }
        }
        Ok(())
    }

    /// The storage has a file in the place of `original` that is not it. It goes if the copy here is
    /// whole, which is then sent at the next look; what is said of it.
    fn send_anew(&self, lib: &LibraryId, original: &Locator, hash: &ContentHash) -> std::result::Result<String, Ended> {
        if read_back(&self.stores, lib, original, hash) != ReadBack::Matches {
            return Ok("an original is damaged both here and in the storage; look for it in a backup".into());
        }
        match self.stores.send_anew(lib, original) {
            Ok(()) => Ok("the storage has a damaged file in the place of an original".into()),
            Err(e) => told(e),
        }
    }

    fn waiting(&self, libraries: &[LibraryId]) -> std::result::Result<Vec<(LibraryId, Waiting)>, StoreError> {
        let mut all = Vec::new();
        for lib in libraries {
            all.extend(self.stores.waiting(lib)?.into_iter().map(|w| (lib.clone(), w)));
        }
        Ok(all)
    }

    /// Says why nothing goes on, once each time that begins.
    fn publish(&self) {
        let stuck = [
            (&self.sending, NOT_MOVED),
            (&self.asking, if self.owned.is_none() { NOT_MOVED } else { NOT_ASKED }),
            (&self.deleting, "nothing can be deleted in the storage"),
        ];
        let problem = (stuck.into_iter())
            .find(|(pace, _)| pace.given_up_for_now())
            .map(|(pace, what)| format!("{what}: {}", pace.why));
        let before = std::mem::replace(&mut *self.problem.lock().unwrap_or_else(|e| e.into_inner()), problem.clone());
        if before.is_some() == problem.is_some() {
            return;
        }
        let _ = self.writer.run(move |inst| {
            match (before, problem) {
                (None, Some(problem)) => (inst.env.warn)(&format!("{problem}; it is tried again")),
                (Some(_), None) => (inst.env.notice)("the storage of the originals works again"),
                _ => {}
            }
            Ok(())
        });
    }
}

/// What went wrong in words, or that the thread is to end.
fn told(e: StoreError) -> std::result::Result<String, Ended> {
    match e {
        StoreError::Fenced(_) => Err(Ended),
        e => Ok(e.to_string()),
    }
}

fn own_libraries(inst: &Instance) -> Vec<LibraryDoc> {
    let own = inst.libraries().iter().filter(|l| inst.stores().has_storage(&l.library_id));
    own.cloned().collect()
}

/// Those a sidecar names, with their content. The upload sweep has yet to deal with any other.
fn named(inst: &Instance, waiting: Vec<(LibraryId, Waiting)>) -> Result<Vec<(LibraryId, Locator, ContentHash)>> {
    let mut out = Vec::with_capacity(waiting.len());
    for (lib, w) in waiting {
        if let Some(hash) = index::blob_at(inst.index().conn(), &lib, &w.original)? {
            out.push((lib, w.original, hash));
        }
    }
    Ok(out)
}

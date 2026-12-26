//! The mover: a thread of its own that sends the originals of an encrypted data directory to its
//! storage and removes the local copies, and deletes there what was purged or put back (OpenSpec
//! `s3-originals`). Nobody waits for it, and it alone changes the storage.
//!
//! It keeps no list. What still lies in the data directory is what still has to go, and a note is
//! what still has to be deleted, so a restart goes on where the last run ended.

use crate::watch::remove::{ReadBack, read_back};
use crate::{Error, Instance, Result, Writer};
use fotela_index as index;
use fotela_protocol::{ContentHash, LibraryDoc, LibraryId, Locator, Timestamp};
use fotela_store::{Moved, StoreError, Stores, Waiting};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Originals sent before the notes and the waiting area are looked at again.
const PART: usize = 64;
/// Asked about at once whether a sidecar names them.
const ASKED: usize = 1000;
/// Failures in a row before the pauses get long.
const TRIES: u32 = 3;
/// A look without anybody having asked for one.
const LOOK_EVERY: Duration = Duration::from_secs(60);

/// What waits, as of the last look.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize)]
pub struct MoverStatus {
    /// Originals whose only copy is in the data directory.
    pub waiting: u64,
    /// How much room they take there.
    pub bytes: u64,
    /// Since when the first of them waits.
    pub oldest: Option<Timestamp>,
    /// Files in the storage that are still to be deleted.
    pub leaving: u64,
    /// Why nothing is sent or deleted at the moment, in words.
    pub problem: Option<String>,
}

/// The running mover. Dropping it has the thread end, without waiting for it: it may stand in the
/// middle of a long video, and may be stopped anywhere.
pub struct MoverHandle {
    stop: Arc<AtomicBool>,
    shown: Arc<Mutex<MoverStatus>>,
    stores: Stores,
}

impl MoverHandle {
    /// None where the originals stay in the data directory.
    pub fn start(writer: &Writer) -> Result<Option<Self>> {
        let made = writer.run(|inst| {
            let pause = Duration::from_millis(inst.tuning().originals_pause_ms);
            if inst.stores().moves_at_once() {
                return Ok(((None, None), pause));
            }
            let two = (inst.stores().moving()?, inst.stores().moving()?);
            Ok((two, pause))
        })?;
        let ((Some(stores), Some(own)), pause) = made else {
            return Ok(None);
        };
        let (stop, shown) = (Arc::<AtomicBool>::default(), Arc::<Mutex<MoverStatus>>::default());
        let mover = Mover {
            writer: writer.clone(),
            stores: own,
            stop: stop.clone(),
            shown: shown.clone(),
            sending: Pace::new(pause),
            deleting: Pace::new(pause),
            tidied: false,
            failed: HashMap::new(),
        };
        std::thread::Builder::new()
            .name("fotela-mover".into())
            .spawn(move || mover.run())
            .map_err(|e| Error::Environment(format!("cannot start the mover: {e}")))?;
        Ok(Some(Self { stop, shown, stores }))
    }

    pub fn status(&self) -> MoverStatus {
        self.shown.lock().unwrap_or_else(|e| e.into_inner()).clone()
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

/// The thread is to end: it was asked to, or this process may write no more.
struct Ended;

struct Mover {
    writer: Writer,
    stores: Stores,
    stop: Arc<AtomicBool>,
    shown: Arc<Mutex<MoverStatus>>,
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
            let due = [&self.sending, &self.deleting].into_iter().filter_map(|pace| pace.until);
            let wait = due.min().map(|until| until.saturating_duration_since(Instant::now()));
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
                self.stores.open_library(library);
            }
            let libraries: Vec<LibraryId> = libraries.into_iter().map(|l| l.library_id).collect();
            self.delete(&libraries)?;
            let more = self.send(&libraries)?;
            self.publish(&libraries);
            if !more {
                return Ok(());
            }
        }
    }

    fn delete(&mut self, libraries: &[LibraryId]) -> std::result::Result<(), Ended> {
        if !self.deleting.is_due() {
            return Ok(());
        }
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
            let moved = self.stores.move_original(&lib, &original);
            let why = match moved {
                Ok(Moved::Done) => {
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

    fn publish(&self, libraries: &[LibraryId]) {
        let Ok(waiting) = self.waiting(libraries) else { return };
        let leaving = libraries
            .iter()
            .filter_map(|lib| self.stores.leaving(lib).ok())
            .map(|notes| notes.len() as u64)
            .sum();
        let stuck = [
            (&self.sending, "originals cannot be moved to the storage"),
            (&self.deleting, "nothing can be deleted in the storage"),
        ];
        let problem = (stuck.into_iter())
            .find(|(pace, _)| pace.given_up_for_now())
            .map(|(pace, what)| format!("{what}: {}", pace.why));
        *self.shown.lock().unwrap_or_else(|e| e.into_inner()) = MoverStatus {
            waiting: waiting.len() as u64,
            bytes: waiting.iter().map(|(_, w)| w.bytes).sum(),
            oldest: waiting.iter().filter_map(|(_, w)| w.since).min(),
            leaving,
            problem,
        };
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

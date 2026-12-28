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
use fotela_store::s3::{Cause, Ill};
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
/// When an original that is damaged both here and in the storage is looked at again.
const DAMAGED_AGAIN: Duration = Duration::from_secs(3600);
/// An original that was sent stays no longer than this for what is still to be made from it.
const STAYS: i64 = 24 * 3600;

/// What waits for the storage.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MoverStatus {
    pub waits: Waits,
    pub problem: Option<Problem>,
    /// Originals whose only copy here is damaged, and the one in the storage too.
    pub damaged: u64,
}

/// What keeps the storage from being used as it should.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trouble {
    /// Nothing can be asked of it. An original that is only there cannot be opened.
    Away(Cause),
    /// It answers, and stores nothing.
    TakesNothing(Option<Cause>),
    DeletesNothing,
    /// It does not say whose the folder is, so nothing is deleted there, and nothing sent where that
    /// was never known.
    OwnerUnknown,
    /// The originals cannot be read here, which is no fault of the storage.
    NotRead,
    /// It fails now and then, more often than it should.
    Often,
    /// The thread that moves the originals has ended.
    Ended,
}

impl Trouble {
    /// One word for programs.
    pub fn word(self) -> &'static str {
        match self {
            Trouble::Away(cause) | Trouble::TakesNothing(Some(cause)) => match cause {
                Cause::NoAnswer => "no_answer",
                Cause::Key => "key",
                Cause::NoBucket => "no_bucket",
                Cause::Full => "full",
                Cause::Clock => "clock",
                Cause::Strange => "strange",
            },
            Trouble::TakesNothing(None) => "takes_nothing",
            Trouble::DeletesNothing => "deletes_nothing",
            Trouble::OwnerUnknown => "owner_unknown",
            Trouble::NotRead => "not_read",
            Trouble::Often => "often",
            Trouble::Ended => "ended",
        }
    }

    /// The one that `word` stands for.
    pub fn named(word: &str) -> Option<Self> {
        let causes = [
            Cause::NoAnswer,
            Cause::Key,
            Cause::NoBucket,
            Cause::Full,
            Cause::Clock,
            Cause::Strange,
        ];
        let others = [
            Trouble::TakesNothing(None),
            Trouble::DeletesNothing,
            Trouble::OwnerUnknown,
            Trouble::NotRead,
            Trouble::Often,
            Trouble::Ended,
        ];
        let mut all = causes.into_iter().map(Trouble::Away).chain(others);
        all.find(|trouble| trouble.word() == word)
    }

    /// What is wrong and what to look at, after "the storage of the originals".
    pub fn said(self) -> &'static str {
        match self {
            Trouble::Away(cause) | Trouble::TakesNothing(Some(cause)) => match cause {
                Cause::NoAnswer => "does not answer",
                Cause::Key => {
                    "refuses the key: look at key_file under [originals] in config.toml, and whether the key may read, write, list and delete there"
                }
                Cause::NoBucket => "has no such bucket: look at [originals] in config.toml",
                Cause::Full => "is full",
                Cause::Clock => "finds the time of this computer wrong: set its clock",
                Cause::Strange => "does not answer as S3 does: look at endpoint and region under [originals] in config.toml",
            },
            Trouble::TakesNothing(None) => "answers and takes no photo: it may be full, or the key may not write there",
            Trouble::DeletesNothing => "does not delete what was deleted here: the key may lack the right to",
            Trouble::OwnerUnknown => {
                "does not say which server the folder belongs to, so nothing is deleted there and new photos may stay here"
            }
            Trouble::NotRead => "gets nothing more, as the originals cannot be read here: look at the disk of this server",
            Trouble::Often => "fails often",
            Trouble::Ended => "is not used any more, as what moves the originals has ended: start the server again",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    pub trouble: Trouble,
    /// The newest failure as the storage or the connection told it.
    pub why: String,
    pub since: Option<SystemTime>,
}

impl std::fmt::Display for Problem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "the storage of the originals {}", self.trouble.said())?;
        match self.why.as_str() {
            "" => Ok(()),
            why => write!(f, " ({why})"),
        }
    }
}

/// What the thread tells of itself.
#[derive(Default)]
struct Told {
    sending: Option<Why>,
    deleting: Option<Why>,
    asking: Option<Why>,
    damaged: u64,
}

/// What went wrong in words.
#[derive(Debug, Clone, Default)]
struct Why {
    text: String,
    /// On this computer, and not in the storage.
    here: bool,
    at: Option<Instant>,
}

/// The one thing to say of the storage: first what stops the most.
fn problem_of(stores: &Stores, told: &Told) -> Option<Problem> {
    let ill = stores.storage_ill();
    let away = ill.as_ref().filter(|ill| !ill.at_times);
    let stuck = |trouble| {
        move |why: &Why| match why.here {
            true => (Trouble::NotRead, why.text.clone(), None),
            false => (trouble, why.text.clone(), None),
        }
    };
    // What failed in an outage that is over tells nothing, and the thread may not have looked since.
    let back = stores.storage_back_at();
    let still = |why: &&Why| why.here || back.is_none() || why.at > back;
    let of_ill = |trouble| move |ill: &Ill| (trouble, ill.why.clone(), Some(ill.since));
    let refused = || stores.storage_stores_nothing_by().filter(|cause| *cause != Cause::NoAnswer);
    let (trouble, why, since) = (away.map(|ill| of_ill(Trouble::Away(ill.cause))(ill)))
        .or_else(|| {
            told.sending
                .as_ref()
                .filter(still)
                .map(|why| stuck(Trouble::TakesNothing(refused()))(why))
        })
        .or_else(|| {
            // Whose a new folder is cannot be written down where nothing is stored.
            let trouble = match stores.storage_stores_nothing_by() {
                Some(_) => Trouble::TakesNothing(refused()),
                None => Trouble::OwnerUnknown,
            };
            told.asking.as_ref().filter(still).map(stuck(trouble))
        })
        .or_else(|| told.deleting.as_ref().filter(still).map(stuck(Trouble::DeletesNothing)))
        .or_else(|| ill.as_ref().map(of_ill(Trouble::Often)))?;
    Some(Problem { trouble, why, since })
}

/// Whether nothing more is to be made from an original, so that it need not stay in the data
/// directory once it is in the storage.
pub type IsUsedUp = Box<dyn Fn(&LibraryId, &ContentHash) -> bool + Send>;

/// The running mover. Dropping it has the thread end, without waiting for it: it may stand in the
/// middle of a long video, and may be stopped anywhere.
pub struct MoverHandle {
    stop: Arc<AtomicBool>,
    told: Arc<Mutex<Told>>,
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
        let (stop, told) = (Arc::<AtomicBool>::default(), Arc::<Mutex<Told>>::default());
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
            told: told.clone(),
            said: None,
            back: None,
            damaged: HashMap::new(),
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
            told,
            stores,
            pause,
            taken_over,
            thread,
        }))
    }

    /// Counts what waits now: the mover may stand in one long video.
    pub fn status(&self) -> Result<MoverStatus> {
        let told = self.told.lock().unwrap_or_else(|e| e.into_inner());
        let ended = || Problem {
            trouble: Trouble::Ended,
            why: String::new(),
            since: None,
        };
        let problem = match self.thread.is_finished() {
            true => Some(ended()),
            false => problem_of(&self.stores, &told),
        };
        Ok(MoverStatus {
            waits: self.stores.waits()?,
            problem,
            damaged: told.damaged,
        })
    }

    /// Why this server has to end, once another data directory has taken the folder over.
    pub fn taken_over(&self) -> Option<&'static str> {
        self.taken_over.load(Ordering::SeqCst).then_some(ANOTHERS)
    }

    /// Whether originals that are only in the storage cannot be opened now. Reads nothing.
    pub fn is_away(&self) -> bool {
        self.stores.storage_ill().is_some_and(|ill| !ill.at_times)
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
    why: Why,
}

impl Pace {
    fn new(pause: Duration) -> Self {
        Self {
            pause,
            failures: 0,
            until: None,
            why: Why::default(),
        }
    }

    fn is_due(&self) -> bool {
        self.until.is_none_or(|until| Instant::now() >= until)
    }

    fn worked(&mut self) {
        (self.failures, self.until) = (0, None);
    }

    fn failed(&mut self, why: Why) {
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
    told: Arc<Mutex<Told>>,
    /// What was last said of the storage.
    said: Option<Trouble>,
    /// When it had last come back after it was away, at the last look.
    back: Option<Instant>,
    /// Damaged here and in the storage, and when that was found.
    damaged: HashMap<(LibraryId, Locator), Instant>,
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
            let greets = self.stores.storage_greeted_in(self.pause);
            let wait = due
                .into_iter()
                .flatten()
                .min()
                .map(|until| until.saturating_duration_since(Instant::now()));
            self.stores
                .wait_for_mover(wait.unwrap_or(LOOK_EVERY).min(greets).min(LOOK_EVERY));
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
            self.greet();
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

    /// Asks the storage whether it answers when nothing else has for a while, so that it is known
    /// before somebody wants a photo. Once it is back, what waits need not wait for its pause.
    fn greet(&mut self) {
        if self.stores.storage_greeted_in(self.pause).is_zero() {
            self.stores.greet_storage();
        }
        let back = self.stores.storage_back_at();
        if std::mem::replace(&mut self.back, back) != back {
            self.sending.worked();
            self.deleting.worked();
            self.asking.worked();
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
        let ours = self.is_still_ours()?;
        Ok(ours && deletes)
    }

    /// Asks whose the folder is now. False when that cannot be told.
    fn is_still_ours(&mut self) -> std::result::Result<bool, Ended> {
        match self.stores.owner() {
            Ok(Owner::This) => {
                self.owned = Some(Instant::now());
                self.asking.worked();
                Ok(true)
            }
            Ok(Owner::Another) => {
                self.taken_over.store(true, Ordering::SeqCst);
                Err(Ended)
            }
            Err(e) => {
                self.asking.failed(told(e)?);
                self.stores.greet_storage();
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
                    self.stores.greet_storage();
                    return Ok(());
                }
            }
        }
        for lib in libraries {
            let notes = match self.stores.leaving(lib) {
                Ok(notes) => notes,
                Err(e) => {
                    self.deleting.failed(told(e)?);
                    self.stores.greet_storage();
                    return Ok(());
                }
            };
            for original in notes {
                self.go_on()?;
                if self.owned.is_none_or(|at| at.elapsed() >= LOOK_EVERY.min(self.pause)) && !self.is_still_ours()? {
                    return Ok(());
                }
                if let Err(e) = self.stores.let_go(lib, &original) {
                    self.deleting.failed(told(e)?);
                    self.stores.greet_storage();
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
        self.damaged
            .retain(|one, _| waiting.iter().any(|(lib, w)| (lib, &w.original) == (&one.0, &one.1)));
        self.failed
            .retain(|one, _| waiting.iter().any(|(lib, w)| (lib, &w.original) == (&one.0, &one.1)));
        // It may have been put back whole meanwhile.
        let looked_at = |found: &Instant| found.elapsed() < DAMAGED_AGAIN;
        waiting.retain(|(lib, w)| !self.damaged.get(&(lib.clone(), w.original.clone())).is_some_and(looked_at));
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
                Ok(Moved::Differs) => match self.send_anew(&lib, &original, &hash)? {
                    Some(why) => why,
                    None => {
                        self.damaged.insert((lib, original), Instant::now());
                        continue;
                    }
                },
                Err(e) => told(e)?,
            };
            *self.failed.entry((lib, original)).or_default() += 1;
            self.sending.failed(why);
            // It may be away, or only take nothing.
            self.stores.greet_storage();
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
    /// whole, which is then sent at the next look; what is said of it. None: neither is whole.
    fn send_anew(&self, lib: &LibraryId, original: &Locator, hash: &ContentHash) -> std::result::Result<Option<Why>, Ended> {
        if read_back(&self.stores, lib, original, hash) != ReadBack::Matches {
            return Ok(None);
        }
        match self.stores.send_anew(lib, original) {
            Ok(()) => Ok(Some(Why {
                text: "it has a damaged file in the place of an original".into(),
                here: false,
                at: Some(Instant::now()),
            })),
            Err(e) => told(e).map(Some),
        }
    }

    fn waiting(&self, libraries: &[LibraryId]) -> std::result::Result<Vec<(LibraryId, Waiting)>, StoreError> {
        let mut all = Vec::new();
        for lib in libraries {
            all.extend(self.stores.waiting(lib)?.into_iter().map(|w| (lib.clone(), w)));
        }
        Ok(all)
    }

    /// Writes to the log what is wrong with the storage: once when that begins, when it becomes
    /// something else, and when it is over.
    fn publish(&mut self) {
        let given_up = |pace: &Pace| pace.given_up_for_now().then(|| pace.why.clone());
        let mut told = self.told.lock().unwrap_or_else(|e| e.into_inner());
        let damaged = self.damaged.len() as u64;
        let more_damaged = damaged > told.damaged;
        *told = Told {
            sending: given_up(&self.sending),
            deleting: given_up(&self.deleting),
            asking: given_up(&self.asking),
            damaged,
        };
        let problem = problem_of(&self.stores, &told);
        drop(told);
        let now = problem.as_ref().map(|problem| problem.trouble);
        let before = std::mem::replace(&mut self.said, now);
        if before == now && !more_damaged {
            return;
        }
        let _ = self.writer.run(move |inst| {
            if more_damaged {
                (inst.env.warn)(&format!(
                    "originals damaged both here and in the storage: {damaged}; `fotela verify --full` says which, and a backup may have them whole"
                ));
            }
            match problem {
                Some(problem) if before != now => (inst.env.warn)(&format!("{problem}; fotela goes on trying")),
                None if before.is_some() => (inst.env.notice)("the storage of the originals works again"),
                _ => {}
            }
            Ok(())
        });
    }
}

/// What went wrong in words, or that the thread is to end.
fn told(e: StoreError) -> std::result::Result<Why, Ended> {
    match e {
        StoreError::Fenced(_) => Err(Ended),
        e => Ok(Why {
            here: !matches!(e, StoreError::Unreachable(_)),
            text: e.to_string(),
            at: Some(Instant::now()),
        }),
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

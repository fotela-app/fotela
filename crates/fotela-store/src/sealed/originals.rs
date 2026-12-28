//! Where the originals of one library lie: in a folder of the data directory, and where a storage
//! is set up, there once they were moved. A move changes no locator: whoever reads looks in the
//! folder first and in the storage second.
//!
//! Only [`Originals::move_out`] and [`Originals::carry_out`] change the storage, and one thread
//! calls them. Everybody else leaves a note: an empty file with the original's name in `.leaving/`,
//! which says that the file of this name in the storage has to go.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fs::{self, File};
use std::io::{self, ErrorKind, Read, Seek, SeekFrom};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant, SystemTime};

use fotela_seal::{ContainerReader, Kind, Scope};

use super::folder::{Folder, names};
use super::owner::Newest;
use crate::fsutil::{io_err, remove_optional, sync_dir};
use crate::s3::{Client, Fault, Put, RemoteFile, fault_in};
use crate::{BlobRead, Fence, Result, StoreError, is_damage};

/// The notes of what is to be deleted in the storage.
const LEAVING: &str = ".leaving";

/// A storage for originals, shared by every store of one data directory.
pub struct Storage {
    pub(crate) client: Arc<Client>,
    /// Held while a local file and its note change together. Never while the network is waited for.
    changing: Mutex<()>,
    /// `<library>/<name>` of the originals that were found missing or damaged there since the start.
    doubtful: Mutex<HashSet<String>>,
    /// The same of those that are known to be there and still lie here too.
    sent: Mutex<HashSet<String>>,
    begun: SystemTime,
    pub(super) newest_owner: Mutex<Newest>,
    /// Until when nobody who reads asks, because it kept somebody waiting for nothing.
    quiet: Mutex<Option<Instant>>,
    /// How often reading failed because of the storage, and not of the file.
    failed_reads: AtomicU64,
    /// Whether there may be something for the mover to do, and what wakes it.
    stirred: (Mutex<bool>, Condvar),
    /// How many bytes may wait to be moved; none for what [`usual_limit`] says.
    limit: Option<u64>,
    /// Bytes of files that were let in and do not wait yet.
    promised: AtomicU64,
    /// Held while it is judged whether one more is let in.
    judging: Mutex<()>,
    /// When somebody was last told to come later. Who puts files back lets them go first.
    turned_away: Mutex<Option<Instant>>,
    at_once: bool,
}

/// How much may wait where nobody has set it: 10 GB, or a fifth of the room that would be free with
/// nothing waiting where that is less.
fn usual_limit(room: Option<u64>) -> u64 {
    const MOST: u64 = 10_000_000_000;
    room.map_or(MOST, |room| MOST.min(room / 5))
}

/// Whose file is to wait for the storage.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Turn {
    /// A person's, a watched folder's, another service's.
    Usual,
    /// One that is put back from a backup. There may be a whole library of them, for days, and what
    /// else comes in goes first: they fill no more than half of what may wait, and nothing for as long
    /// as [`GIVES_WAY`] after another was told to come later.
    Last,
}

/// Longer than an upload that was told to come later stays away (30 seconds).
const GIVES_WAY: Duration = Duration::from_secs(90);

/// Room for a file among those that wait for the storage, kept until this is dropped. By then the
/// file waits, or does not come.
#[derive(Default)]
pub struct Promised(Option<(Arc<Storage>, u64)>);

impl Drop for Promised {
    fn drop(&mut self) {
        if let Some((storage, bytes)) = &self.0 {
            storage.promised.fetch_sub(*bytes, Ordering::SeqCst);
        }
    }
}

impl Storage {
    /// Below `client`'s folder. Connects to nothing yet.
    pub fn new(client: Client) -> Arc<Self> {
        Arc::new(Self {
            client: Arc::new(client),
            changing: Mutex::default(),
            doubtful: Mutex::default(),
            sent: Mutex::default(),
            begun: SystemTime::now(),
            newest_owner: Mutex::default(),
            quiet: Mutex::default(),
            failed_reads: AtomicU64::new(0),
            stirred: Default::default(),
            limit: None,
            promised: AtomicU64::new(0),
            judging: Mutex::default(),
            turned_away: Mutex::default(),
            at_once: false,
        })
    }

    /// With at most `limit` bytes waiting to be moved. Called before anybody else has it.
    pub fn limited(mut self: Arc<Self>, limit: Option<u64>) -> Arc<Self> {
        Arc::get_mut(&mut self).expect("nobody else has it yet").limit = limit;
        self
    }

    fn limit_now(&self, waiting: u64, free: impl FnOnce() -> Result<Option<u64>>) -> Result<u64> {
        Ok(match self.limit {
            Some(limit) => limit,
            None => usual_limit(free()?.map(|free| free.saturating_add(waiting))),
        })
    }

    /// Whether a reader may ask. While the storage keeps those who ask waiting, one at a time tries
    /// it and the others are told so at once: each of them would hold up something else.
    fn may_be_asked(&self) -> Result<()> {
        let mut quiet = self.quiet.lock().unwrap();
        let now = Instant::now();
        match *quiet {
            Some(until) if now < until => {
                return Err(StoreError::Unreachable("it did not answer a moment ago".into()));
            }
            // Longer than this one can take to find out.
            Some(_) => *quiet = Some(now + self.client.piece() * 4),
            None => {}
        }
        Ok(())
    }

    fn answered(&self) {
        *self.quiet.lock().unwrap() = None;
    }

    /// Reading failed after `waited`. A storage that says so quickly holds up nobody.
    fn failed_to_answer(&self, waited: Duration, fault: &Fault) -> StoreError {
        let piece = self.client.piece();
        *self.quiet.lock().unwrap() = (waited >= piece / 6).then(|| Instant::now() + piece / 3);
        self.doubt_it();
        StoreError::Unreachable(fault.to_string())
    }

    /// Asks for a file that is not there, only to see whether the storage answers. Waits for the
    /// network.
    pub fn greet(&self) {
        if self.client.greet().is_ok() {
            self.answered();
        }
    }

    /// When it is to be greeted, where that is done after `pause` without a read: sooner while it
    /// is not clear whether it is away.
    pub fn greeted_in(&self, pause: Duration) -> Duration {
        let health = self.client.health();
        let pause = if health.is_doubtful() { pause / 30 } else { pause };
        health.unread_for().map_or(Duration::ZERO, |past| pause.saturating_sub(past))
    }

    /// Has the mover find out whether the storage is away, once a read failed.
    fn doubt_it(&self) {
        self.failed_reads.fetch_add(1, Ordering::SeqCst);
        if self.client.health().is_doubtful() {
            self.stir();
        }
    }

    /// Goes up whenever reading an original fails because of the storage. A decoder says only that
    /// a file is of no use to it: whoever sees this go up meanwhile knows better.
    pub fn failed_reads(&self) -> u64 {
        self.failed_reads.load(Ordering::SeqCst)
    }

    /// Whether more than half of what may lie here does, so that nothing should stay for longer
    /// than it must.
    pub fn is_tight(&self, waiting: u64, free: impl FnOnce() -> Result<Option<u64>>) -> Result<bool> {
        Ok(waiting > self.limit_now(waiting, free)? / 2)
    }

    /// Lets a file of `bytes` in, unless too much would wait then; none when it has to come later.
    /// Any file is let in while nothing waits, or one larger than the limit never would be.
    /// `waiting` counts what waits and `free` says how much room is left on the disk.
    pub fn promise(
        self: &Arc<Self>,
        bytes: u64,
        turn: Turn,
        waiting: impl FnOnce() -> Result<u64>,
        free: impl FnOnce() -> Result<Option<u64>>,
    ) -> Result<Option<Promised>> {
        let _judging = self.judging.lock().unwrap();
        // Before those that wait are counted: one that begins to wait meanwhile counts twice, not never.
        let promised = self.promised.load(Ordering::SeqCst);
        let waiting = waiting()?;
        let limit = self.limit_now(waiting, free)?;
        let before = waiting.saturating_add(promised);
        let mut turned_away = self.turned_away.lock().unwrap();
        let limit = match turn {
            Turn::Usual => limit,
            Turn::Last if turned_away.is_some_and(|at| at.elapsed() < GIVES_WAY) => return Ok(None),
            Turn::Last => limit / 2,
        };
        if before > 0 && before.saturating_add(bytes) > limit {
            if turn == Turn::Usual {
                *turned_away = Some(Instant::now());
            }
            return Ok(None);
        }
        self.promised.fetch_add(bytes, Ordering::SeqCst);
        Ok(Some(Promised(Some((self.clone(), bytes)))))
    }

    pub fn moves_at_once(&self) -> bool {
        self.at_once
    }

    /// Wakes the mover.
    pub fn stir(&self) {
        *self.stirred.0.lock().unwrap() = true;
        self.stirred.1.notify_all();
    }

    /// For the mover: until somebody stirs it, or `most` has passed.
    pub fn wait(&self, most: Duration) {
        let stirred = self.stirred.0.lock().unwrap();
        let (mut stirred, _) = self.stirred.1.wait_timeout_while(stirred, most, |stirred| !*stirred).unwrap();
        *stirred = false;
    }

    /// For tests: every original is moved, and every note carried out, before the call that wrote
    /// it returns. So whoever forgot that an original may be elsewhere is found.
    pub fn moving_at_once(client: Client) -> Arc<Self> {
        let mut storage = Self::new(client);
        Arc::get_mut(&mut storage).expect("nobody else has it yet").at_once = true;
        storage
    }
}

#[derive(Clone)]
pub(super) struct Originals {
    /// All of them, or with a storage those that were not moved yet.
    pub local: Folder,
    there: Option<There>,
}

/// The library's own folder in the storage.
#[derive(Clone)]
struct There {
    storage: Arc<Storage>,
    library: String,
}

/// What can be said of an original without asking its storage.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Known {
    /// It lies in the data directory with this length of content.
    Here(u64),
    /// It is in its storage, as far as anybody has seen since the start.
    There,
    /// It is in neither place, or was found missing or damaged.
    Lost,
}

/// An original in the data directory whose library has a storage.
pub(super) struct Local {
    pub id: String,
    /// Of the file as it lies here.
    pub bytes: u64,
    pub since: Option<SystemTime>,
    /// Known to be in the storage as well.
    pub sent: bool,
}

/// What became of an original that was to be moved to the storage.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Moved {
    /// It is there.
    Done,
    /// There was none here.
    NothingHere,
    /// Another file has its name there, or a damaged one. The one here stays.
    Differs,
    /// It was purged or put back meanwhile, and its note says what comes next. The one here was
    /// not touched.
    Overtaken,
}

/// A sealed original, wherever it lies.
pub(super) enum SealedFile {
    Here(File),
    There(Box<RemoteFile>),
}

impl Read for SealedFile {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match self {
            SealedFile::Here(file) => file.read(buf),
            SealedFile::There(file) => file.read(buf),
        }
    }
}

impl Seek for SealedFile {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        match self {
            SealedFile::Here(file) => file.seek(to),
            SealedFile::There(file) => file.seek(to),
        }
    }
}

/// An original that is being read. Damage that shows on the way is remembered.
pub(super) struct Opened {
    reader: ContainerReader<SealedFile>,
    /// Where it is remembered, for one that lies in the storage.
    there: Option<(There, String)>,
}

impl Read for Opened {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.reader.read(buf).inspect_err(|e| {
            let Some((there, id)) = &self.there else { return };
            if fault_in(e).is_some() {
                there.storage.doubt_it();
            } else if is_damage(e) {
                there.doubt(id);
            }
        })
    }
}

impl Seek for Opened {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        self.reader.seek(to)
    }
}

/// The file of an encrypted original is never lent: its bytes are not the original's.
impl BlobRead for Opened {}

fn unreachable(fault: Fault) -> StoreError {
    StoreError::Unreachable(fault.to_string())
}

fn is_missing(e: &StoreError) -> bool {
    matches!(e, StoreError::Io { source, .. } if source.kind() == ErrorKind::NotFound)
}

impl There {
    fn name(&self, id: &str) -> String {
        format!("{}/{}/{id}", self.library, &id[..2])
    }

    fn client(&self) -> &Arc<Client> {
        &self.storage.client
    }

    fn mark(&self, id: &str) -> String {
        format!("{}/{id}", self.library)
    }

    fn doubt(&self, id: &str) {
        self.storage.doubtful.lock().unwrap().insert(self.mark(id));
    }

    fn is_sent(&self, id: &str) -> bool {
        self.storage.sent.lock().unwrap().contains(&self.mark(id))
    }

    fn trust(&self, id: &str) {
        self.storage.doubtful.lock().unwrap().remove(&self.mark(id));
    }
}

impl Originals {
    pub fn new(local: Folder, library: &str, storage: Option<Arc<Storage>>) -> Self {
        let there = storage.map(|storage| There {
            storage,
            library: library.to_owned(),
        });
        Self { local, there }
    }

    fn leaving(&self) -> PathBuf {
        self.local.root().join(LEAVING)
    }

    /// Leaves the note that the file `id` in the storage has to go.
    fn note(&self, id: &str) -> Result<()> {
        let dir = self.leaving();
        fs::create_dir_all(&dir).map_err(io_err(&dir))?;
        let path = dir.join(id);
        File::create(&path).map_err(io_err(&path))?;
        if let Some(there) = &self.there {
            there.storage.sent.lock().unwrap().remove(&there.mark(id));
        }
        self.local.changed(&dir);
        Ok(())
    }

    fn is_noted(&self, id: &str) -> Result<bool> {
        let path = self.leaving().join(id);
        path.try_exists().map_err(io_err(&path))
    }

    /// Every note there is.
    pub fn notes(&self) -> Result<Vec<String>> {
        let notes = names(&self.leaving(), |t| t.is_file())?;
        Ok(notes.into_iter().filter(|id| self.local.path(id).is_ok()).collect())
    }

    /// The storage's folder, when the original `id` can only be there.
    fn only_there(&self, id: &str) -> Result<Option<&There>> {
        match &self.there {
            Some(there) if self.local.len(id)?.is_none() && !self.is_noted(id)? => Ok(Some(there)),
            _ => Ok(None),
        }
    }

    /// Opens the original `id` if it lies in the data directory, and asks no storage.
    pub fn open_here(&self, scope: &Scope, id: &str) -> Result<Opened> {
        let file = SealedFile::Here(self.local.open(id)?);
        let reader = ContainerReader::open(scope, Kind::Original, id, file).map_err(io_err(&self.local.path(id)?))?;
        Ok(Opened { reader, there: None })
    }

    /// Opens the original `id`: its first and its last piece are looked at.
    pub fn open(&self, scope: &Scope, id: &str) -> Result<Opened> {
        let path = self.local.path(id)?;
        let here = match self.open_here(scope, id) {
            Err(e) if is_missing(&e) => e,
            opened => return opened,
        };
        let Some(there) = self.only_there(id)? else {
            return Err(here);
        };
        there.storage.may_be_asked()?;
        let asked = Instant::now();
        let file = match RemoteFile::open(there.client().clone(), there.name(id)) {
            Ok(file) => SealedFile::There(Box::new(file)),
            Err(Fault::Missing) => {
                there.storage.answered();
                there.doubt(id);
                return Err(here);
            }
            Err(fault) => return Err(there.storage.failed_to_answer(asked.elapsed(), &fault)),
        };
        match ContainerReader::open(scope, Kind::Original, id, file) {
            Ok(reader) => {
                there.storage.answered();
                Ok(Opened {
                    reader,
                    there: Some((there.clone(), id.to_owned())),
                })
            }
            Err(e) => match fault_in(&e) {
                Some(fault) => Err(there.storage.failed_to_answer(asked.elapsed(), fault)),
                None => {
                    there.storage.answered();
                    there.doubt(id);
                    Err(io_err(&path)(e))
                }
            },
        }
    }

    /// The sealed file of the original `id` as it lies, here or in the storage; none when it is
    /// in neither place. Waits for the network.
    pub fn open_sealed(&self, id: &str) -> Result<Option<SealedFile>> {
        let here = || match self.local.open(id) {
            Err(e) if is_missing(&e) => Ok(None),
            file => file.map(|file| Some(SealedFile::Here(file))),
        };
        if let Some(file) = here()? {
            return Ok(Some(file));
        }
        if let Some(there) = self.only_there(id)? {
            match RemoteFile::open(there.client().clone(), there.name(id)) {
                Ok(file) => return Ok(Some(SealedFile::There(Box::new(file)))),
                Err(Fault::Missing) => there.doubt(id),
                Err(fault) => return Err(unreachable(fault)),
            }
        }
        // It may have come back meanwhile.
        here()
    }

    /// How long the file is, sealed as it lies there.
    pub fn len(&self, id: &str) -> Result<Option<u64>> {
        // The mover may remove the one here between the two looks: then it is in the storage.
        for _ in 0..2 {
            if let Some(there) = self.only_there(id)? {
                let len = there.client().len(&there.name(id)).map_err(unreachable)?;
                if len.is_none() {
                    there.doubt(id);
                }
                return Ok(len);
            }
            let len = self.local.len(id)?;
            if len.is_some() || self.there.is_none() {
                return Ok(len);
            }
        }
        Ok(None)
    }

    /// What can be said of the original without asking the storage. The length is of the file as it
    /// lies here.
    pub fn known(&self, id: &str) -> Result<Known> {
        if let Some(len) = self.local.len(id)? {
            return Ok(Known::Here(len));
        }
        let doubted = |there: &There| there.storage.doubtful.lock().unwrap().contains(&there.mark(id));
        Ok(match &self.there {
            Some(there) if !self.is_noted(id)? && !doubted(there) => Known::There,
            _ => Known::Lost,
        })
    }

    /// Remembers that something is wrong with the original `id` in the storage.
    pub fn doubt(&self, id: &str) {
        if let Some(there) = &self.there {
            there.doubt(id);
        }
    }

    /// Removes the original here, and leaves the note for one in the storage. Afterwards nobody
    /// finds it. Lasting once [`Folder::sync`] was called.
    pub fn delete(&self, id: &str) -> Result<()> {
        let Some(there) = &self.there else {
            return self.local.delete(id).map(|_| ());
        };
        self.local.path(id)?;
        let _changing = there.storage.changing.lock().unwrap();
        self.note(id)?;
        self.local.delete(id)?;
        Ok(())
    }

    /// Puts `file`, whose content is flushed, in the place of the original `id`, which is missing
    /// or damaged.
    pub fn replace(&self, id: &str, file: &std::path::Path, flush: bool) -> Result<()> {
        let Some(there) = &self.there else {
            return self.local.put(id, file);
        };
        self.local.path(id)?;
        let _changing = there.storage.changing.lock().unwrap();
        self.note(id)?;
        // The note first: without it a damaged file there would pass for this one.
        if flush {
            sync_dir(&self.leaving())?;
            sync_dir(self.local.root())?;
        }
        self.local.put(id, file)?;
        there.trust(id);
        Ok(())
    }

    /// Every name, each once. Some storages list late: one that was just moved may be missing.
    pub fn list(&self) -> Result<Box<dyn Iterator<Item = Result<String>> + 'static>> {
        match &self.there {
            None => Ok(Box::new(self.local.list()?)),
            Some(there) => Ok(Box::new(self.list_both(there)?.map(|entry| entry.map(|(id, _)| id)))),
        }
    }

    /// The same with how long each file is, sealed as it lies there. Only where there is a storage.
    pub fn lengths(&self) -> Result<impl Iterator<Item = Result<(String, u64)>> + 'static> {
        self.list_both(self.storage_or_none()?)
    }

    fn list_both(&self, there: &There) -> Result<impl Iterator<Item = Result<(String, u64)>> + 'static> {
        // Before the storage is asked, so that none is missed that moves meanwhile.
        let mut here = BTreeMap::new();
        for id in self.local.list()? {
            let id = id?;
            // None for one that was just moved: the storage lists it.
            if let Some(len) = self.local.len(&id)? {
                here.insert(id, len);
            }
        }
        let mut known: BTreeSet<String> = here.keys().cloned().collect();
        known.extend(self.notes()?);
        let (local, prefix) = (self.local.clone(), format!("{}/", there.library));
        let listed = there.client().list(Some(&there.library));
        let listed = listed.filter_map(move |entry| {
            let (name, len) = match entry {
                Ok(entry) => entry,
                Err(fault) => return Some(Err(unreachable(fault))),
            };
            let (shard, id) = name.strip_prefix(&prefix)?.split_once('/')?;
            let is_one = local.path(id).is_ok() && id.starts_with(shard) && !known.contains(id);
            is_one.then(|| Ok((id.to_owned(), len)))
        });
        Ok(here.into_iter().map(Ok).chain(listed))
    }

    /// Deletes the file `id` in the storage and then removes the note that asks for it. Waits for
    /// the network.
    pub fn carry_out(&self, id: &str, flush: bool) -> Result<()> {
        let there = self.storage_or_none()?;
        there.client().delete(&there.name(id)).map_err(unreachable)?;
        let _changing = there.storage.changing.lock().unwrap();
        let path = self.leaving().join(id);
        // For good before anything is sent: a note that comes back after a power cut would delete the
        // original that was put back.
        if remove_optional(&path)? && flush {
            sync_dir(&self.leaving())?;
        }
        Ok(())
    }

    fn storage_or_none(&self) -> Result<&There> {
        (self.there.as_ref()).ok_or(StoreError::Unsupported("moving originals: there is no storage"))
    }

    /// There is something for the mover to do, which [`Storage::moving_at_once`] does here. What
    /// fails stays for the next try.
    pub fn for_the_mover(&self, scope: &Scope, id: &str, flush: bool, fence: &Fence) {
        let Some(there) = &self.there else { return };
        there.storage.stir();
        if there.storage.at_once {
            // On a thread of its own, as this one may be the writer's.
            std::thread::scope(|threads| {
                threads.spawn(|| self.move_out(scope, id, flush, fence));
            });
        }
    }

    /// Has the file `id` in the storage replaced by the one here, which is whole.
    pub fn send_anew(&self, id: &str, flush: bool) -> Result<()> {
        let there = self.storage_or_none()?;
        let _changing = there.storage.changing.lock().unwrap();
        self.note(id)?;
        if flush {
            sync_dir(&self.leaving())?;
            sync_dir(self.local.root())?;
        }
        Ok(())
    }

    /// Those that lie here.
    pub fn waiting(&self) -> Result<Vec<Local>> {
        let mut out = Vec::new();
        for id in self.local.list()? {
            let id = id?;
            let path = self.local.path(&id)?;
            match fs::symlink_metadata(&path) {
                Ok(meta) => out.push(Local {
                    bytes: meta.len(),
                    since: meta.modified().ok(),
                    sent: self.there.as_ref().is_some_and(|there| there.is_sent(&id)),
                    id,
                }),
                Err(e) if e.kind() == ErrorKind::NotFound => {}
                Err(e) => return Err(io_err(&path)(e)),
            }
        }
        Ok(out)
    }

    /// Asks the storage which of the originals here it has. Nothing is changed in either place.
    /// Waits for the network.
    pub fn find_sent(&self, scope: &Scope) -> Result<()> {
        let there = self.storage_or_none()?;
        for local in self.waiting()?.into_iter().filter(|local| !local.sent) {
            if !self.is_noted(&local.id)? && self.holds(there, scope, &local.id)? == Some(true) {
                there.storage.sent.lock().unwrap().insert(there.mark(&local.id));
            }
        }
        Ok(())
    }

    /// Removes the parts of this library's originals that no run will finish.
    pub fn give_up_parts(&self) -> Result<()> {
        let there = self.storage_or_none()?;
        let prefix = format!("{}/", there.library);
        for (name, upload) in there.client().unfinished().map_err(unreachable)? {
            if name.starts_with(&prefix) {
                there.client().give_up_parts(&name, &upload).map_err(unreachable)?;
            }
        }
        Ok(())
    }

    /// Sends the original `id` to the storage and removes it here once it is known to be there.
    pub fn move_out(&self, scope: &Scope, id: &str, flush: bool, fence: &Fence) -> Result<Moved> {
        let sent = self.send(scope, id, flush, fence)?;
        if sent == Moved::Done && !self.drop_sent(id)? {
            return Ok(Moved::Overtaken);
        }
        Ok(sent)
    }

    /// Removes the original `id` here if it is known to be in the storage. Says whether it did.
    pub fn drop_sent(&self, id: &str) -> Result<bool> {
        let there = self.storage_or_none()?;
        let _changing = there.storage.changing.lock().unwrap();
        // Purged or put back since it was sent.
        if !there.is_sent(id) || self.is_noted(id)? {
            return Ok(false);
        }
        self.local.delete(id)?;
        there.storage.sent.lock().unwrap().remove(&there.mark(id));
        there.trust(id);
        Ok(true)
    }

    /// Sends the original `id` to the storage; the one here stays. Done again after any failure it
    /// comes to the same end. Waits for the network.
    pub fn send(&self, scope: &Scope, id: &str, flush: bool, fence: &Fence) -> Result<Moved> {
        let there = self.storage_or_none()?;
        if self.is_noted(id)? {
            self.carry_out(id, flush)?;
        }
        let mut file = match self.local.open(id) {
            Err(e) if is_missing(&e) => return Ok(Moved::NothingHere),
            file => file?,
        };
        // An earlier run may have sent it. To ask is less than to send it for nothing.
        let earlier = (file.metadata().and_then(|m| m.modified())).is_ok_and(|t| t <= there.storage.begun);
        let found = if earlier { self.holds(there, scope, id)? } else { None };
        let put = match found {
            Some(_) => Ok(Put::AlreadyThere),
            None => there.client().put_new(&there.name(id), &mut file),
        };
        let is_there = match put {
            Ok(Put::Made) => true,
            Ok(Put::AlreadyThere) if found.is_some() => found == Some(true),
            Ok(Put::AlreadyThere) => match self.holds(there, scope, id)? {
                Some(right) => right,
                None => return Err(StoreError::Unreachable("it has a file and does not have it".into())),
            },
            // The answer may be all that was lost.
            Err(fault @ Fault::Unreachable(_)) => match self.holds(there, scope, id) {
                Ok(Some(right)) => right,
                Ok(None) | Err(StoreError::Unreachable(_)) => return Err(unreachable(fault)),
                Err(e) => return Err(e),
            },
            Err(Fault::Local(e)) => return Err(io_err(&self.local.path(id)?)(e)),
            Err(fault) => return Err(unreachable(fault)),
        };
        // On Windows a file that is open is not removed.
        drop(file);
        // It took a while.
        fence.check()?;
        let _changing = there.storage.changing.lock().unwrap();
        // What was sent may be no longer what is here.
        if self.is_noted(id)? {
            return Ok(Moved::Overtaken);
        }
        if !is_there {
            return Ok(Moved::Differs);
        }
        there.storage.sent.lock().unwrap().insert(there.mark(id));
        Ok(Moved::Done)
    }

    /// Has `file`, `len` bytes that are the original `id`, in the storage. One of another length that
    /// has its name there is deleted: whoever calls has the folder. Waits for the network.
    pub fn send_from(&self, id: &str, file: &mut File, len: u64) -> Result<()> {
        let there = self.storage_or_none()?;
        let (client, name) = (there.client(), there.name(id));
        // Again after a delete, and once more when the server that had the folder deletes it too.
        for _ in 0..3 {
            let put = client.put_new(&name, file);
            let found = match &put {
                Ok(Put::Made) => Some(len),
                Ok(Put::AlreadyThere) => client.len(&name).map_err(unreachable)?,
                // The answer may be all that was lost.
                Err(Fault::Unreachable(_)) => client.len(&name).unwrap_or(None),
                Err(_) => None,
            };
            if found == Some(len) {
                there.trust(id);
                return Ok(());
            }
            match put {
                Err(Fault::Local(e)) => return Err(StoreError::Other(format!("the copy of original {id}: {e}"))),
                Err(fault) => return Err(unreachable(fault)),
                Ok(_) if found.is_some() => client.delete(&name).map_err(unreachable)?,
                Ok(_) => {}
            }
        }
        Err(StoreError::Unreachable(format!(
            "another file keeps the name of original {id}"
        )))
    }

    /// Whether the file in the storage is this original, by its length and its first and last
    /// piece; none when there is no file. Damage between them is not seen, which is why an original
    /// that is put back leaves a note.
    fn holds(&self, there: &There, scope: &Scope, id: &str) -> Result<Option<bool>> {
        let file = match RemoteFile::open(there.client().clone(), there.name(id)) {
            Ok(file) => file,
            Err(Fault::Missing) => return Ok(None),
            Err(fault) => return Err(unreachable(fault)),
        };
        if Some(file.len()) != self.local.len(id)? {
            return Ok(Some(false));
        }
        let first = ContainerReader::open(scope, Kind::Original, id, file).and_then(|mut r| r.read(&mut [0]));
        match first {
            Ok(_) => Ok(Some(true)),
            Err(e) => match fault_in(&e) {
                Some(fault) => Err(StoreError::Unreachable(fault.to_string())),
                None => Ok(Some(false)),
            },
        }
    }
}

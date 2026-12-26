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
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, SystemTime};

use fotela_seal::{ContainerReader, Kind, Scope};

use super::folder::{Folder, names};
use crate::fsutil::{io_err, remove_optional, sync_dir};
use crate::s3::{Client, Fault, Put, RemoteFile, fault_in};
use crate::{BlobRead, Fence, Result, StoreError, is_damage};

/// The notes of what is to be deleted in the storage.
const LEAVING: &str = ".leaving";

/// A storage for originals, shared by every store of one data directory.
pub struct Storage {
    client: Arc<Client>,
    /// Held while a local file and its note change together. Never while the network is waited for.
    changing: Mutex<()>,
    /// `<library>/<name>` of the originals that were found missing or damaged there since the start.
    doubtful: Mutex<HashSet<String>>,
    /// Whether there may be something for the mover to do, and what wakes it.
    stirred: (Mutex<bool>, Condvar),
    at_once: bool,
}

impl Storage {
    /// Below `client`'s folder. Connects to nothing yet.
    pub fn new(client: Client) -> Arc<Self> {
        Arc::new(Self {
            client: Arc::new(client),
            changing: Mutex::default(),
            doubtful: Mutex::default(),
            stirred: Default::default(),
            at_once: false,
        })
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

/// What became of an original that was to be moved to the storage.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Moved {
    /// It is there, and no longer here.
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
            if let Some((there, id)) = &self.there
                && is_damage(e)
            {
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

    /// Opens the original `id`: its first and its last piece are looked at.
    pub fn open(&self, scope: &Scope, id: &str) -> Result<Opened> {
        let path = self.local.path(id)?;
        let here = match self.local.open(id) {
            Ok(file) => {
                let reader = ContainerReader::open(scope, Kind::Original, id, SealedFile::Here(file));
                return Ok(Opened {
                    reader: reader.map_err(io_err(&path))?,
                    there: None,
                });
            }
            Err(e) if is_missing(&e) => e,
            Err(e) => return Err(e),
        };
        let Some(there) = self.only_there(id)? else {
            return Err(here);
        };
        let file = match RemoteFile::open(there.client().clone(), there.name(id)) {
            Ok(file) => SealedFile::There(Box::new(file)),
            Err(Fault::Missing) => {
                there.doubt(id);
                return Err(here);
            }
            Err(fault) => return Err(unreachable(fault)),
        };
        match ContainerReader::open(scope, Kind::Original, id, file) {
            Ok(reader) => Ok(Opened {
                reader,
                there: Some((there.clone(), id.to_owned())),
            }),
            Err(e) => match fault_in(&e) {
                Some(fault) => Err(StoreError::Unreachable(fault.to_string())),
                None => {
                    there.doubt(id);
                    Err(io_err(&path)(e))
                }
            },
        }
    }

    /// How long the file is, sealed as it lies there.
    pub fn len(&self, id: &str) -> Result<Option<u64>> {
        let Some(there) = self.only_there(id)? else {
            return self.local.len(id);
        };
        let len = there.client().len(&there.name(id)).map_err(unreachable)?;
        if len.is_none() {
            there.doubt(id);
        }
        Ok(len)
    }

    /// Whether the original is in the storage, without asking it; none when it is not there alone.
    pub fn known_there(&self, id: &str) -> Result<Option<Known>> {
        Ok(self.only_there(id)?.map(
            |there| match there.storage.doubtful.lock().unwrap().contains(&there.mark(id)) {
                true => Known::Lost,
                false => Known::There,
            },
        ))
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
                threads.spawn(|| {
                    self.carry_out(id, flush)
                        .and_then(|()| self.move_out(scope, id, flush, fence))
                });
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

    /// Those that are here alone, each with its length as it lies there and since when.
    pub fn waiting(&self) -> Result<Vec<(String, u64, Option<SystemTime>)>> {
        let mut out = Vec::new();
        for id in self.local.list()? {
            let id = id?;
            let path = self.local.path(&id)?;
            match fs::symlink_metadata(&path) {
                Ok(meta) => out.push((id, meta.len(), meta.modified().ok())),
                Err(e) if e.kind() == ErrorKind::NotFound => {}
                Err(e) => return Err(io_err(&path)(e)),
            }
        }
        Ok(out)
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
    /// Done again after any failure it comes to the same end. Waits for the network.
    pub fn move_out(&self, scope: &Scope, id: &str, flush: bool, fence: &Fence) -> Result<Moved> {
        let there = self.storage_or_none()?;
        if self.is_noted(id)? {
            self.carry_out(id, flush)?;
        }
        let mut file = match self.local.open(id) {
            Err(e) if is_missing(&e) => return Ok(Moved::NothingHere),
            file => file?,
        };
        let is_there = match there.client().put_new(&there.name(id), &mut file) {
            Ok(Put::Made) => true,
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
        self.local.delete(id)?;
        there.trust(id);
        Ok(Moved::Done)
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

//! Where the originals of one library lie: in a folder of the data directory, and where a storage
//! is set up, there once they were moved. A move changes no locator: whoever reads looks in the
//! folder first and in the storage second.

use std::collections::BTreeSet;
use std::fs::File;
use std::io::{self, ErrorKind, Read, Seek, SeekFrom};
use std::sync::Arc;

use fotela_seal::{ContainerReader, Kind, Scope};

use super::folder::Folder;
use crate::fsutil::io_err;
use crate::s3::{Client, Fault, Put, RemoteFile, fault_in};
use crate::{BlobRead, Result, StoreError};

#[derive(Clone)]
pub(super) struct Originals {
    /// All of them, or with a storage those that were not moved yet.
    pub local: Folder,
    storage: Option<Storage>,
}

/// The library's own folder in the storage.
#[derive(Clone)]
struct Storage {
    client: Arc<Client>,
    library: String,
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

/// The file of an encrypted original is never lent: its bytes are not the original's.
impl BlobRead for ContainerReader<SealedFile> {}

fn unreachable(fault: Fault) -> StoreError {
    StoreError::Unreachable(fault.to_string())
}

fn is_missing(e: &StoreError) -> bool {
    matches!(e, StoreError::Io { source, .. } if source.kind() == ErrorKind::NotFound)
}

impl Storage {
    fn name(&self, id: &str) -> String {
        format!("{}/{}/{id}", self.library, &id[..2])
    }
}

impl Originals {
    pub fn new(local: Folder, library: &str, client: Option<Arc<Client>>) -> Self {
        let storage = client.map(|client| Storage {
            client,
            library: library.to_owned(),
        });
        Self { local, storage }
    }

    /// Opens the original `id`: its first and its last piece are looked at.
    pub fn open(&self, scope: &Scope, id: &str) -> Result<ContainerReader<SealedFile>> {
        let path = self.local.path(id)?;
        let open = |file| {
            ContainerReader::open(scope, Kind::Original, id, file).map_err(|e| match fault_in(&e) {
                Some(fault) => StoreError::Unreachable(fault.to_string()),
                None => io_err(&path)(e),
            })
        };
        let here = match (self.local.open(id), &self.storage) {
            (Err(e), Some(_)) if is_missing(&e) => e,
            (file, _) => return open(SealedFile::Here(file?)),
        };
        let storage = self.storage.as_ref().expect("matched above");
        match RemoteFile::open(storage.client.clone(), storage.name(id)) {
            Ok(file) => open(SealedFile::There(Box::new(file))),
            Err(Fault::Missing) => Err(here),
            Err(fault) => Err(unreachable(fault)),
        }
    }

    /// How long the file is, sealed as it lies there.
    pub fn len(&self, id: &str) -> Result<Option<u64>> {
        match (self.local.len(id)?, &self.storage) {
            (None, Some(storage)) => storage.client.len(&storage.name(id)).map_err(unreachable),
            (len, _) => Ok(len),
        }
    }

    /// From both places. Afterwards it is in neither.
    pub fn delete(&self, id: &str) -> Result<()> {
        self.local.delete(id)?;
        match &self.storage {
            None => Ok(()),
            Some(storage) => storage.client.delete(&storage.name(id)).map_err(unreachable),
        }
    }

    /// Every name, each once. Some storages list late: one that was just moved may be missing.
    pub fn list(&self) -> Result<Box<dyn Iterator<Item = Result<String>> + 'static>> {
        let Some(storage) = &self.storage else {
            return Ok(Box::new(self.local.list()?));
        };
        // Before the storage is asked, so that none is missed that moves meanwhile.
        let here = self.local.list()?.collect::<Result<BTreeSet<String>>>()?;
        let (known, local) = (here.clone(), self.local.clone());
        let prefix = format!("{}/", storage.library);
        let there = storage.client.list(Some(&storage.library)).filter_map(move |entry| {
            let entry = match entry {
                Ok((name, _)) => name,
                Err(fault) => return Some(Err(unreachable(fault))),
            };
            let (shard, id) = entry.strip_prefix(&prefix)?.split_once('/')?;
            let is_one = local.path(id).is_ok() && id.starts_with(shard) && !known.contains(id);
            is_one.then(|| Ok(id.to_owned()))
        });
        Ok(Box::new(here.into_iter().map(Ok).chain(there)))
    }

    /// Sends the original `id` to the storage and removes it here once it is known to be there.
    /// Done again after any failure it comes to the same end.
    pub fn move_out(&self, scope: &Scope, id: &str) -> Result<Moved> {
        let storage = (self.storage.as_ref()).ok_or(StoreError::Unsupported("moving originals: there is no storage"))?;
        let mut file = match self.local.open(id) {
            Err(e) if is_missing(&e) => return Ok(Moved::NothingHere),
            file => file?,
        };
        let is_there = match storage.client.put_new(&storage.name(id), &mut file) {
            Ok(Put::Made) => true,
            Ok(Put::AlreadyThere) => match self.holds(storage, scope, id)? {
                Some(right) => right,
                None => return Err(StoreError::Unreachable("it has a file and does not have it".into())),
            },
            // The answer may be all that was lost.
            Err(fault @ Fault::Unreachable(_)) => match self.holds(storage, scope, id) {
                Ok(Some(right)) => right,
                Ok(None) | Err(StoreError::Unreachable(_)) => return Err(unreachable(fault)),
                Err(e) => return Err(e),
            },
            Err(Fault::Local(e)) => return Err(io_err(&self.local.path(id)?)(e)),
            Err(fault) => return Err(unreachable(fault)),
        };
        if !is_there {
            return Ok(Moved::Differs);
        }
        self.local.delete(id)?;
        Ok(Moved::Done)
    }

    /// Whether the file in the storage is this original, by its length and its first and last piece;
    /// none when there is no file.
    fn holds(&self, storage: &Storage, scope: &Scope, id: &str) -> Result<Option<bool>> {
        let there = match RemoteFile::open(storage.client.clone(), storage.name(id)) {
            Ok(file) => file,
            Err(Fault::Missing) => return Ok(None),
            Err(fault) => return Err(unreachable(fault)),
        };
        if Some(there.len()) != self.local.len(id)? {
            return Ok(Some(false));
        }
        let first = ContainerReader::open(scope, Kind::Original, id, there).and_then(|mut r| r.read(&mut [0]));
        match first {
            Ok(_) => Ok(Some(true)),
            Err(e) => match fault_in(&e) {
                Some(fault) => Err(StoreError::Unreachable(fault.to_string())),
                None => Ok(Some(false)),
            },
        }
    }
}

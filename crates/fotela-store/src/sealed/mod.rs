//! Encrypted store: every file sealed as `docs/reference/encrypted-format.md` says, under names
//! that say nothing (A.7 there). Everything lies in the local data directory, but for originals that
//! were moved to a storage.

mod backup;
mod folder;
mod journal;
mod keys;
mod originals;
mod owner;

use std::collections::HashMap;
use std::fs;
use std::io::{self, Cursor, ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, RwLock};
use std::time::SystemTime;

use fotela_protocol::{AssetId, BACKUP_DOC, ContentHash, LibraryDoc, LibraryId, Locator, SidecarKey, Timestamp};
use fotela_seal::{ContainerReader, ContainerWriter, Kind, Scope, SealError, plain_len};
use zeroize::Zeroizing;

use crate::backup::{Copies, CopyDone, CopySent};
use crate::fsutil::{
    atomic_write, atomic_write_private, clear_staging, folders, io_err, list_folder, read_optional, remove_optional, safe_join,
    sync_dir, unique_name, valid_kind,
};
use crate::plain::{EXTERNAL_LOCATOR_PREFIX, LIBRARY_DOC, STAGING};
use crate::s3::{Access, Key};
use crate::stores::Own;
use crate::upload::{Area, space_at};
use crate::waiting::stage_in;
use crate::{
    BlobRead, BlobStat, BlobStore, Capabilities, Committed, DerivedStore, DocScope, Durability, Fence, JournalEntry, JournalInfo,
    MetaStore, NameHint, Result, SegmentText, Staged, StoreError,
};
use folder::Folder;
pub use keys::{KEYRING, Keys};
pub use originals::{Known, Moved, Promised, Storage, Turn};
pub use owner::{InFolder, Owner};

/// The document with the key of the storage the originals are in, for a data directory that was
/// given it on the page: the two lines of a key file. No backup has it.
pub const ORIGINALS_KEY: &str = "originals-key";

/// What the storage has yet to do.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Waits {
    /// Originals whose only copy is in the data directory, and how much room they take there.
    pub originals: u64,
    pub bytes: u64,
    /// Since when the first of them waits.
    pub oldest: Option<SystemTime>,
    /// Files in the storage that are still to be deleted.
    pub leaving: u64,
    /// Bytes of originals that are in the storage and lie here too, for what is made from them.
    pub sent_bytes: u64,
}

/// An original in the data directory that goes to the storage.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Waiting {
    pub original: Locator,
    /// Of the file as it lies there.
    pub bytes: u64,
    pub since: Option<Timestamp>,
    /// Known to be in the storage as well.
    pub sent: bool,
}

use originals::{Opened, Originals};

const LOCATOR_PREFIX: &str = "e:";

pub struct SealedStore {
    root: PathBuf,
    derived_root: PathBuf,
    flush: bool,
    fence: Fence,
    keys: Keys,
    /// Where originals are moved to, when that is set up.
    storage: Option<Arc<Storage>>,
    libs: RwLock<HashMap<LibraryId, Library>>,
    journal: Mutex<HashMap<LibraryId, journal::Tail>>,
    vector_tables: crate::vectors::Tables,
}

/// Where the files of one library lie, and the key they are sealed under.
#[derive(Clone)]
struct Library {
    scope: Scope,
    originals: Originals,
    sidecars: Folder,
    staging: PathBuf,
    meta: PathBuf,
    derived: PathBuf,
}

/// Turns an error of the seal at `path` into one of the store.
fn seal_err(path: &Path) -> impl FnOnce(SealError) -> StoreError + '_ {
    move |e| io_err(path)(e.into())
}

pub(crate) fn seal(scope: &Scope, kind: Kind, name: &str, text: &[u8]) -> io::Result<Vec<u8>> {
    let mut out = ContainerWriter::create(scope, kind, name, Vec::with_capacity(text.len() + 80))?;
    out.write_all(text)?;
    out.finish()
}

pub(crate) fn unseal(scope: &Scope, kind: Kind, name: &str, file: &[u8]) -> io::Result<Vec<u8>> {
    let mut text = Vec::new();
    ContainerReader::open(scope, kind, name, Cursor::new(file))?.read_to_end(&mut text)?;
    Ok(text)
}

/// A document that is written whole, or a small file of the cache, under the key of `scope`.
fn write_doc(path: &Path, scope: &Scope, name: &str, bytes: &[u8], flush: bool) -> Result<()> {
    let sealed = seal(scope, Kind::Document, name, bytes).map_err(io_err(path))?;
    atomic_write_private(path, &sealed, flush)
}

fn read_doc(path: &Path, scope: &Scope, name: &str) -> Result<Option<Vec<u8>>> {
    let Some(sealed) = read_optional(path)? else { return Ok(None) };
    unseal(scope, Kind::Document, name, &sealed).map(Some).map_err(io_err(path))
}

/// Writes a document of the cache folder, sealed when there is a key.
pub(crate) fn write_cache_doc(path: &Path, seal: Option<&Scope>, name: &str, bytes: &[u8], flush: bool) -> Result<()> {
    match seal {
        None => atomic_write_private(path, bytes, flush),
        Some(scope) => write_doc(path, scope, name, bytes, flush),
    }
}

/// Reads it again. One that does not open is no document: the cache does without it.
pub(crate) fn read_cache_doc(path: &Path, seal: Option<&Scope>, name: &str) -> Result<Option<Vec<u8>>> {
    match seal {
        None => read_optional(path),
        Some(scope) => Ok(read_optional(path)?.and_then(|file| unseal(scope, Kind::Document, name, &file).ok())),
    }
}

fn blob_id(loc: &Locator) -> Result<&str> {
    let id = loc.as_str().strip_prefix(LOCATOR_PREFIX);
    id.ok_or_else(|| StoreError::BadKey(loc.to_string()))
}

impl Keys {
    /// What `library.json` of library `id` says, from its file in a backup.
    pub fn library_doc(&self, id: &LibraryId, file: &[u8]) -> Result<LibraryDoc> {
        let text = unseal(&self.library(id)?, Kind::Document, LIBRARY_DOC, file)
            .map_err(|e| StoreError::Other(format!("{LIBRARY_DOC} of library {id} in the backup: {e}")))?;
        Ok(LibraryDoc::parse(&text)?)
    }
}

impl SealedStore {
    pub(crate) fn keys(&self) -> &Keys {
        &self.keys
    }

    /// Opens the store of an encrypted data directory whose keyring was unlocked as `keys`.
    pub fn open(
        root: impl Into<PathBuf>,
        cache_dir: impl Into<PathBuf>,
        durability: Durability,
        fence: Fence,
        keys: Keys,
    ) -> Result<Self> {
        let root = root.into();
        for dir in ["originals", "meta"] {
            let p = root.join(dir);
            fs::create_dir_all(&p).map_err(io_err(&p))?;
        }
        let store = Self {
            root,
            derived_root: cache_dir.into().join("derived"),
            flush: durability == Durability::Flush,
            fence,
            keys,
            storage: None,
            libs: RwLock::default(),
            journal: Mutex::default(),
            vector_tables: Default::default(),
        };
        for doc in store.libraries()? {
            store.know(&doc.library_id)?;
        }
        Ok(store)
    }

    /// The key in [`ORIGINALS_KEY`]; none when there is none, or no key in it.
    pub fn storage_key(&self) -> Result<Option<Key>> {
        let text = self.get_doc(&DocScope::Instance, ORIGINALS_KEY)?.map(Zeroizing::new);
        let text = text.as_ref().and_then(|text| std::str::from_utf8(text).ok());
        Ok(text.and_then(Access::parse_key))
    }

    /// Has the originals in this storage too.
    pub fn with_storage(mut self, storage: Option<Arc<Storage>>) -> Result<Self> {
        self.storage = storage;
        let known: Vec<_> = self.libs.read().unwrap().keys().cloned().collect();
        known.iter().try_for_each(|id| self.know(id))?;
        Ok(self)
    }

    pub(crate) fn storage(&self) -> Option<Arc<Storage>> {
        self.storage.clone()
    }

    /// Moves an original to the storage. It can be read at every moment. Waits for the network.
    pub fn move_original(&self, lib: &LibraryId, loc: &Locator) -> Result<Moved> {
        self.fence.check()?;
        let library = self.library(lib)?;
        library
            .originals
            .move_out(&library.scope, blob_id(loc)?, self.flush, &self.fence)
    }

    /// The originals whose files in the storage have to go: they were purged, or put back.
    pub fn leaving(&self, lib: &LibraryId) -> Result<Vec<Locator>> {
        let notes = self.library(lib)?.originals.notes()?;
        Ok(notes
            .into_iter()
            .map(|id| Locator::from_raw(format!("{LOCATOR_PREFIX}{id}")))
            .collect())
    }

    /// Deletes in the storage what [`leaving`](Self::leaving) named. Waits for the network.
    pub fn let_go(&self, lib: &LibraryId, loc: &Locator) -> Result<()> {
        self.fence.check()?;
        self.library(lib)?.originals.carry_out(blob_id(loc)?, self.flush)
    }

    /// Has a damaged file in the storage deleted, and the original here sent in its place.
    pub fn send_anew(&self, lib: &LibraryId, loc: &Locator) -> Result<()> {
        self.fence.check()?;
        self.library(lib)?.originals.send_anew(blob_id(loc)?, self.flush)
    }

    /// The originals that lie in the data directory.
    pub fn waiting(&self, lib: &LibraryId) -> Result<Vec<Waiting>> {
        let waiting = self.library(lib)?.originals.waiting()?.into_iter();
        let seconds = |t: SystemTime| t.duration_since(SystemTime::UNIX_EPOCH).ok().map(|d| d.as_secs() as i64);
        Ok(waiting
            .map(|local| Waiting {
                original: Locator::from_raw(format!("{LOCATOR_PREFIX}{}", local.id)),
                bytes: local.bytes,
                since: local.since.and_then(seconds).map(Timestamp::from_unix_seconds),
                sent: local.sent,
            })
            .collect())
    }

    /// What the storage has yet to take and to delete, over all libraries.
    pub fn waits(&self) -> Result<Waits> {
        let libraries: Vec<Library> = self.libs.read().unwrap().values().cloned().collect();
        let mut sum = Waits::default();
        for library in libraries {
            for local in library.originals.waiting()? {
                if local.sent {
                    sum.sent_bytes += local.bytes;
                    continue;
                }
                sum.originals += 1;
                sum.bytes += local.bytes;
                sum.oldest = [sum.oldest, local.since].into_iter().flatten().min();
            }
            sum.leaving += library.originals.notes()?.len() as u64;
        }
        Ok(sum)
    }

    /// Asks the storage which of the originals here it has, so that [`waits`](Self::waits) is
    /// right for what an earlier run sent. Waits for the network.
    pub fn find_sent(&self) -> Result<()> {
        let libraries: Vec<Library> = self.libs.read().unwrap().values().cloned().collect();
        let mut each = libraries.iter();
        each.try_for_each(|library| library.originals.find_sent(&library.scope))
    }

    /// See [`Storage::promise`].
    pub fn promise(&self, bytes: u64, turn: Turn) -> Result<Option<Promised>> {
        let Some(storage) = &self.storage else {
            return Ok(Some(Promised::default()));
        };
        storage.promise(
            bytes,
            turn,
            || self.waits().map(|w| w.bytes + w.sent_bytes),
            || Ok(space_at(&self.root)?.map(|(free, _)| free)),
        )
    }

    /// Sends an original to the storage; the one here stays until [`drop_sent`](Self::drop_sent).
    pub fn send_original(&self, lib: &LibraryId, loc: &Locator) -> Result<Moved> {
        self.fence.check()?;
        let library = self.library(lib)?;
        library.originals.send(&library.scope, blob_id(loc)?, self.flush, &self.fence)
    }

    /// See [`Stores::copy_original`](crate::Stores::copy_original).
    pub fn copy_original(
        &self,
        to: &Copies,
        lib: &LibraryId,
        loc: &Locator,
        hash: &ContentHash,
        stop: &AtomicBool,
    ) -> Result<Option<CopyDone>> {
        let (library, id) = (self.library(lib)?, blob_id(loc)?);
        let Some(source) = library.originals.open_sealed(id)? else {
            return Ok(Some(CopyDone::Missing));
        };
        let from = library.originals.local.path(id)?;
        to.take(lib, id, &library.scope, source, &from, hash, stop)
    }

    /// See [`Stores::check_copy`](crate::Stores::check_copy).
    pub fn check_copy(
        &self,
        at: &Copies,
        lib: &LibraryId,
        loc: &Locator,
        hash: &ContentHash,
        stop: &AtomicBool,
    ) -> Result<Option<CopyDone>> {
        at.check(lib, blob_id(loc)?, false, &self.library(lib)?.scope, hash, stop)
    }

    /// See [`Stores::send_copy`](crate::Stores::send_copy).
    pub fn send_copy(
        &self,
        from: &Copies,
        lib: &LibraryId,
        loc: &Locator,
        hash: &ContentHash,
        stop: &AtomicBool,
    ) -> Result<Option<CopySent>> {
        self.fence.check()?;
        let (library, id) = (self.library(lib)?, blob_id(loc)?);
        let mut found = CopySent::Missing;
        // One that was put aside may be whole after all.
        for damaged in [false, true] {
            match from.check(lib, id, damaged, &library.scope, hash, stop)? {
                None => return Ok(None),
                Some(CopyDone::Missing) => {}
                Some(CopyDone::Damaged { .. }) => found = CopySent::Damaged,
                Some(CopyDone::Whole { len, .. }) => {
                    library.originals.send_from(id, &mut from.open(lib, id, damaged)?, len)?;
                    return Ok(Some(CopySent::Sent { len }));
                }
            }
        }
        Ok(Some(found))
    }

    /// See [`Stores::open_copied`](crate::Stores::open_copied).
    pub fn open_copied(&self, from: &Copies, lib: &LibraryId, loc: &Locator, damaged: bool) -> Result<Option<Box<dyn Read>>> {
        let (library, id) = (self.library(lib)?, blob_id(loc)?);
        let Ok(file) = from.open(lib, id, damaged) else {
            return Ok(None);
        };
        let content = ContainerReader::open(&library.scope, Kind::Original, id, file).ok();
        Ok(content.map(|content| Box::new(content) as Box<dyn Read>))
    }

    /// The name an original's copy has.
    pub fn copy_name(&self, loc: &Locator) -> Result<String> {
        Ok(blob_id(loc)?.to_owned())
    }

    /// Removes an original here that is known to be in the storage. Says whether it did.
    pub fn drop_sent(&self, lib: &LibraryId, loc: &Locator) -> Result<bool> {
        self.fence.check()?;
        self.library(lib)?.originals.drop_sent(blob_id(loc)?)
    }

    /// See [`Storage::is_tight`].
    pub fn is_tight(&self) -> Result<bool> {
        let Some(storage) = &self.storage else { return Ok(false) };
        let waits = self.waits()?;
        storage.is_tight(waits.bytes + waits.sent_bytes, || {
            Ok(space_at(&self.root)?.map(|(free, _)| free))
        })
    }

    /// Whose the folder in the storage is. One that is nobody's yet becomes this data directory's.
    /// Waits for the network.
    pub fn owner(&self) -> Result<Owner> {
        self.fence.check()?;
        self.need_storage()?.owner(&self.root, true, self.flush)
    }

    /// Makes the folder in the storage this data directory's, whoever had it. Says whether it was
    /// somebody else's. Waits for the network.
    pub fn take_over(&self) -> Result<bool> {
        self.fence.check()?;
        self.need_storage()?.take_over(&self.root, self.flush)
    }

    fn need_storage(&self) -> Result<&Storage> {
        let none = StoreError::Unsupported("asking for the owner: there is no storage");
        self.storage.as_deref().ok_or(none)
    }

    /// Removes the parts in the storage that an earlier run left unfinished.
    pub fn give_up_parts(&self, lib: &LibraryId) -> Result<()> {
        self.fence.check()?;
        self.library(lib)?.originals.give_up_parts()
    }

    /// What can be said of an original at once.
    pub fn known(&self, lib: &LibraryId, loc: &Locator) -> Result<Known> {
        let (library, id) = (self.library(lib)?, blob_id(loc)?);
        Ok(match library.originals.known(id)? {
            Known::Here(sealed) => Known::Here(plain_len(sealed).map_err(seal_err(&library.originals.local.path(id)?))?),
            known => known,
        })
    }

    /// Every original with the length of its content, none for a file whose length no encrypted
    /// file has. In few requests, where asking for each would take one apiece.
    pub fn lengths(&self, lib: &LibraryId) -> Result<HashMap<Locator, Option<u64>>> {
        let sealed = self.library(lib)?.originals.lengths()?;
        sealed
            .map(|entry| entry.map(|(id, len)| (Locator::from_raw(format!("{LOCATOR_PREFIX}{id}")), plain_len(len).ok())))
            .collect()
    }

    /// Opens an original that lies in the data directory. For the writer thread: one that was moved
    /// is missing here, also when that happened a moment ago.
    pub fn open_here(&self, lib: &LibraryId, loc: &Locator) -> Result<Box<dyn BlobRead>> {
        let library = self.library(lib)?;
        Ok(Box::new(library.originals.open_here(&library.scope, blob_id(loc)?)?))
    }

    /// Remembers that an original in the storage is not what it should be.
    pub fn doubt(&self, lib: &LibraryId, loc: &Locator) -> Result<()> {
        self.library(lib)?.originals.doubt(blob_id(loc)?);
        Ok(())
    }

    fn know(&self, id: &LibraryId) -> Result<()> {
        let library = self.at(id)?;
        self.libs.write().unwrap().insert(id.clone(), library);
        Ok(())
    }

    fn at(&self, id: &LibraryId) -> Result<Library> {
        let originals = self.root.join("originals").join(id.as_str());
        let meta = self.root.join("meta").join(id.as_str());
        Ok(Library {
            scope: self.keys.library(id)?,
            staging: originals.join(STAGING),
            originals: Originals::new(Folder::new(originals), id.as_str(), self.storage.clone()),
            sidecars: Folder::new(meta.join("assets")),
            derived: self.derived_root.join(id.as_str()),
            meta,
        })
    }

    fn library(&self, id: &LibraryId) -> Result<Library> {
        let known = self.libs.read().unwrap().get(id).cloned();
        known.ok_or_else(|| StoreError::UnknownLibrary(id.to_string()))
    }

    /// Where a document lies, and the key and name it is sealed under; none for one that has to be
    /// read before there is a key.
    fn doc(&self, scope: &DocScope, name: &str) -> Result<(PathBuf, Option<(Scope, String)>)> {
        match scope {
            DocScope::Library(id) => {
                let library = self.library(id)?;
                Ok((safe_join(&library.meta, name)?, Some((library.scope, name.to_owned()))))
            }
            DocScope::System => {
                let path = safe_join(&self.root.join("meta").join("system"), name)?;
                Ok((path, Some((self.keys.system().clone(), format!("meta/system/{name}")))))
            }
            DocScope::Instance => {
                let sealed = match name {
                    "instance.json" | "config.toml" => None,
                    BACKUP_DOC | ORIGINALS_KEY | "watch.json" | "watch.json.restored" => {
                        Some((self.keys.system().clone(), name.to_owned()))
                    }
                    _ => return Err(StoreError::Unsupported("this document in an encrypted data directory")),
                };
                Ok((safe_join(&self.root, name)?, sealed))
            }
        }
    }

    /// Seals the staged file anew as the original `id`, flushed, in the staging folder.
    fn seal_original(&self, library: &Library, staged: &Staged, id: &str) -> Result<Unfinished> {
        let made = Unfinished(library.staging.join(unique_name("c-")));
        let path = &made.0;
        let mut from = self.open_staged(staged)?;
        let file = fs::File::create_new(path).map_err(io_err(path))?;
        let sealed = ContainerWriter::create(&library.scope, Kind::Original, id, file).and_then(|mut to| {
            let len = io::copy(&mut from, &mut to)?;
            let file = to.finish()?;
            if self.flush {
                file.sync_all()?;
            }
            Ok(len)
        });
        if sealed.map_err(io_err(path))? != staged.len {
            return Err(StoreError::Other(format!(
                "{} changed while it was sealed",
                staged.path.display()
            )));
        }
        Ok(made)
    }

    fn open_original(&self, library: &Library, id: &str) -> Result<Opened> {
        library.originals.open(&library.scope, id)
    }

    /// Whether the original `id` is there whole. Read to its end: it is asked about a file that
    /// the index does not know, which is rare. Such a file was never moved to a storage, and one
    /// that is there all the same is found when this one is moved, so only the folder is looked at.
    fn holds(&self, library: &Library, id: &str) -> Result<bool> {
        if library.originals.local.len(id)?.is_none() {
            return Ok(false);
        }
        let read = self.open_original(library, id).map(|mut r| io::copy(&mut r, &mut io::sink()));
        Ok(matches!(read, Ok(Ok(_))))
    }

    fn derived_path(&self, library: &Library, kind: &str, of: &ContentHash) -> Result<(PathBuf, String)> {
        if !valid_kind(kind) {
            return Err(StoreError::BadKey(kind.to_owned()));
        }
        let id = library.scope.derived_id(&of.to_bytes(), kind);
        Ok((library.derived.join(kind).join(&id[..2]).join(&id), format!("{kind}/{id}")))
    }

    fn flush_dir(&self, dir: &Path) -> Result<()> {
        if self.flush { sync_dir(dir) } else { Ok(()) }
    }
}

/// A file that is removed unless it was moved to its place.
struct Unfinished(PathBuf);

impl Drop for Unfinished {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

impl Own for SealedStore {
    fn libraries(&self) -> Result<Vec<LibraryDoc>> {
        let mut out = Vec::new();
        for dir in folders(&self.root.join("meta"))? {
            let Some(id) = dir
                .file_name()
                .and_then(|n| n.to_str())
                .and_then(|n| LibraryId::parse(n).ok())
            else {
                continue;
            };
            let path = dir.join(LIBRARY_DOC);
            if path.symlink_metadata().is_err_and(|e| e.kind() == ErrorKind::NotFound) {
                continue;
            }
            let Some(bytes) = read_doc(&path, &self.keys.library(&id)?, LIBRARY_DOC)? else {
                continue;
            };
            let doc = LibraryDoc::parse(&bytes)?;
            if doc.library_id != id {
                return Err(StoreError::Other(format!("{} describes another library", path.display())));
            }
            out.push(doc);
        }
        out.sort_by(|a, b| a.slug.cmp(&b.slug));
        Ok(out)
    }

    fn create_library(&self, doc: &LibraryDoc) -> Result<()> {
        self.fence.check()?;
        if self.libraries()?.iter().any(|l| l.slug == doc.slug) {
            return Err(StoreError::Other(format!("library {:?} already exists", doc.slug.as_str())));
        }
        self.keys.add(&doc.library_id, self.flush)?;
        let library = self.at(&doc.library_id)?;
        let mut dirs = vec![library.meta.join("assets"), library.meta.join("journal")];
        if doc.external_root.is_none() {
            dirs.push(library.staging.clone());
        }
        for dir in dirs {
            fs::create_dir_all(&dir).map_err(io_err(&dir))?;
        }
        write_doc(
            &library.meta.join(LIBRARY_DOC),
            &library.scope,
            LIBRARY_DOC,
            &doc.to_bytes(),
            self.flush,
        )?;
        self.flush_dir(&self.root.join("meta"))?;
        self.flush_dir(&self.root.join("originals"))?;
        self.libs.write().unwrap().insert(doc.library_id.clone(), library);
        Ok(())
    }

    /// The keys are shared with the store that made it. Without its key it stays unknown.
    fn open_library(&self, doc: &LibraryDoc) {
        let _ = self.know(&doc.library_id);
    }

    fn probe_dirs(&self) -> Result<Vec<PathBuf>> {
        let mut out = vec![self.root.clone(), self.root.join("meta"), self.root.join("originals")];
        out.extend(self.areas().into_values().map(|a| a.staging()).filter(|d| d.is_dir()));
        Ok(out)
    }

    fn derived_root(&self) -> &Path {
        &self.derived_root
    }

    fn areas(&self) -> HashMap<LibraryId, Area> {
        let libs = self.libs.read().unwrap();
        let area = |l: &Library| Area {
            originals: l.originals.local.root().to_owned(),
            seal: Some(l.scope.clone()),
        };
        libs.iter().map(|(id, l)| (id.clone(), area(l))).collect()
    }

    fn flushes(&self) -> bool {
        self.flush
    }

    fn find_original(
        &self,
        lib: &LibraryId,
        hash: &ContentHash,
        purged: u32,
        _near: Option<&Locator>,
    ) -> Result<Option<Locator>> {
        let library = self.library(lib)?;
        let id = library.scope.blob_id(&hash.to_bytes(), purged);
        Ok(self
            .holds(&library, &id)?
            .then(|| Locator::from_raw(format!("{LOCATOR_PREFIX}{id}"))))
    }

    fn vector_tables(&self) -> &crate::vectors::Tables {
        &self.vector_tables
    }

    fn share_vector_tables(&mut self, tables: crate::vectors::Tables) {
        self.vector_tables = tables;
    }
}

impl BlobStore for SealedStore {
    fn stage(&self, lib: &LibraryId, src: &mut dyn Read) -> Result<Staged> {
        self.fence.check()?;
        let library = self.library(lib)?;
        stage_in(&library.staging, Some(&library.scope), src)
    }

    fn open_staged(&self, staged: &Staged) -> Result<Box<dyn BlobRead>> {
        staged.open()
    }

    /// Nothing: `commit` and `restore` seal the content anew, and flush that.
    fn sync_staged(&self, _staged: &[&Staged]) -> Result<()> {
        Ok(())
    }

    fn commit(&self, lib: &LibraryId, staged: Staged, name: &NameHint) -> Result<Committed> {
        self.fence.check()?;
        let library = self.library(lib)?;
        let id = library.scope.blob_id(&staged.hash.to_bytes(), name.purged);
        let locator = Locator::from_raw(format!("{LOCATOR_PREFIX}{id}"));
        let already_present = self.holds(&library, &id)?;
        if !already_present {
            let sealed = self.seal_original(&library, &staged, &id)?;
            library.originals.local.put(&id, &sealed.0)?;
            library.originals.for_the_mover(&library.scope, &id, self.flush, &self.fence);
        }
        Ok(Committed {
            locator,
            already_present,
        })
    }

    fn restore(&self, lib: &LibraryId, staged: Staged, loc: &Locator) -> Result<()> {
        self.fence.check()?;
        let (library, id) = (self.library(lib)?, blob_id(loc)?);
        let sealed = self.seal_original(&library, &staged, id)?;
        library.originals.replace(id, &sealed.0, self.flush)?;
        library.originals.for_the_mover(&library.scope, id, self.flush, &self.fence);
        Ok(())
    }

    fn discard(&self, staged: Staged) -> Result<()> {
        drop(staged);
        Ok(())
    }

    fn open(&self, lib: &LibraryId, loc: &Locator) -> Result<Box<dyn BlobRead>> {
        Ok(Box::new(self.open_original(&self.library(lib)?, blob_id(loc)?)?))
    }

    /// The length of the content, told from the file's: nothing is opened.
    fn stat(&self, lib: &LibraryId, loc: &Locator) -> Result<Option<BlobStat>> {
        let (library, id) = (self.library(lib)?, blob_id(loc)?);
        let Some(size) = library.originals.len(id)? else {
            return Ok(None);
        };
        let len = plain_len(size).map_err(seal_err(&library.originals.local.path(id)?))?;
        Ok(Some(BlobStat { len }))
    }

    fn delete(&self, lib: &LibraryId, loc: &Locator) -> Result<()> {
        self.fence.check()?;
        let (library, id) = (self.library(lib)?, blob_id(loc)?);
        library.originals.delete(id)?;
        library.originals.for_the_mover(&library.scope, id, self.flush, &self.fence);
        Ok(())
    }

    fn list(&self, lib: &LibraryId) -> Result<Box<dyn Iterator<Item = Result<Locator>> + '_>> {
        let names = self.library(lib)?.originals.list()?;
        Ok(Box::new(
            names.map(|n| n.map(|n| Locator::from_raw(format!("{LOCATOR_PREFIX}{n}")))),
        ))
    }

    fn sync_dirs(&self, lib: &LibraryId) -> Result<()> {
        self.library(lib)?.originals.local.sync(self.flush)
    }

    fn clear_staging(&self, lib: &LibraryId) -> Result<()> {
        self.fence.check()?;
        clear_staging(&self.library(lib)?.staging)
    }

    fn capabilities(&self, _lib: &LibraryId) -> Capabilities {
        Capabilities {
            writable: true,
            deletable: true,
        }
    }
}

impl MetaStore for SealedStore {
    fn sidecar_key(&self, lib: &LibraryId, primary: &Locator, asset: &AssetId) -> Result<SidecarKey> {
        if primary.as_str().starts_with(EXTERNAL_LOCATOR_PREFIX) {
            return Ok(SidecarKey::from_raw(self.library(lib)?.scope.external_sidecar_id(asset)));
        }
        Ok(SidecarKey::from_raw(
            primary.as_str().strip_prefix(LOCATOR_PREFIX).unwrap_or(primary.as_str()),
        ))
    }

    fn put_sidecar(&self, lib: &LibraryId, key: &SidecarKey, bytes: &[u8]) -> Result<()> {
        self.fence.check()?;
        let library = self.library(lib)?;
        let path = library.sidecars.path(key.as_str())?;
        let sealed = seal(&library.scope, Kind::Sidecar, key.as_str(), bytes).map_err(io_err(&path))?;
        atomic_write(&path, &sealed, self.flush)
    }

    fn get_sidecar(&self, lib: &LibraryId, key: &SidecarKey) -> Result<Option<Vec<u8>>> {
        let library = self.library(lib)?;
        let path = library.sidecars.path(key.as_str())?;
        let Some(sealed) = read_optional(&path)? else {
            return Ok(None);
        };
        let text = unseal(&library.scope, Kind::Sidecar, key.as_str(), &sealed);
        text.map(Some).map_err(io_err(&path))
    }

    fn delete_sidecar(&self, lib: &LibraryId, key: &SidecarKey) -> Result<()> {
        self.fence.check()?;
        let sidecars = self.library(lib)?.sidecars;
        if sidecars.delete(key.as_str())? {
            sidecars.sync(self.flush)?;
        }
        Ok(())
    }

    fn list_sidecars(&self, lib: &LibraryId) -> Result<Box<dyn Iterator<Item = Result<SidecarKey>> + '_>> {
        let names = self.library(lib)?.sidecars.list()?;
        Ok(Box::new(names.map(|n| n.map(SidecarKey::from_raw))))
    }

    fn journal_recover(&self, lib: &LibraryId) -> Result<u64> {
        self.fence.check()?;
        self.recover(lib)
    }

    fn journal_info(&self, lib: &LibraryId) -> Result<JournalInfo> {
        self.info(lib)
    }

    fn journal_append(&self, lib: &LibraryId, records: &[Vec<u8>]) -> Result<u64> {
        self.fence.check()?;
        self.append(lib, records)
    }

    fn journal_read(&self, lib: &LibraryId, from_seq: u64) -> Result<Box<dyn Iterator<Item = Result<JournalEntry>> + '_>> {
        self.read(lib, from_seq)
    }

    fn journal_seal_segment(&self, lib: &LibraryId) -> Result<()> {
        self.fence.check()?;
        self.close_segment(lib)
    }

    fn journal_segment(&self, lib: &LibraryId, name: &str) -> Result<Option<SegmentText>> {
        self.segment_text(lib, name)
    }

    fn put_doc(&self, scope: &DocScope, name: &str, bytes: &[u8]) -> Result<()> {
        self.fence.check()?;
        match self.doc(scope, name)? {
            (path, Some((key, sealed_as))) => write_doc(&path, &key, &sealed_as, bytes, self.flush),
            (path, None) => atomic_write(&path, bytes, self.flush),
        }
    }

    fn get_doc(&self, scope: &DocScope, name: &str) -> Result<Option<Vec<u8>>> {
        match self.doc(scope, name)? {
            (path, Some((key, sealed_as))) => read_doc(&path, &key, &sealed_as),
            (path, None) => read_optional(&path),
        }
    }

    fn delete_doc(&self, scope: &DocScope, name: &str) -> Result<()> {
        self.fence.check()?;
        let (path, _) = self.doc(scope, name)?;
        if remove_optional(&path)? {
            self.flush_dir(path.parent().expect("doc has a directory"))?;
        }
        Ok(())
    }

    fn list_docs(&self, scope: &DocScope, folder: &str) -> Result<Vec<String>> {
        list_folder(&self.doc(scope, folder)?.0, folder)
    }
}

impl DerivedStore for SealedStore {
    fn put_derived(&self, lib: &LibraryId, kind: &str, of: &ContentHash, bytes: &[u8]) -> Result<()> {
        let library = self.library(lib)?;
        let (path, name) = self.derived_path(&library, kind, of)?;
        let sealed = seal(&library.scope, Kind::Derived, &name, bytes).map_err(io_err(&path))?;
        // Never flushed: losing a cache entry to a power cut costs nothing.
        atomic_write(&path, &sealed, false)
    }

    /// One that does not open counts as not there, and is made again.
    fn get_derived(&self, lib: &LibraryId, kind: &str, of: &ContentHash) -> Result<Option<Vec<u8>>> {
        let library = self.library(lib)?;
        let (path, name) = self.derived_path(&library, kind, of)?;
        let Some(sealed) = read_optional(&path)? else {
            return Ok(None);
        };
        let text = unseal(&library.scope, Kind::Derived, &name, &sealed);
        if text.is_err() {
            remove_optional(&path)?;
        }
        Ok(text.ok())
    }

    fn has_derived(&self, lib: &LibraryId, kind: &str, of: &ContentHash) -> Result<bool> {
        let (path, _) = self.derived_path(&self.library(lib)?, kind, of)?;
        path.try_exists().map_err(io_err(&path))
    }

    fn derived_kinds(&self, lib: &LibraryId, prefix: &str) -> Result<Vec<(String, u64)>> {
        crate::derived::kinds(&self.library(lib)?.derived, prefix)
    }

    fn remove_derived(&self, lib: &LibraryId, of: &ContentHash) -> Result<u32> {
        let library = self.library(lib)?;
        let killed = self
            .vector_tables
            .kill_everywhere(&library.derived, lib, Some(&library.scope), of);
        crate::derived::remove(&library.derived, killed, |kind| {
            library.scope.derived_id(&of.to_bytes(), kind)
        })
    }

    fn remove_derived_kinds(&self, lib: &LibraryId, prefix: &str) -> Result<u32> {
        crate::derived::remove_kinds(&self.library(lib)?.derived, prefix)
    }
}

impl crate::VectorStore for SealedStore {
    fn vectors(&self, lib: &LibraryId, space: &crate::VectorSpace) -> Result<std::sync::Arc<crate::VectorTable>> {
        let library = self.library(lib)?;
        self.vector_tables.get(&library.derived, lib, Some(&library.scope), space)
    }

    fn vector_spaces(&self, lib: &LibraryId) -> Result<Vec<String>> {
        crate::vectors::Tables::identities(&self.library(lib)?.derived)
    }

    fn remove_vector_space(&self, lib: &LibraryId, identity: &str) -> Result<bool> {
        self.vector_tables.remove(&self.library(lib)?.derived, lib, identity)
    }
}

//! One store for a whole data directory: blobs of an external library come
//! from the user's folder, everything else from the plain store.

use crate::backup::places::Places;
use crate::backup::{Copies, CopyDone, CopySent};
use crate::plain::EXTERNAL_LOCATOR_PREFIX;
use crate::s3::{Cause, Ill};
use crate::upload::Area;
use crate::vectors::Tables;
use crate::{
    BlobRead, BlobStat, BlobStore, Capabilities, Committed, DerivedStore, DocScope, Durability, ExternalStore, Fence,
    JournalEntry, JournalInfo, KeptFile, Keys, Known, MetaStore, Moved, NameHint, Owner, PlainStore, Promised, Result,
    SealedStore, SearchFolder, SegmentText, Staged, StoreError, Turn, UploadArea, UploadId, Waiting, Waits,
};
use crate::{FsChecks, ProbeOps, probe_dir};
use fotela_protocol::{AssetId, ContentHash, LibraryDoc, LibraryId, Locator, SidecarKey};
use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};
use zeroize::Zeroizing;

/// A store of the data directory's own files, plain or encrypted. The whole directory is one or
/// the other.
pub(crate) trait Own: BlobStore + MetaStore + DerivedStore + crate::VectorStore {
    /// Every library described under `meta/`, sorted by slug.
    fn libraries(&self) -> Result<Vec<LibraryDoc>>;
    fn create_library(&self, doc: &LibraryDoc) -> Result<()>;
    /// Knows a library that another store on this data directory created; writes nothing.
    fn open_library(&self, doc: &LibraryDoc);
    /// The directories the open-time probe checks: the data root, `meta/`, `originals/`, and the
    /// `.staging` folder of each internal library that has one. Nothing of an external library.
    fn probe_dirs(&self) -> Result<Vec<PathBuf>>;
    fn derived_root(&self) -> &Path;
    /// Where the uploads of each library known now lie.
    fn areas(&self) -> HashMap<LibraryId, Area>;
    fn flushes(&self) -> bool;
    /// See [`Stores::find_original`].
    fn find_original(&self, lib: &LibraryId, hash: &ContentHash, purged: u32, near: Option<&Locator>) -> Result<Option<Locator>>;
    fn vector_tables(&self) -> &Tables;
    fn share_vector_tables(&mut self, tables: Tables);
}

enum Mode {
    Plain(PlainStore),
    Sealed(SealedStore),
}

/// Every store of one data directory. Blobs of an external library are read
/// from the user's folder; everything else lives in the data directory.
pub struct Stores {
    mode: Mode,
    external: HashMap<LibraryId, ExternalStore>,
}

impl Stores {
    /// Opens the plain store and one `ExternalStore` per library whose
    /// `library.json` has an `external_root`. An absent folder is not an error.
    pub fn open_with(root: impl Into<PathBuf>, durability: Durability) -> Result<Self> {
        let root = root.into();
        Self::open_in(root.clone(), root, durability)
    }

    /// Like `open_with`, but `derived/` (the thumbnail cache) lives in `cache_dir`.
    pub fn open_in(root: impl Into<PathBuf>, cache_dir: impl Into<PathBuf>, durability: Durability) -> Result<Self> {
        Self::open_fenced(root, cache_dir, durability, Fence::new())
    }

    /// Like `open_in`, with the plain store writing the truth only while `fence` is open.
    pub fn open_fenced(
        root: impl Into<PathBuf>,
        cache_dir: impl Into<PathBuf>,
        durability: Durability,
        fence: Fence,
    ) -> Result<Self> {
        let plain = PlainStore::open_in(root, cache_dir, durability)?.with_fence(fence);
        Self::of(Mode::Plain(plain))
    }

    /// The same for an encrypted data directory, whose external folders are read as they are.
    pub fn sealed(store: SealedStore) -> Result<Self> {
        Self::of(Mode::Sealed(store))
    }

    fn of(mode: Mode) -> Result<Self> {
        let mut stores = Self {
            mode,
            external: HashMap::new(),
        };
        for doc in stores.libraries()? {
            stores.know_folder(&doc);
        }
        Ok(stores)
    }

    fn know_folder(&mut self, doc: &LibraryDoc) {
        if let Some(folder) = &doc.external_root {
            self.external
                .insert(doc.library_id.clone(), ExternalStore::new(doc.library_id.clone(), folder));
        }
    }

    /// Another store on the same data directory, for reading beside this one. An encrypted one
    /// shares the keys, so that each reads the libraries the other makes.
    pub fn beside(&self, root: &Path, cache_dir: &Path, durability: Durability) -> Result<Self> {
        match &self.mode {
            Mode::Plain(_) => Self::open_in(root, cache_dir, durability),
            Mode::Sealed(store) => {
                let keys = store.keys().clone();
                SealedStore::open(root, cache_dir, durability, Fence::new(), keys)
                    .and_then(|new| new.with_storage(store.storage()))
                    .and_then(Self::sealed)
            }
        }
    }

    /// Where `serve` keeps its sessions, sealed when the data directory is.
    pub fn sessions_file(&self, cache_dir: &Path, flush: bool) -> KeptFile {
        self.kept(KeptFile::sessions(cache_dir, flush))
    }

    /// Where `serve` keeps the import from another service, sealed when the data directory is.
    pub fn moving_file(&self, cache_dir: &Path, flush: bool) -> KeptFile {
        self.kept(KeptFile::moving(cache_dir, flush))
    }

    fn kept(&self, file: KeptFile) -> KeptFile {
        match &self.mode {
            Mode::Plain(_) => file,
            Mode::Sealed(store) => file.sealed(store.keys()),
        }
    }

    /// The search packs and settings, these sealed when the data directory is.
    pub fn search_folder(&self, cache_dir: &Path, flush: bool) -> SearchFolder {
        let folder = SearchFolder::in_cache(cache_dir, flush);
        match &self.mode {
            Mode::Plain(_) => folder,
            Mode::Sealed(store) => folder.sealed(store.keys()),
        }
    }

    fn own(&self) -> &dyn Own {
        match &self.mode {
            Mode::Plain(store) => store,
            Mode::Sealed(store) => store,
        }
    }

    /// The bytes of every file under `derived/`, of every library and kind: what
    /// the caches made from the originals take. Walks the folder without
    /// following a symbolic link; what cannot be read, or is removed while it
    /// is walked, is not counted. Slow on a large library: not for a request.
    pub fn derived_bytes(&self) -> u64 {
        walkdir::WalkDir::new(self.own().derived_root())
            .into_iter()
            .filter_map(|entry| entry.ok())
            .filter(|entry| entry.file_type().is_file())
            .filter_map(|entry| entry.metadata().ok())
            .map(|meta| meta.len())
            .sum()
    }

    /// `(free, total)` bytes of the file system of `derived/`, free as for an unprivileged writer;
    /// `None` where that is not known (not Unix).
    pub fn derived_space(&self) -> Result<Option<(u64, u64)>> {
        // The folder is made with its first entry.
        let root = self.own().derived_root();
        let there = root.ancestors().find(|p| p.is_dir()).unwrap_or(root);
        crate::upload::space_at(there)
    }

    /// Every library described under `meta/`, sorted by slug (delegates).
    pub fn libraries(&self) -> Result<Vec<LibraryDoc>> {
        self.own().libraries()
    }

    /// Probe each directory this data directory writes to, in order; the
    /// warnings of all of them, or the first error.
    pub fn probe(&self, checks: FsChecks, ops: &dyn ProbeOps) -> Result<Vec<String>> {
        let mut warnings = Vec::new();
        for dir in self.own().probe_dirs()? {
            warnings.extend(probe_dir(&dir, checks, ops)?);
        }
        Ok(warnings)
    }

    /// Creates the library; one with an `external_root` also gets its `ExternalStore`.
    pub fn create_library(&mut self, doc: &LibraryDoc) -> Result<()> {
        self.own().create_library(doc)?;
        self.know_folder(doc);
        Ok(())
    }

    /// Opens the stores of a library that another `Stores` on this data
    /// directory created (a server's reading side learning of what its
    /// writer made): nothing is read or written.
    pub fn open_library(&mut self, doc: &LibraryDoc) {
        self.own().open_library(doc);
        self.know_folder(doc);
    }

    /// Uses the vector tables `other` has opened, and opens any later one
    /// for both: a viewer beside an instance must see the vectors the
    /// instance's purge kills, and the instance the ones the viewer's worker
    /// appends.
    pub fn share_vectors_with(&mut self, other: &Stores) {
        let tables = other.own().vector_tables().clone();
        match &mut self.mode {
            Mode::Plain(store) => store.share_vector_tables(tables),
            Mode::Sealed(store) => store.share_vector_tables(tables),
        }
    }

    /// The key of `index.db`, which is encrypted when the data directory is.
    pub fn database_key(&self) -> Option<Zeroizing<[u8; 32]>> {
        match &self.mode {
            Mode::Plain(_) => None,
            Mode::Sealed(store) => Some(store.keys().database_key()),
        }
    }

    /// The keys of an encrypted data directory.
    pub fn keys(&self) -> Option<&Keys> {
        match &self.mode {
            Mode::Plain(_) => None,
            Mode::Sealed(store) => Some(store.keys()),
        }
    }

    /// Where its own files lie, for the backup.
    pub(crate) fn places(&self) -> &dyn Places {
        match &self.mode {
            Mode::Plain(store) => store,
            Mode::Sealed(store) => store,
        }
    }

    /// Another store on the same data directory, keeping nothing in the cache folder, that writes
    /// the truth only while this one may.
    pub(crate) fn again(&self) -> Result<Self> {
        let (root, fence) = (self.places().root(), self.places().fence());
        let durability = if self.own().flushes() {
            Durability::Flush
        } else {
            Durability::Skip
        };
        match &self.mode {
            Mode::Plain(_) => Self::open_fenced(root, root, durability, fence),
            Mode::Sealed(store) => SealedStore::open(root, root, durability, fence, store.keys().clone())
                .and_then(|new| new.with_storage(store.storage()))
                .and_then(Self::sealed),
        }
    }

    /// The external store of `lib`, if it is an external library.
    pub fn external(&self, lib: &LibraryId) -> Option<&ExternalStore> {
        self.external.get(lib)
    }

    /// Where a decoder may read an original itself, so that no copy is made for it: in an encrypted
    /// data directory a file of an external library, which is readable where it lies. Not on
    /// Windows, where a link needs a privilege.
    pub fn readable_at(&self, lib: &LibraryId, loc: &Locator) -> Option<PathBuf> {
        match &self.mode {
            Mode::Sealed(_) if cfg!(unix) => self.external.get(lib)?.blob_path(lib, loc).ok(),
            _ => None,
        }
    }

    /// An error of reading an original. That of an external one has its path, which nobody who
    /// reads the log of an encrypted library may learn.
    fn told(&self, lib: &LibraryId, e: StoreError) -> StoreError {
        if matches!(self.mode, Mode::Plain(_)) || !self.external.contains_key(lib) {
            return e;
        }
        let what = format!("a file of external library {lib}");
        match e {
            StoreError::Io { source, .. } => StoreError::Io {
                path: what.into(),
                source,
            },
            StoreError::BadKey(_) => StoreError::BadKey(what),
            StoreError::Other(_) => StoreError::Other(format!("{what} cannot be listed")),
            other => other,
        }
    }

    /// The uploads of this data directory's internal libraries.
    pub fn upload_area(&self) -> UploadArea {
        let own = self.own();
        UploadArea::new(own.areas(), self.external.keys().cloned().collect(), own.flushes())
    }

    /// A complete upload as a staged file: reads `u-<id>.upload` once for its
    /// hash and length; the `Staged`'s path is that file, so `commit` moves
    /// it to its final name and dropping it removes it, like any staged file.
    /// The state file is left alone. Refused for an external library.
    pub fn stage_upload(&self, lib: &LibraryId, id: &UploadId) -> Result<Staged> {
        self.refuse_external(lib)?;
        self.upload_area().stage_upload(lib, id)
    }

    /// The locator of an original with this content, found by name: final
    /// names contain `-` and the first 8 characters of the hash. With `near`
    /// (a primary's locator), also the files in its folder named after its
    /// stem (a Live Photo's video). `None` when nothing matches. `purged` is as
    /// in [`NameHint`]. Refused for an external library.
    pub fn find_original(
        &self,
        lib: &LibraryId,
        hash: &ContentHash,
        purged: u32,
        near: Option<&Locator>,
    ) -> Result<Option<Locator>> {
        self.refuse_external(lib)?;
        self.own().find_original(lib, hash, purged, near)
    }

    /// The encrypted store of a data directory whose originals go to a storage.
    fn stored(&self) -> Option<&SealedStore> {
        match &self.mode {
            Mode::Sealed(store) if store.storage().is_some() => Some(store),
            _ => None,
        }
    }

    /// Whether there is a storage for originals.
    pub fn is_storing(&self) -> bool {
        self.stored().is_some()
    }

    /// Whether the originals of `lib` go to a storage. Those of an external library never do.
    pub fn has_storage(&self, lib: &LibraryId) -> bool {
        self.stored().is_some() && !self.external.contains_key(lib)
    }

    fn storing(&self, lib: &LibraryId) -> Result<&SealedStore> {
        self.refuse_external(lib)?;
        self.stored()
            .ok_or(StoreError::Unsupported("moving originals: there is no storage"))
    }

    /// See [`SealedStore::move_original`].
    pub fn move_original(&self, lib: &LibraryId, loc: &Locator) -> Result<Moved> {
        self.storing(lib)?.move_original(lib, loc)
    }

    /// See [`SealedStore::leaving`].
    pub fn leaving(&self, lib: &LibraryId) -> Result<Vec<Locator>> {
        self.storing(lib)?.leaving(lib)
    }

    /// See [`SealedStore::let_go`].
    pub fn let_go(&self, lib: &LibraryId, loc: &Locator) -> Result<()> {
        self.storing(lib)?.let_go(lib, loc)
    }

    /// For the mover: a store of its own that may write as long as this one may; none where there
    /// is no storage.
    pub fn moving(&self) -> Result<Option<Self>> {
        self.stored().map(|_| self.again()).transpose()
    }

    /// See [`Storage::stir`].
    pub fn stir_mover(&self) {
        if let Some(storage) = self.stored().and_then(SealedStore::storage) {
            storage.stir();
        }
    }

    /// See [`Storage::wait`].
    pub fn wait_for_mover(&self, most: Duration) {
        if let Some(storage) = self.stored().and_then(SealedStore::storage) {
            storage.wait(most);
        }
    }

    /// See [`SealedStore::send_anew`].
    pub fn send_anew(&self, lib: &LibraryId, loc: &Locator) -> Result<()> {
        self.storing(lib)?.send_anew(lib, loc)
    }

    /// See [`SealedStore::waiting`].
    pub fn waiting(&self, lib: &LibraryId) -> Result<Vec<Waiting>> {
        self.storing(lib)?.waiting(lib)
    }

    /// Room for `bytes` more in `lib` among the originals that wait for the storage; none while too
    /// many wait. Where originals stay in the data directory there is always room.
    pub fn promise(&self, lib: &LibraryId, bytes: u64) -> Result<Option<Promised>> {
        self.promise_in(lib, bytes, Turn::Usual)
    }

    /// The same for one that lets what else comes in go first ([`Turn::Last`]).
    pub fn promise_last(&self, lib: &LibraryId, bytes: u64) -> Result<Option<Promised>> {
        self.promise_in(lib, bytes, Turn::Last)
    }

    fn promise_in(&self, lib: &LibraryId, bytes: u64, turn: Turn) -> Result<Option<Promised>> {
        match self.stored() {
            Some(store) if self.has_storage(lib) => store.promise(bytes, turn),
            _ => Ok(Some(Promised::default())),
        }
    }

    /// See [`SealedStore::waits`].
    pub fn waits(&self) -> Result<Waits> {
        self.stored().map_or(Ok(Waits::default()), SealedStore::waits)
    }

    /// What is wrong with the storage, as far as its answers tell.
    pub fn storage_ill(&self) -> Option<Ill> {
        self.stored()?.storage()?.client.health().now()
    }

    /// When the storage last came back after it was away.
    pub fn storage_back_at(&self) -> Option<Instant> {
        self.stored()?.storage()?.client.health().back_at()
    }

    /// Why the storage did not store the newest file. None: it did.
    pub fn storage_stores_nothing_by(&self) -> Option<Cause> {
        self.stored()?.storage()?.client.health().stores_nothing_by()
    }

    /// See [`Storage::greet`].
    pub fn greet_storage(&self) {
        if let Some(storage) = self.stored().and_then(SealedStore::storage) {
            storage.greet();
        }
    }

    /// See [`Storage::greeted_in`].
    pub fn storage_greeted_in(&self, pause: Duration) -> Duration {
        let storage = self.stored().and_then(SealedStore::storage);
        storage.map_or(pause, |storage| storage.greeted_in(pause))
    }

    /// See [`Storage::failed_reads`]; 0 without a storage.
    pub fn failed_reads(&self) -> u64 {
        let storage = self.stored().and_then(SealedStore::storage);
        storage.map_or(0, |storage| storage.failed_reads())
    }

    /// See [`SealedStore::owner`].
    pub fn owner(&self) -> Result<Owner> {
        self.need_stored()?.owner()
    }

    /// See [`SealedStore::take_over`].
    pub fn take_over(&self) -> Result<bool> {
        self.need_stored()?.take_over()
    }

    fn need_stored(&self) -> Result<&SealedStore> {
        self.stored()
            .ok_or(StoreError::Unsupported("asking for the owner: there is no storage"))
    }

    /// See [`SealedStore::find_sent`].
    pub fn find_sent(&self) -> Result<()> {
        self.stored().map_or(Ok(()), SealedStore::find_sent)
    }

    /// The same as [`open_library`](Self::open_library) for a library that is not external.
    pub fn open_own_library(&self, doc: &LibraryDoc) {
        self.own().open_library(doc);
    }

    /// See [`SealedStore::send_original`].
    pub fn send_original(&self, lib: &LibraryId, loc: &Locator) -> Result<Moved> {
        self.storing(lib)?.send_original(lib, loc)
    }

    /// Copies the original `loc` there. Waits for the network. `Err(StoreError::Unreachable)`: the
    /// storage did not answer. `Ok(None)`: `stop` was set.
    pub fn copy_original(
        &self,
        to: &Copies,
        lib: &LibraryId,
        loc: &Locator,
        hash: &ContentHash,
        stop: &AtomicBool,
    ) -> Result<Option<CopyDone>> {
        self.copying(lib)?.copy_original(to, lib, loc, hash, stop)
    }

    /// Reads the copy that is there and checks it the same way. Nothing is moved or renamed.
    pub fn check_copy(
        &self,
        at: &Copies,
        lib: &LibraryId,
        loc: &Locator,
        hash: &ContentHash,
        stop: &AtomicBool,
    ) -> Result<Option<CopyDone>> {
        self.copying(lib)?.check_copy(at, lib, loc, hash, stop)
    }

    /// Sends an original from its copy in a backup folder to the storage, once the copy was read and
    /// is the photo. Nothing comes into the data directory. The folder in the storage has to be this
    /// data directory's: a file of another length under the name is replaced. None when `stop` was
    /// set. Waits for the network.
    pub fn send_copy(
        &self,
        from: &Copies,
        lib: &LibraryId,
        loc: &Locator,
        hash: &ContentHash,
        stop: &AtomicBool,
    ) -> Result<Option<CopySent>> {
        self.storing(lib)?.send_copy(from, lib, loc, hash, stop)
    }

    /// The content of an original's copy, or of the one that is called damaged, read where it lies.
    /// None when there is none that can be opened.
    pub(crate) fn open_copied(
        &self,
        from: &Copies,
        lib: &LibraryId,
        loc: &Locator,
        damaged: bool,
    ) -> Result<Option<Box<dyn Read>>> {
        self.copying(lib)?.open_copied(from, lib, loc, damaged)
    }

    /// The name an original's copy has.
    pub fn copy_name(&self, loc: &Locator) -> Result<String> {
        match &self.mode {
            Mode::Sealed(store) if !loc.as_str().starts_with(EXTERNAL_LOCATOR_PREFIX) => store.copy_name(loc),
            _ => Err(StoreError::Unsupported("copying an original")),
        }
    }

    /// The store whose originals can be copied: with or without a storage.
    fn copying(&self, lib: &LibraryId) -> Result<&SealedStore> {
        match &self.mode {
            Mode::Sealed(store) if !self.external.contains_key(lib) => Ok(store),
            _ => Err(StoreError::Unsupported("copying an original")),
        }
    }

    /// See [`SealedStore::drop_sent`].
    pub fn drop_sent(&self, lib: &LibraryId, loc: &Locator) -> Result<bool> {
        self.storing(lib)?.drop_sent(lib, loc)
    }

    /// See [`Storage::is_tight`].
    pub fn is_tight(&self) -> Result<bool> {
        self.stored().map_or(Ok(false), SealedStore::is_tight)
    }

    /// See [`SealedStore::give_up_parts`].
    pub fn give_up_parts(&self, libraries: &[LibraryId]) -> Result<()> {
        libraries.iter().try_for_each(|lib| self.storing(lib)?.give_up_parts(lib))
    }

    /// See [`SealedStore::lengths`].
    pub fn lengths(&self, lib: &LibraryId) -> Result<HashMap<Locator, Option<u64>>> {
        self.storing(lib)?.lengths(lib)
    }

    /// What can be said of an original without waiting for the network.
    pub fn known(&self, lib: &LibraryId, loc: &Locator) -> Result<Known> {
        match self.has_storage(lib) {
            true => self.storing(lib)?.known(lib, loc),
            false => Ok(self.stat(lib, loc)?.map_or(Known::Lost, |stat| Known::Here(stat.len))),
        }
    }

    /// Opens an original without waiting for the network: one in a storage counts as missing.
    pub fn open_here(&self, lib: &LibraryId, loc: &Locator) -> Result<Box<dyn BlobRead>> {
        match self.has_storage(lib) {
            true => self.storing(lib)?.open_here(lib, loc),
            false => self.open(lib, loc),
        }
    }

    /// Whether [`Storage::moving_at_once`] does the mover's work.
    pub fn moves_at_once(&self) -> bool {
        let storage = self.stored().and_then(SealedStore::storage);
        storage.is_some_and(|storage| storage.moves_at_once())
    }

    /// Remembers that an original was found missing, or with other bytes than it should have. On a
    /// disk that is seen again at once, and nothing is remembered.
    pub fn doubt(&self, lib: &LibraryId, loc: &Locator) -> Result<()> {
        match self.has_storage(lib) {
            true => self.storing(lib)?.doubt(lib, loc),
            false => Ok(()),
        }
    }

    fn refuse_external(&self, lib: &LibraryId) -> Result<()> {
        if self.external.contains_key(lib) {
            return Err(StoreError::Unsupported("writing to an external library"));
        }
        Ok(())
    }

    fn blobs(&self, lib: &LibraryId) -> &dyn BlobStore {
        match self.external.get(lib) {
            Some(store) => store,
            None => self.own(),
        }
    }
}

impl BlobStore for Stores {
    fn stage(&self, lib: &LibraryId, src: &mut dyn Read) -> Result<Staged> {
        self.blobs(lib).stage(lib, src)
    }
    fn open_staged(&self, staged: &Staged) -> Result<Box<dyn BlobRead>> {
        self.own().open_staged(staged)
    }
    fn sync_staged(&self, staged: &[&Staged]) -> Result<()> {
        self.own().sync_staged(staged)
    }
    fn commit(&self, lib: &LibraryId, staged: Staged, name: &NameHint) -> Result<Committed> {
        self.blobs(lib).commit(lib, staged, name)
    }
    fn restore(&self, lib: &LibraryId, staged: Staged, loc: &Locator) -> Result<()> {
        self.blobs(lib).restore(lib, staged, loc)
    }
    fn discard(&self, staged: Staged) -> Result<()> {
        self.own().discard(staged)
    }
    fn open(&self, lib: &LibraryId, loc: &Locator) -> Result<Box<dyn BlobRead>> {
        self.blobs(lib).open(lib, loc).map_err(|e| self.told(lib, e))
    }
    fn stat(&self, lib: &LibraryId, loc: &Locator) -> Result<Option<BlobStat>> {
        self.blobs(lib).stat(lib, loc).map_err(|e| self.told(lib, e))
    }
    fn delete(&self, lib: &LibraryId, loc: &Locator) -> Result<()> {
        self.blobs(lib).delete(lib, loc)
    }
    fn list(&self, lib: &LibraryId) -> Result<Box<dyn Iterator<Item = Result<Locator>> + '_>> {
        let listed = self.blobs(lib).list(lib).map_err(|e| self.told(lib, e))?;
        let lib = lib.clone();
        Ok(Box::new(listed.map(move |l| l.map_err(|e| self.told(&lib, e)))))
    }
    fn sync_dirs(&self, lib: &LibraryId) -> Result<()> {
        self.blobs(lib).sync_dirs(lib)
    }
    fn clear_staging(&self, lib: &LibraryId) -> Result<()> {
        self.blobs(lib).clear_staging(lib)
    }
    fn capabilities(&self, lib: &LibraryId) -> Capabilities {
        self.blobs(lib).capabilities(lib)
    }
}

impl MetaStore for Stores {
    fn sidecar_key(&self, lib: &LibraryId, primary: &Locator, asset: &AssetId) -> Result<SidecarKey> {
        self.own().sidecar_key(lib, primary, asset)
    }
    fn put_sidecar(&self, lib: &LibraryId, key: &SidecarKey, bytes: &[u8]) -> Result<()> {
        self.own().put_sidecar(lib, key, bytes)
    }
    fn get_sidecar(&self, lib: &LibraryId, key: &SidecarKey) -> Result<Option<Vec<u8>>> {
        self.own().get_sidecar(lib, key)
    }
    fn delete_sidecar(&self, lib: &LibraryId, key: &SidecarKey) -> Result<()> {
        self.own().delete_sidecar(lib, key)
    }
    fn list_sidecars(&self, lib: &LibraryId) -> Result<Box<dyn Iterator<Item = Result<SidecarKey>> + '_>> {
        self.own().list_sidecars(lib)
    }
    fn journal_recover(&self, lib: &LibraryId) -> Result<u64> {
        self.own().journal_recover(lib)
    }
    fn journal_info(&self, lib: &LibraryId) -> Result<JournalInfo> {
        self.own().journal_info(lib)
    }
    fn journal_append(&self, lib: &LibraryId, records: &[Vec<u8>]) -> Result<u64> {
        self.own().journal_append(lib, records)
    }
    fn journal_read(&self, lib: &LibraryId, from_seq: u64) -> Result<Box<dyn Iterator<Item = Result<JournalEntry>> + '_>> {
        self.own().journal_read(lib, from_seq)
    }
    fn journal_seal_segment(&self, lib: &LibraryId) -> Result<()> {
        self.own().journal_seal_segment(lib)
    }
    fn journal_segment(&self, lib: &LibraryId, name: &str) -> Result<Option<SegmentText>> {
        self.own().journal_segment(lib, name)
    }
    fn put_doc(&self, scope: &DocScope, name: &str, bytes: &[u8]) -> Result<()> {
        self.own().put_doc(scope, name, bytes)
    }
    fn get_doc(&self, scope: &DocScope, name: &str) -> Result<Option<Vec<u8>>> {
        self.own().get_doc(scope, name)
    }
    fn delete_doc(&self, scope: &DocScope, name: &str) -> Result<()> {
        self.own().delete_doc(scope, name)
    }
    fn list_docs(&self, scope: &DocScope, folder: &str) -> Result<Vec<String>> {
        self.own().list_docs(scope, folder)
    }
}

impl crate::VectorStore for Stores {
    fn vectors(&self, lib: &LibraryId, space: &crate::VectorSpace) -> Result<std::sync::Arc<crate::VectorTable>> {
        self.own().vectors(lib, space)
    }
    fn vector_spaces(&self, lib: &LibraryId) -> Result<Vec<String>> {
        self.own().vector_spaces(lib)
    }
    fn remove_vector_space(&self, lib: &LibraryId, identity: &str) -> Result<bool> {
        self.own().remove_vector_space(lib, identity)
    }
}

impl DerivedStore for Stores {
    fn put_derived(&self, lib: &LibraryId, kind: &str, of: &ContentHash, bytes: &[u8]) -> Result<()> {
        self.own().put_derived(lib, kind, of, bytes)
    }
    fn get_derived(&self, lib: &LibraryId, kind: &str, of: &ContentHash) -> Result<Option<Vec<u8>>> {
        self.own().get_derived(lib, kind, of)
    }
    fn has_derived(&self, lib: &LibraryId, kind: &str, of: &ContentHash) -> Result<bool> {
        self.own().has_derived(lib, kind, of)
    }
    fn derived_kinds(&self, lib: &LibraryId, prefix: &str) -> Result<Vec<(String, u64)>> {
        self.own().derived_kinds(lib, prefix)
    }
    fn remove_derived(&self, lib: &LibraryId, of: &ContentHash) -> Result<u32> {
        self.own().remove_derived(lib, of)
    }
    fn remove_derived_kinds(&self, lib: &LibraryId, prefix: &str) -> Result<u32> {
        self.own().remove_derived_kinds(lib, prefix)
    }
}

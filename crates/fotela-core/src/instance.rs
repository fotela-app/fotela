//! Opening a data directory, and the recovery that happens on the way.

use crate::config::{CONFIG, DEFAULT_CONFIG, OriginalsSettings, originals_settings_at};
use crate::dirlock::{DirLock, LockMode};
use crate::env::OriginalsChoice;
use crate::lease::PreviousIndex;
use crate::rebuild::{self, PurgeFiles};
use crate::{Env, Error, Looked, Marked, Placed, Position, Result, io_err};
use fotela_index::{self as index, Index, IndexFile};
use fotela_protocol::journal::FaceRef;
use fotela_protocol::{FORMAT_VERSION, InstanceDoc, InstanceId, LibraryDoc, LibraryId, Locator, Mode, Slug};
use fotela_store::lock_state::{cache_epoch_path, data_epoch_path, lease_epoch_path, read_epoch, record_epoch};
use fotela_store::s3::{Access, Client, Patience};
use fotela_store::{
    BlobStore, Cost, DocScope, Durability, Fence, FsFamily, FsKind, Keys, Known, MetaStore, ORIGINALS_KEY, Passphrase, RealOps,
    RecoveryCode, SealedStore, Storage, StoreError, Stores, Typed, Waits, fs_kind,
};
use std::cell::RefCell;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

pub(crate) const INSTANCE_DOC: &str = "instance.json";
pub(crate) const IMPORTING: &str = ".importing";
/// Present while a merge is being written: names the pairs, so that the
/// next writer can finish them (see `merge.rs`).
pub(crate) const MERGING: &str = ".merging";

/// In a library's folder while sidecars the index does not know come back from
/// a backup: a start that finds it builds the index again.
pub(crate) const RETURNING: &str = ".returning";

/// Where the journal of one library currently ends.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct JournalPos {
    pub last_seq: u64,
    pub tail_records: u64,
    pub tail_bytes: u64,
}

/// An open data directory.
pub struct Instance {
    pub(crate) root: PathBuf,
    /// The data directory as found when it was opened: no watched folder or
    /// external library may overlap it.
    pub(crate) data_dir: Located,
    /// Where `db/` and `derived/` live; the data root when no cache is set.
    pub(crate) cache_dir: PathBuf,
    pub(crate) data_kind: FsKind,
    pub(crate) doc: InstanceDoc,
    pub(crate) store: Stores,
    /// `None` only in a read-only instance whose index is missing or stale.
    pub(crate) index: Option<Index>,
    index_file: IndexFile,
    pub(crate) env: Env,
    pub(crate) libraries: Vec<LibraryDoc>,
    pub(crate) journal: RefCell<HashMap<LibraryId, JournalPos>>,
    /// Appends to a journal made through this instance.
    pub(crate) appends: std::cell::Cell<u64>,
    /// Writes of `watch.json` made through this instance: the watcher
    /// imports nothing it planned before the last one.
    pub(crate) watch_writes: std::cell::Cell<u64>,
    /// Files of purged assets that could not be removed, not yet on record.
    pub(crate) leftovers: RefCell<Vec<(LibraryId, fotela_protocol::Leftover)>>,
    /// What became of uploads settled before their own request asked (see
    /// [`crate::upload`]).
    pub(crate) settled_uploads: RefCell<crate::upload::Settled>,
    pub(crate) read_only: bool,
    look_only: LookOnly,
    /// What recovery did while opening, for the curious.
    pub(crate) notes: Vec<String>,
    /// Set in a read-only instance whose index is not the one the last
    /// writer kept up to date (see [`epoch_differs`]); always false in a
    /// writable one, whose open rebuilt such an index.
    pub(crate) epoch_stale: bool,
    _lock: DirLock,
}

/// Whether nothing in a library may be changed for now. One value for the [`Instance`] and whoever
/// holds a clone.
#[derive(Debug, Clone, Default)]
pub struct LookOnly(Arc<AtomicBool>);

impl LookOnly {
    pub fn is_on(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }
}

/// A folder as it is on the disk now: the path it really has (symbolic links
/// resolved) and, on Unix, the identity (device and inode) of it and of each
/// folder above it. Two names for one folder that resolving links does not
/// make one, a bind mount, a mount that ignores case on Linux, a macOS
/// firmlink, have two paths but one identity. Looked at apart from the
/// instance, so that a server does it off its writer thread: a folder on a
/// share that hangs holds up the request, not every write.
#[derive(Debug, Clone)]
pub struct Located {
    path: PathBuf,
    /// The folder's identity, then each folder's above it.
    ids: Vec<(u64, u64)>,
}

impl Located {
    /// `None` when `dir` is not a folder that can be read.
    pub fn find(dir: &Path) -> Option<Located> {
        let path = fs::canonicalize(dir).ok()?;
        path.is_dir().then(|| Located::at(path))
    }

    /// A folder by the path recorded for it, not looked at: compared by
    /// path alone.
    pub(crate) fn recorded(path: &Path) -> Located {
        Located {
            path: path.to_owned(),
            ids: Vec::new(),
        }
    }

    /// `path`, already resolved.
    fn at(path: PathBuf) -> Located {
        let ids = identities(&path);
        Located { path, ids }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Whether one folder is, contains or lies inside the other, by path or
    /// by identity.
    pub(crate) fn overlaps(&self, other: &Located) -> bool {
        let inside = |a: &Located, b: &Located| a.ids.iter().any(|id| b.ids.first() == Some(id));
        overlaps(&self.path, &other.path) || inside(self, other) || inside(other, self)
    }
}

/// The identity of `path` and of each folder above it, as far as each can be
/// looked at.
#[cfg(unix)]
fn identities(path: &Path) -> Vec<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    (path.ancestors())
        .map_while(|p| fs::metadata(p).ok().map(|m| (m.dev(), m.ino())))
        .collect()
}

#[cfg(not(unix))]
fn identities(_: &Path) -> Vec<(u64, u64)> {
    Vec::new()
}

/// The folder of an external library, looked at before the library is
/// created: a folder, by the path it really has (symbolic links resolved),
/// which is what `external_root` records. Looked at apart from the instance,
/// so that a server does it off its writer thread: a folder on a share that
/// hangs holds up the request, not every write.
#[derive(Debug, Clone)]
pub struct ExternalFolder {
    text: String,
    found: Located,
}

impl ExternalFolder {
    pub fn check(dir: &Path) -> Result<ExternalFolder> {
        if !dir.is_dir() {
            return Err(Error::Rejected(format!("{} is not a folder", dir.display())));
        }
        let path = fs::canonicalize(dir).map_err(io_err(dir))?;
        match path.clone().into_os_string().into_string() {
            Ok(text) => Ok(ExternalFolder {
                text,
                found: Located::at(path),
            }),
            Err(path) => Err(Error::Rejected(format!(
                "{} cannot be recorded: its path is not valid Unicode",
                Path::new(&path).display()
            ))),
        }
    }

    pub fn path(&self) -> &Path {
        Path::new(&self.text)
    }
}

/// Where folders recorded by their path lead now: a part of a recorded path
/// may have become a symbolic link since (a share mounted elsewhere), or
/// another name may lead to the same folder. Looked up apart from the
/// instance, so that a server does it off its writer thread: a share that
/// hangs holds up the request, not every write. A path that cannot be
/// resolved is left out and compared as recorded.
#[derive(Debug, Clone, Default)]
pub struct Resolved(HashMap<String, Located>);

impl Resolved {
    /// Resolve each recorded path.
    pub fn of<'a>(recorded: impl IntoIterator<Item = &'a str>) -> Resolved {
        let found = recorded
            .into_iter()
            .filter_map(|path| Some((path.to_owned(), Located::find(Path::new(path))?)));
        Resolved(found.collect())
    }

    /// The folders of the external libraries among `libraries`.
    pub fn external_roots(libraries: &[LibraryDoc]) -> Resolved {
        Resolved::of(libraries.iter().filter_map(|l| l.external_root.as_deref()))
    }

    /// Whether `dir` equals, contains or lies inside the folder recorded as
    /// `recorded`, as recorded or as it is now.
    pub(crate) fn overlaps(&self, dir: &Located, recorded: &str) -> bool {
        overlaps(dir.path(), Path::new(recorded)) || self.0.get(recorded).is_some_and(|now| dir.overlaps(now))
    }
}

/// Whether one path equals, contains or lies inside the other.
pub(crate) fn overlaps(a: &Path, b: &Path) -> bool {
    a.starts_with(b) || b.starts_with(a)
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct LibraryStatus {
    pub slug: String,
    pub library_id: String,
    pub name: String,
    pub assets: u64,
    pub trashed: u64,
    pub blobs: u64,
    pub bytes: u64,
    pub albums: u64,
    pub journal_seq: u64,
    pub journal_segments: usize,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct Status {
    pub data_dir: String,
    pub instance_id: String,
    pub mode: Mode,
    pub format_version: u32,
    pub libraries: Vec<LibraryStatus>,
    pub recovery: Vec<String>,
}

fn read_instance_doc(root: &Path) -> Result<InstanceDoc> {
    let path = root.join(INSTANCE_DOC);
    let bytes = match fs::read(&path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Err(Error::Environment(format!(
                "{} is not a fotela data directory (no {INSTANCE_DOC}); create one with `fotela init`",
                root.display()
            )));
        }
        Err(e) => return Err(io_err(&path)(e)),
    };
    Ok(InstanceDoc::parse(&bytes)?)
}

/// Said at every start until the format is version 1.
const DRAFT: &str = "this data directory is encrypted in a draft of the format, which no cryptographer has reviewed and a later fotela may not open: keep no photo only here";

/// What opens the data directory: nothing for a plain one. Asked before the lock is taken, so
/// that nobody waits for a person who types; used after, when no other process changes the keyring.
fn ask_passphrase(doc: &InstanceDoc, env: &Env) -> Result<Option<Typed>> {
    if doc.mode == Mode::Plain {
        return Ok(None);
    }
    let ask = env.passphrase.as_ref().ok_or_else(|| {
        Error::Environment("this data directory is encrypted, and nothing here can ask for its passphrase".into())
    })?;
    ask().map(Some)
}

fn unlock(root: &Path, passphrase: Option<Typed>, env: &Env) -> Result<Option<Keys>> {
    let Some(passphrase) = passphrase else { return Ok(None) };
    ready(Keys::unlock(root, &passphrase)?, env).map(Some)
}

/// What an encrypted data directory needs besides its keys, before it is opened with them.
fn ready(keys: Keys, env: &Env) -> Result<Keys> {
    #[cfg(target_os = "linux")]
    decode_in_memory(env)?;
    env.say(DRAFT);
    Ok(keys)
}

/// Keeps the files the decoders are given off the disk.
#[cfg(target_os = "linux")]
fn decode_in_memory(env: &Env) -> Result<()> {
    let dir = env.storage.memory_dir.clone().unwrap_or_else(|| "/dev/shm".into());
    let refused = |why: String| {
        let named = "photos of an encrypted data directory are decoded in a folder that is kept in memory";
        Error::Environment(format!(
            "{named}, and {} {why}; name another with FOTELA_MEMORY_DIR",
            dir.display()
        ))
    };
    let kind = fs_kind(&dir).map_err(|e| refused(format!("cannot be looked at ({e})")))?;
    if !kind.is_memory() {
        return Err(refused(format!("is on a disk ({})", kind.name)));
    }
    fotela_media::decode_in(dir.clone()).map_err(|e| refused(format!("cannot be written in ({e})")))
}

pub(crate) fn open_store(root: &Path, cache_dir: &Path, env: &Env, fence: Fence, keys: Option<Keys>) -> Result<Stores> {
    let durability = if env.tuning.durable {
        Durability::Flush
    } else {
        Durability::Skip
    };
    let settings = storage_settings(root, keys.is_some())?;
    let Some(keys) = keys else {
        return Ok(Stores::open_fenced(root, cache_dir, durability, fence)?);
    };
    let store = SealedStore::open(root, cache_dir, durability, fence, keys)?;
    let storage = settings.map(|settings| open_storage(&settings, &store, env)).transpose()?;
    Ok(Stores::sealed(store.with_storage(storage)?)?)
}

/// Refuses where the originals are in a storage that `config.toml` no longer names, as every photo
/// would look lost, and where it names one for photos that are on the disk: moving them could not
/// be undone.
fn knows_its_storage(doc: &InstanceDoc, store: &Stores) -> Result<()> {
    if doc.originals_elsewhere && !store.is_storing() {
        return Err(Error::Environment(format!(
            "the originals of this data directory are in a storage, and {CONFIG} does not say which: its [originals] is missing, or the file cannot be read. Put [originals] back to open it"
        )));
    }
    if store.is_storing() && !doc.originals_elsewhere && has_photos(store)? {
        return Err(Error::Environment(format!(
            "this data directory has its photos on the disk, and [originals] in {CONFIG} would move them to a storage, which only a data directory without photos can be given. Take [originals] out to open it"
        )));
    }
    Ok(())
}

/// Whether a library of fotela's own has a photo. The sidecars say it, as the index may be gone.
fn has_photos(store: &Stores) -> Result<bool> {
    for lib in store.libraries()? {
        if lib.external_root.is_none()
            && let Some(first) = store.list_sidecars(&lib.library_id)?.next()
        {
            first?;
            return Ok(true);
        }
    }
    Ok(false)
}

/// The storage `[originals]` names, where this data directory may have one.
fn storage_settings(root: &Path, encrypted: bool) -> Result<Option<OriginalsSettings>> {
    let Some(settings) = originals_settings_at(root)? else {
        return Ok(None);
    };
    if !encrypted {
        return Err(no_storage(
            "only an encrypted data directory keeps its originals in a storage".into(),
        ));
    }
    Ok(Some(settings))
}

pub(crate) fn no_storage(why: String) -> Error {
    Error::Environment(format!("[originals] in {CONFIG}: {why}"))
}

/// Who asks the storage of `settings`, with the key from its file or from `store`. Nothing is asked
/// of it here.
fn open_storage(settings: &OriginalsSettings, store: &SealedStore, env: &Env) -> Result<Arc<Storage>> {
    let key = match settings.has_key_inside() {
        false => Access::read_key(&settings.key_file).map_err(no_storage)?,
        true => store.storage_key()?.ok_or_else(|| {
            no_storage(format!(
                "its key is not in this data directory ({ORIGINALS_KEY}): name a file that has it in key_file"
            ))
        })?,
    };
    let client = Client::new(settings.access(key), Patience::default()).map_err(no_storage)?;
    let storage = match env.storage.originals {
        OriginalsChoice::AtOnce => Storage::moving_at_once(client),
        OriginalsChoice::Moved => Storage::new(client),
    };
    let limit = settings.waiting_gb.map(|gb| gb.saturating_mul(1_000_000_000));
    Ok(storage.limited(env.tuning.originals_waiting_bytes.or(limit)))
}

/// The index in `cache_dir`, encrypted when the data directory is.
fn index_file(store: &Stores, cache_dir: &Path) -> IndexFile {
    let path = cache_dir.join("db").join("index.db");
    match store.database_key() {
        Some(key) => IndexFile::encrypted(path, key),
        None => IndexFile::plain(path),
    }
}

/// In lease mode, why the index in `cache_dir` is not the one the previous
/// holder of the lease kept up to date, if it is not: the previous record's
/// `index_epoch` must equal `db/lease_epoch`. No previous record, one that
/// cannot be read, and one that recorded no index all count as different.
fn lease_epoch_differs(previous: PreviousIndex, cache_dir: &Path) -> Result<Option<String>> {
    let here = read_epoch(&lease_epoch_path(cache_dir))?;
    Ok(match previous {
        PreviousIndex::Known(Some(e)) if here.as_deref() == Some(e.to_string().as_str()) => None,
        PreviousIndex::Known(Some(_)) => Some(
            "it is not the index the previous holder of the lease kept up to date (another FOTELA_CACHE or another computer)"
                .to_owned(),
        ),
        PreviousIndex::Known(None) => Some("the previous holder of the lease stopped before its recovery finished".to_owned()),
        PreviousIndex::Unknown => Some("no earlier lease record says which index was kept up to date".to_owned()),
    })
}

/// Why an index whose epoch differs from the data directory's is not trusted.
pub(crate) const EPOCH_STALE: &str = "it is not the index the last writer of this data directory kept up to date (another FOTELA_CACHE, another computer, or an open that did not finish)";

/// Whether the index in `cache_dir` is not the one the last writer of `root` kept up to date.
///
/// Every writable open records a new epoch in `.fotela-lock/index_epoch`
/// before recovery and the same epoch in `db/index_epoch` beside the index
/// once recovery has finished, so the two differ when another index was
/// written to since (a cache switched on or off, a second cache, a second
/// computer) or when the last open stopped before its recovery finished.
/// Neither file existing (a directory from before epochs, or one never opened
/// for writing) counts as the same.
fn epoch_differs(root: &Path, cache_dir: &Path) -> Result<bool> {
    let data = read_epoch(&data_epoch_path(root))?;
    let cache = read_epoch(&cache_epoch_path(cache_dir))?;
    Ok(data != cache)
}

struct Placement {
    data_kind: FsKind,
    cache_dir: PathBuf,
}

fn describe(kind: &FsKind) -> String {
    match kind.family {
        FsFamily::Local => kind.name.clone(),
        FsFamily::Nfs => format!("{} (NFS)", kind.name),
        FsFamily::Smb => format!("{} (SMB)", kind.name),
        FsFamily::Fuse => format!("{} (a FUSE mount)", kind.name),
        FsFamily::OtherNetwork => format!("{} (a network file system)", kind.name),
    }
}

/// Where the index and thumbnails of the data directory at `root` live, refusing a place that is not on a local disk. `create` makes the cache folders; a read-only open passes false.
fn place(root: &Path, instance: &InstanceId, env: &Env, create: bool) -> Result<Placement> {
    let data_kind = match &env.storage.fstype_data {
        Some(n) => FsKind::from_name(n),
        None => fs_kind(root).map_err(io_err(root))?,
    };
    let Some(c) = &env.storage.cache_root else {
        if !data_kind.is_local() {
            return Err(Error::Environment(format!(
                "{} is on {}, where the index must not live; set FOTELA_CACHE to a folder on a local disk to keep the index and thumbnails there",
                root.display(),
                describe(&data_kind)
            )));
        }
        return Ok(Placement {
            data_kind,
            cache_dir: root.to_owned(),
        });
    };
    if create {
        fs::create_dir_all(c).map_err(io_err(c))?;
    }
    let cache_kind = match &env.storage.fstype_cache {
        Some(n) => Some(FsKind::from_name(n)),
        // No folder yet (a read-only open): there is no database to open.
        None if c.exists() => Some(fs_kind(c).map_err(io_err(c))?),
        None => None,
    };
    if let Some(kind) = cache_kind
        && !kind.is_local()
    {
        return Err(Error::Environment(format!(
            "FOTELA_CACHE ({}) is on {}; it must name a folder on a local disk",
            c.display(),
            describe(&kind)
        )));
    }
    let cache_dir = c.join(instance.to_string());
    if create {
        for dir in ["db", "derived"] {
            let p = cache_dir.join(dir);
            fs::create_dir_all(&p).map_err(io_err(&p))?;
        }
    }
    Ok(Placement { data_kind, cache_dir })
}

/// What opens a keyring.
pub enum Opener {
    Passphrase(Typed),
    Recovery(Typed),
}

impl Instance {
    /// Create a new, empty data directory in plain mode.
    pub fn init(root: &Path, env: &Env) -> Result<InstanceDoc> {
        Self::init_in(root, env, None)
    }

    /// Create one in encrypted mode, which `passphrase` opens, and `recovery` when that is lost.
    pub fn init_encrypted(root: &Path, env: &Env, passphrase: &Passphrase, recovery: &RecoveryCode) -> Result<InstanceDoc> {
        if cfg!(windows) {
            return Err(Error::Environment(
                "an encrypted data directory cannot be made on Windows: photos being decoded would lie on the disk in the clear"
                    .into(),
            ));
        }
        Self::init_in(root, env, Some((passphrase, recovery)))
    }

    fn init_in(root: &Path, env: &Env, encrypted: Option<(&Passphrase, &RecoveryCode)>) -> Result<InstanceDoc> {
        fs::create_dir_all(root).map_err(io_err(root))?;
        if root.join(INSTANCE_DOC).exists() {
            return Err(Error::Environment(format!(
                "{} is already a fotela data directory",
                root.display()
            )));
        }
        if fs::read_dir(root).map_err(io_err(root))?.next().is_some() {
            return Err(Error::Environment(format!("{} is not empty", root.display())));
        }
        let doc = InstanceDoc {
            format_version: FORMAT_VERSION,
            instance_id: InstanceId::from_u128(env.new_id()),
            mode: if encrypted.is_some() { Mode::Encrypted } else { Mode::Plain },
            created_at: env.clock.now(),
            originals_elsewhere: false,
        };
        let Placement { cache_dir, .. } = place(root, &doc.instance_id, env, true)?;
        // Never in a build that ships, whatever its environment says.
        let cost = match cfg!(debug_assertions) && env.tuning.keyring_costs_nothing {
            true => Cost::NONE,
            false => Cost::REAL,
        };
        let keys = encrypted.map(|(p, r)| Keys::create(root, p, r, cost)).transpose()?;
        let store = open_store(root, &cache_dir, env, Fence::new(), keys)?;
        for dir in ["db", "derived"] {
            let p = cache_dir.join(dir);
            fs::create_dir_all(&p).map_err(io_err(&p))?;
        }
        store.put_doc(&DocScope::Instance, CONFIG, DEFAULT_CONFIG.as_bytes())?;
        Index::create(&index_file(&store, &cache_dir), false)?.close()?;
        // Written last: its presence is what makes the directory an instance.
        store.put_doc(&DocScope::Instance, INSTANCE_DOC, &doc.to_bytes())?;
        Ok(doc)
    }

    /// Open for writing. Takes the exclusive lock and repairs whatever an
    /// interrupted run left behind (design doc §6.4).
    pub fn open(root: &Path, env: Env) -> Result<Self> {
        let doc = read_instance_doc(root)?;
        let passphrase = ask_passphrase(&doc, &env)?;
        Self::open_as(root, env, doc, |env| unlock(root, passphrase, env))
    }

    /// The same for a data directory that was just restored, with the keys it was restored with.
    pub(crate) fn open_restored(root: &Path, env: Env, keys: Option<Keys>) -> Result<Self> {
        let doc = read_instance_doc(root)?;
        Self::open_as(root, env, doc, |env| keys.map(|keys| ready(keys, env)).transpose())
    }

    fn open_as(root: &Path, env: Env, mut doc: InstanceDoc, keys: impl FnOnce(&Env) -> Result<Option<Keys>>) -> Result<Self> {
        let placement = place(root, &doc.instance_id, &env, true)?;
        let lock = DirLock::acquire(root, &placement.data_kind, &env, true)?;
        let store = open_store(root, &placement.cache_dir, &env, lock.fence(), keys(&env)?)?;
        knows_its_storage(&doc, &store)?;
        if store.is_storing() && !doc.originals_elsewhere {
            // Before anything is moved there.
            doc.originals_elsewhere = true;
            store.put_doc(&DocScope::Instance, INSTANCE_DOC, &doc.to_bytes())?;
        }
        let libraries = store.libraries()?;
        let lease = lock.mode() == LockMode::Lease;
        let data_dir = Located::at(fs::canonicalize(root).map_err(io_err(root))?);
        let index_file = index_file(&store, &placement.cache_dir);
        let mut this = Self {
            root: root.to_owned(),
            data_dir,
            cache_dir: placement.cache_dir,
            data_kind: placement.data_kind,
            doc,
            store,
            index: None,
            index_file,
            env,
            libraries,
            journal: RefCell::new(HashMap::new()),
            appends: std::cell::Cell::new(0),
            watch_writes: std::cell::Cell::new(0),
            leftovers: RefCell::new(Vec::new()),
            settled_uploads: RefCell::default(),
            read_only: false,
            look_only: LookOnly::default(),
            notes: Vec::new(),
            epoch_stale: false,
            _lock: lock,
        };
        if !this.data_kind.is_local() || lease {
            for w in this.store.probe(this.env.storage.fs_checks, &RealOps)? {
                this.env.warning(&w);
            }
            this.notes
                .push("checked how the file system behaves (create, flush, rename, flush a folder)".into());
        }
        // The new epoch goes into the data directory before recovery touches
        // anything and beside the index only once recovery has finished, so an
        // open that stops in between leaves the two different, and the next
        // open rebuilds.
        let stale = epoch_differs(&this.root, &this.cache_dir)?.then(|| EPOCH_STALE.to_owned());
        // In lease mode the previous holder's record says too which index it
        // kept up to date (OpenSpec `lockless-filesystems` D6).
        let stale = match this._lock.previous() {
            Some(previous) => stale.or(lease_epoch_differs(previous, &this.cache_dir)?),
            None => stale,
        };
        let epoch = ulid::Ulid::generate().to_string();
        let durable = this.env.tuning.durable;
        record_epoch(&data_epoch_path(&this.root), &epoch, durable)?;
        this.recover(stale)?;
        record_epoch(&cache_epoch_path(&this.cache_dir), &epoch, durable)?;
        if let Some(lease) = this._lock.lease() {
            let own = lease.epoch();
            record_epoch(&lease_epoch_path(&this.cache_dir), &own.to_string(), durable)?;
            lease.set_index_epoch(own)?;
        }
        Ok(this)
    }

    /// Open without changing anything on disk: for `verify` and `status`.
    /// Fails if a writer holds the directory.
    pub fn open_read_only(root: &Path, env: Env) -> Result<Self> {
        let doc = read_instance_doc(root)?;
        let passphrase = ask_passphrase(&doc, &env)?;
        let placement = place(root, &doc.instance_id, &env, false)?;
        let lock = DirLock::acquire(root, &placement.data_kind, &env, false)?;
        if let Some(previous) = lock.previous()
            && let Some(why) = lease_epoch_differs(previous, &placement.cache_dir)?
        {
            return Err(Error::Environment(format!(
                "the index in {} is stale: {why}; run a command that writes (`fotela repair`, say) first",
                placement.cache_dir.join("db").display()
            )));
        }
        let store = open_store(
            root,
            &placement.cache_dir,
            &env,
            lock.fence(),
            unlock(root, passphrase, &env)?,
        )?;
        knows_its_storage(&doc, &store)?;
        let libraries = store.libraries()?;
        let index_file = index_file(&store, &placement.cache_dir);
        let index = Index::open_read_only(&index_file)?;
        let epoch_stale = epoch_differs(root, &placement.cache_dir)?;
        if epoch_stale && index.is_some() {
            env.warning(&format!(
                "the index in {} is stale: {EPOCH_STALE}; the next command that writes rebuilds it",
                placement.cache_dir.join("db").display()
            ));
        }
        let this = Self {
            root: root.to_owned(),
            data_dir: Located::at(fs::canonicalize(root).map_err(io_err(root))?),
            cache_dir: placement.cache_dir,
            data_kind: placement.data_kind,
            doc,
            store,
            index_file,
            index,
            env,
            libraries,
            journal: RefCell::new(HashMap::new()),
            appends: std::cell::Cell::new(0),
            watch_writes: std::cell::Cell::new(0),
            leftovers: RefCell::new(Vec::new()),
            settled_uploads: RefCell::default(),
            read_only: true,
            look_only: LookOnly::default(),
            notes: Vec::new(),
            epoch_stale,
            _lock: lock,
        };
        for lib in &this.libraries {
            this.refresh_journal_pos(&lib.library_id)?;
        }
        Ok(this)
    }

    /// Why a read-only instance cannot be shown as it is, if it cannot: the
    /// index is missing, or the truth files have moved on without it. All of
    /// these are things the next writer repairs when it starts.
    pub(crate) fn index_lag(&self) -> Result<Option<String>> {
        let Some(ix) = &self.index else {
            return Ok(Some("the index is missing or from another version".into()));
        };
        if self.epoch_stale {
            return Ok(Some(EPOCH_STALE.into()));
        }
        if let Some(why) = self.index_is_stale(ix)? {
            return Ok(Some(why));
        }
        for lib in &self.libraries {
            if self
                .meta()
                .get_doc(&DocScope::Library(lib.library_id.clone()), IMPORTING)?
                .is_some()
            {
                return Ok(Some(format!("an import into library {} did not finish", self.log_name(lib))));
            }
            if self
                .meta()
                .get_doc(&DocScope::Library(lib.library_id.clone()), MERGING)?
                .is_some()
            {
                return Ok(Some(format!("a merge in library {} did not finish", self.log_name(lib))));
            }
            if self
                .meta()
                .get_doc(&DocScope::Library(lib.library_id.clone()), RETURNING)?
                .is_some()
            {
                return Ok(Some(format!(
                    "putting back into library {} did not finish",
                    self.log_name(lib)
                )));
            }
            let applied = index::applied_seq(ix.conn(), &lib.library_id)?;
            let last = self.journal_pos(&lib.library_id)?.last_seq;
            if applied < last {
                return Ok(Some(format!(
                    "library {} has {} journal records the index has not seen",
                    self.log_name(lib),
                    last - applied
                )));
            }
        }
        Ok(None)
    }

    /// Take a read-only instance apart, keeping its lock.
    pub(crate) fn into_parts(self) -> (Stores, Option<Index>, Vec<LibraryDoc>, DirLock) {
        (self.store, self.index, self.libraries, self._lock)
    }

    /// The lease this instance holds, in lease mode: for whoever must stop
    /// the process cleanly (signals, `serve` when the lease is lost).
    pub fn lease(&self) -> Option<crate::LeaseHandle> {
        self._lock.lease().map(|l| l.handle())
    }

    /// The fence the store writes behind; closed once the lease is lost or a
    /// signal stops the process.
    pub(crate) fn fence(&self) -> Fence {
        self._lock.fence()
    }

    pub(crate) fn blobs(&self) -> &dyn BlobStore {
        &self.store
    }
    /// The whole store, for what only `Stores` offers (uploads in staging).
    pub(crate) fn stores(&self) -> &Stores {
        &self.store
    }
    pub(crate) fn meta(&self) -> &dyn MetaStore {
        &self.store
    }
    pub(crate) fn index(&self) -> &Index {
        self.index.as_ref().expect("a writable instance always has an index")
    }
    pub(crate) fn index_file(&self) -> &IndexFile {
        &self.index_file
    }

    /// How an index issue names the index: relative to the data directory
    /// when it lives there, otherwise by its full path.
    pub(crate) fn index_subject(&self) -> String {
        if self.env.storage.cache_root.is_none() {
            "db/index.db".to_owned()
        } else {
            self.index_file.path().display().to_string()
        }
    }

    pub fn libraries(&self) -> &[LibraryDoc] {
        &self.libraries
    }

    /// The data directory, as it was given when this instance was opened.
    pub fn data_dir(&self) -> &Path {
        &self.root
    }

    /// Plain or encrypted, as `init` chose.
    pub fn mode(&self) -> fotela_protocol::Mode {
        self.doc.mode
    }

    /// What a line of the log calls `lib`: its name, or its id where the log must name nothing.
    pub fn log_name(&self, lib: &LibraryDoc) -> String {
        match self.doc.mode {
            Mode::Plain => lib.slug.to_string(),
            Mode::Encrypted => lib.library_id.to_string(),
        }
    }

    /// Its own stores, for reading originals apart from the writer.
    pub fn stores_beside(&self) -> Result<Stores> {
        Ok(self.store.beside(&self.root, &self.cache_dir, Durability::Skip)?)
    }

    /// What the storage of the originals has yet to take and to delete, once it was asked which it
    /// has; none where they stay in the data directory. Second, why it could not be asked: then an
    /// original counts as waiting although it may be there. Waits for the network.
    pub fn originals_waiting(&self) -> Result<Option<(Waits, Option<String>)>> {
        if !self.stores().is_storing() {
            return Ok(None);
        }
        let asked = match self.stores().find_sent() {
            Ok(()) => None,
            Err(StoreError::Unreachable(why)) => Some(why),
            Err(e) => return Err(e.into()),
        };
        Ok(Some((self.stores().waits()?, asked)))
    }

    /// Makes the folder in the storage of the originals this data directory's. Says whether another
    /// one had it. Waits for the network.
    pub fn take_over_originals(&self) -> Result<bool> {
        if !self.stores().is_storing() {
            let why = "the originals of this data directory are in no storage: config.toml has no [originals]";
            return Err(Error::Environment(why.into()));
        }
        Ok(self.stores().take_over()?)
    }

    /// Whether an original is there with content of `size` bytes, as far as can be said at once:
    /// one in a storage is, unless somebody found that it is not.
    pub(crate) fn has_length(&self, lib: &LibraryId, locator: &Locator, size: u64) -> Result<bool> {
        match self.stores().known(lib, locator) {
            // Of a length no encrypted file has.
            Err(e) if e.is_damage() => Ok(false),
            known => Ok(match known? {
                Known::Here(len) => len == size,
                Known::There => true,
                Known::Lost => false,
            }),
        }
    }

    /// The keys of an encrypted data directory.
    pub(crate) fn keys(&self) -> Option<Keys> {
        self.store.keys().cloned()
    }

    /// Whether opening `root` asks for a passphrase.
    pub fn is_encrypted(root: &Path) -> Result<bool> {
        Ok(read_instance_doc(root)?.mode == Mode::Encrypted)
    }

    /// Set another passphrase for the encrypted data directory `root`. `old` opens it: the
    /// passphrase, or the recovery code. Only the keyring is written, so nothing may be using it.
    pub fn set_passphrase(root: &Path, env: &Env, old: &Opener, new: &Passphrase) -> Result<()> {
        let doc = read_instance_doc(root)?;
        if doc.mode == Mode::Plain {
            return Err(Error::Rejected(format!(
                "{} is not encrypted and has no passphrase",
                root.display()
            )));
        }
        let placement = place(root, &doc.instance_id, env, false)?;
        let _lock = DirLock::acquire(root, &placement.data_kind, env, true)?;
        let keys = match old {
            Opener::Passphrase(typed) => Keys::unlock(root, typed)?,
            Opener::Recovery(typed) => Keys::recover(root, typed)?,
        };
        Ok(keys.set_passphrase(new)?)
    }

    /// How the data directory is held: `flock`, `lease` or `none` (§29).
    pub fn lock_mode(&self) -> &'static str {
        self._lock.mode().text()
    }

    /// The tunable values this instance was opened with.
    pub fn tuning(&self) -> &crate::Tuning {
        &self.env.tuning
    }

    /// The file where `serve` keeps its sessions, beside the index.
    pub fn sessions_file(&self) -> fotela_store::KeptFile {
        self.store.sessions_file(&self.cache_dir, self.env.tuning.durable)
    }

    /// The file where `serve` keeps the import from another service, beside the index.
    pub fn moving_file(&self) -> fotela_store::KeptFile {
        self.store.moving_file(&self.cache_dir, self.env.tuning.durable)
    }

    /// The search packs and settings, beside the index.
    pub fn search_folder(&self) -> fotela_store::SearchFolder {
        self.store.search_folder(&self.cache_dir, self.env.tuning.durable)
    }

    /// The border files of place names, beside the index. Not sealed in an encrypted data
    /// directory: they are the same for everybody.
    pub fn places_folder(&self) -> fotela_store::PlacesFolder {
        fotela_store::PlacesFolder::in_cache(&self.cache_dir, self.env.tuning.durable)
    }

    /// The face models that were downloaded, beside the index. Not sealed in an encrypted data
    /// directory: they are the same for everybody.
    pub fn face_models_folder(&self) -> fotela_store::FaceModelsFolder {
        fotela_store::FaceModelsFolder::in_cache(&self.cache_dir, self.env.tuning.durable)
    }

    /// The landmark files, in a folder of their own within that one.
    pub fn landmarks_folder(&self) -> fotela_store::PlacesFolder {
        self.places_folder().landmarks()
    }

    /// Stores what a border file says of these positions.
    pub fn places_put(&self, found: &[(Position, Placed)]) -> Result<()> {
        self.changeable()?;
        Ok(self.index().tx(|conn| index::put_places(conn, found))?)
    }

    /// Stores what a landmark file says of these positions.
    pub fn landmarks_put(&self, found: &[(Position, Marked)]) -> Result<()> {
        self.changeable()?;
        Ok(self.index().tx(|conn| index::put_landmarks(conn, found))?)
    }

    /// Removes at most `limit` of what was stored of such a file; how many were removed.
    pub fn looked_clear(&self, looked: Looked, limit: u32) -> Result<usize> {
        self.changeable()?;
        Ok(self.index().tx(|conn| index::clear_looked(conn, looked, limit))?)
    }

    /// Stores the faces matched to people of the library, and removes the matches of the faces `gone`.
    /// Also while look only, as finding faces goes on then: without them a matched face would be on
    /// nobody's page and among no questions after the index was built again.
    pub fn face_matches_put(&self, lib: &LibraryId, gone: &[FaceRef], found: &[index::FaceMatch]) -> Result<()> {
        self.writable()?;
        Ok(self.index().tx(|conn| index::put_face_matches(conn, lib, gone, found))?)
    }

    /// Removes every match stored for the library; how many there were.
    pub fn face_matches_clear(&self, lib: &LibraryId) -> Result<usize> {
        self.writable()?;
        Ok(self.index().tx(|conn| index::clear_face_matches(conn, lib))?)
    }

    /// What recovery did while this instance was opened.
    pub fn recovery_notes(&self) -> &[String] {
        &self.notes
    }

    pub fn library(&self, slug: &str) -> Result<&LibraryDoc> {
        self.libraries.iter().find(|l| l.slug.as_str() == slug).ok_or_else(|| {
            Error::Rejected(format!(
                "no library {slug:?}; create it first, from the settings of the page or with `fotela library create {slug}`"
            ))
        })
    }

    /// The switch that [`Instance::set_look_only`] throws, to be read on any thread.
    pub fn look_only(&self) -> &LookOnly {
        &self.look_only
    }

    /// Only `serve` does this, as `[operator]` says. The writer thread owns the instance, so what was
    /// queued before has been done, and what comes after finds it so.
    pub fn set_look_only(&self, on: bool) {
        self.look_only.0.store(on, Ordering::Release);
    }

    /// As [`Instance::writable`], for what changes a library or who may use it: refused while look only.
    pub(crate) fn changeable(&self) -> Result<()> {
        self.writable()?;
        match self.look_only.is_on() {
            true => Err(Error::LookOnly),
            false => Ok(()),
        }
    }

    pub(crate) fn writable(&self) -> Result<()> {
        if self.read_only {
            Err(Error::Environment("this instance was opened read-only".into()))
        } else {
            Ok(())
        }
    }

    pub(crate) fn refresh_journal_pos(&self, lib: &LibraryId) -> Result<JournalPos> {
        let info = self.meta().journal_info(lib)?;
        let pos = JournalPos {
            last_seq: info.last_seq,
            tail_records: info.tail_records,
            tail_bytes: info.tail_bytes,
        };
        self.journal.borrow_mut().insert(lib.clone(), pos);
        Ok(pos)
    }

    pub(crate) fn journal_pos(&self, lib: &LibraryId) -> Result<JournalPos> {
        if let Some(pos) = self.journal.borrow().get(lib) {
            return Ok(*pos);
        }
        self.refresh_journal_pos(lib)
    }

    pub fn create_library(&mut self, slug: &str, name: Option<&str>) -> Result<LibraryDoc> {
        self.new_library(slug, name, None)
    }

    /// Create a library whose originals stay in `folder`, a folder of the
    /// user's. Nothing is created or changed there, now or later; `scan`
    /// indexes it. The folder itself is not looked at again here: it is
    /// compared, as `ExternalFolder::check` found it, with the data directory,
    /// the other external libraries and the watched folders, each of these as
    /// recorded and as `around` (those folders, resolved by the caller) says
    /// it is now: a watched folder with the delete switch inside it would
    /// remove its files.
    pub fn create_external_library(
        &mut self,
        slug: &str,
        name: Option<&str>,
        folder: &ExternalFolder,
        around: &Resolved,
    ) -> Result<LibraryDoc> {
        self.writable()?;
        let dir = &folder.found;
        if dir.overlaps(&self.data_dir) {
            return Err(Error::Rejected(
                "the external folder and the data directory must not contain one another".into(),
            ));
        }
        for other in &self.libraries {
            let Some(root) = &other.external_root else { continue };
            if around.overlaps(dir, root) {
                return Err(Error::Rejected(format!(
                    "{} overlaps the folder of library {}",
                    folder.path().display(),
                    other.slug
                )));
            }
        }
        for other in self.watch_folders()? {
            if around.overlaps(dir, &other.dir) {
                return Err(Error::Rejected(format!(
                    "{} overlaps the watched folder {}",
                    folder.path().display(),
                    other.dir
                )));
            }
        }
        self.new_library(slug, name, Some(folder.text.clone()))
    }

    fn new_library(&mut self, slug: &str, name: Option<&str>, external_root: Option<String>) -> Result<LibraryDoc> {
        self.changeable()?;
        let slug = Slug::parse(slug)
            .map_err(|_| Error::Rejected(format!("{slug:?} is not a valid library name: use 1 to 32 of a-z, 0-9 and -")))?;
        if self.libraries.iter().any(|l| l.slug == slug) {
            return Err(Error::Rejected(format!("library {:?} already exists", slug.as_str())));
        }
        let doc = LibraryDoc {
            v: 1,
            library_id: LibraryId::from_u128(self.env.new_id()),
            name: name.unwrap_or(slug.as_str()).to_owned(),
            slug,
            created_at: self.env.clock.now(),
            external_root,
        };
        self.store.create_library(&doc)?;
        self.index().tx(|conn| -> Result<()> {
            index::upsert_library(conn, &doc)?;
            index::open_feed(conn, &doc.library_id, &ulid::Ulid::generate().to_string())?;
            Ok(())
        })?;
        self.libraries.push(doc.clone());
        self.libraries.sort_by(|a, b| a.slug.cmp(&b.slug));
        Ok(doc)
    }

    /// `epoch_stale` is why the index must be rebuilt whatever it looks like, if it must.
    fn recover(&mut self, epoch_stale: Option<String>) -> Result<()> {
        for lib in &self.libraries {
            self.blobs().clear_staging(&lib.library_id)?;
            let cut = self.meta().journal_recover(&lib.library_id)?;
            if cut > 0 {
                self.notes.push(format!(
                    "library {}: dropped {cut} bytes of an unfinished journal record",
                    self.log_name(lib)
                ));
            }
            self.refresh_journal_pos(&lib.library_id)?;
        }

        // Before anything reads the sidecars: those of a half-done merge
        // list the same content twice.
        let merged = self.finish_merges()?;

        let db_dir = self.cache_dir.join("db");
        fs::create_dir_all(&db_dir).map_err(io_err(&db_dir))?;
        self.index = Index::open(&self.index_file, self.env.tuning.durable)?;
        let stale = match &self.index {
            None => Some("the index is missing or from another version".to_owned()),
            Some(ix) => epoch_stale.map_or_else(|| self.index_is_stale(ix), |why| Ok(Some(why)))?,
        };
        // A merge is seen by the index only through a rebuild.
        let stale = stale.or_else(|| (!merged.is_empty()).then(|| "a merge was interrupted".to_owned()));
        let stale = match stale {
            None if self.returning()? => Some("putting back from a backup was interrupted".to_owned()),
            stale => stale,
        };
        if let Some(why) = stale {
            self.notes.push(format!("rebuilding the index: {why}"));
            self.rebuild_index()?;
            self.clear_merge_markers(&merged)?;
            return Ok(());
        }

        // Before anything below stamps a change.
        self.open_feeds()?;
        for lib in self.libraries.clone() {
            let scope = DocScope::Library(lib.library_id.clone());
            if self.meta().get_doc(&scope, IMPORTING)?.is_some() {
                // An import did not finish: some sidecars may not have made
                // it into the index. Writing all of them again is idempotent.
                let loaded = self.index().tx(|conn| rebuild::load_sidecars(self.meta(), conn, &lib))?;
                self.meta().delete_doc(&scope, IMPORTING)?;
                self.notes.push(format!(
                    "library {}: an import was interrupted; re-read {} sidecars",
                    self.log_name(&lib),
                    loaded.sidecars
                ));
            }
            let from = index::applied_seq(self.index().conn(), &lib.library_id)? + 1;
            let replayed = rebuild::replay(self, self.index(), &lib, from, PurgeFiles::Delete)?;
            if replayed.records > 0 {
                self.notes.push(format!(
                    "library {}: applied {} journal records the index had not seen",
                    self.log_name(&lib),
                    replayed.records
                ));
            }
        }
        self.record_recovered_leftovers();
        Ok(())
    }

    /// Tell the index that a writer begins here (design doc §31). Not from
    /// `Env.ids`: an id that could come up again would make a position from
    /// another index look like one of this index.
    pub(crate) fn open_feeds(&self) -> Result<()> {
        self.index().tx(|conn| -> Result<()> {
            for (lib, open_id) in self.new_opens() {
                index::open_feed(conn, &lib, &open_id)?;
            }
            Ok(())
        })
    }

    /// One id each: a position of one library means nothing in another.
    pub(crate) fn new_opens(&self) -> Vec<(LibraryId, String)> {
        (self.libraries.iter())
            .map(|lib| (lib.library_id.clone(), ulid::Ulid::generate().to_string()))
            .collect()
    }

    /// Whether a putting-back left sidecars the index may not know.
    pub(crate) fn returning(&self) -> Result<bool> {
        for lib in &self.libraries {
            if self
                .meta()
                .get_doc(&DocScope::Library(lib.library_id.clone()), RETURNING)?
                .is_some()
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Cheap signs that the index does not belong to these truth files.
    fn index_is_stale(&self, ix: &Index) -> Result<Option<String>> {
        let mut known = index::known_libraries(ix.conn())?;
        let mut on_disk: Vec<String> = self.libraries.iter().map(|l| l.library_id.to_string()).collect();
        known.sort();
        on_disk.sort();
        if known != on_disk {
            return Ok(Some("its set of libraries differs from the one on disk".into()));
        }
        for lib in &self.libraries {
            let applied = index::applied_seq(ix.conn(), &lib.library_id)?;
            let last = self.journal_pos(&lib.library_id)?.last_seq;
            if applied > last {
                return Ok(Some(format!(
                    "library {} has applied journal record {applied} but the journal ends at {last}",
                    lib.slug
                )));
            }
        }
        Ok(None)
    }

    pub fn status(&self) -> Result<Status> {
        let mut libraries = Vec::new();
        for lib in &self.libraries {
            let counts = match &self.index {
                Some(ix) => index::counts(ix.conn(), &lib.library_id)?,
                None => index::Counts::default(),
            };
            let info = self.meta().journal_info(&lib.library_id)?;
            libraries.push(LibraryStatus {
                slug: lib.slug.to_string(),
                library_id: lib.library_id.to_string(),
                name: lib.name.clone(),
                assets: counts.assets,
                trashed: counts.trashed,
                blobs: counts.blobs,
                bytes: counts.bytes,
                albums: counts.albums,
                journal_seq: info.last_seq,
                journal_segments: info.segments.len(),
            });
        }
        Ok(Status {
            data_dir: self.root.display().to_string(),
            instance_id: self.doc.instance_id.to_string(),
            mode: self.doc.mode,
            format_version: self.doc.format_version,
            libraries,
            recovery: self.notes.clone(),
        })
    }

    /// The canonical dump of the index (design doc §8.2).
    pub fn dump(&self) -> Result<String> {
        match &self.index {
            Some(ix) => Ok(index::dump(ix.conn())?),
            None => Err(Error::Environment("there is no usable index; run `fotela rebuild`".into())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(path: &str, ids: &[(u64, u64)]) -> Located {
        Located {
            path: path.into(),
            ids: ids.to_vec(),
        }
    }

    #[test]
    fn a_folder_known_by_two_paths_is_inside_or_around_another_by_its_identity_as_well_as_by_its_path() {
        // `/media/usb/Photos` is `/mnt/photos` mounted a second time.
        let library = at("/mnt/photos", &[(1, 10), (1, 2), (1, 1)]);
        let drop = at("/media/usb/Photos/drop", &[(1, 11), (1, 10), (2, 5), (2, 1)]);
        let usb = at("/media/usb", &[(2, 5), (2, 1)]);
        let apart = at("/media/usb/other", &[(1, 12), (2, 5), (2, 1)]);
        assert!(drop.overlaps(&library) && library.overlaps(&drop), "inside");
        assert!(
            at("/media/usb/Photos", &[(1, 10), (2, 5), (2, 1)]).overlaps(&library),
            "the same"
        );
        assert!(usb.overlaps(&drop) && drop.overlaps(&usb), "around, by path");
        assert!(!apart.overlaps(&library) && !library.overlaps(&apart));
        assert!(
            at("/mnt/photos2", &[]).overlaps(&at("/mnt/photos2/x", &[])),
            "without identities, by path"
        );
    }
}

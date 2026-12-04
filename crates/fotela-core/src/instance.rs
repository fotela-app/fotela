//! Opening a data directory, and the recovery that happens on the way.

use crate::dirlock::{DirLock, LockMode};
use crate::lease::PreviousIndex;
use crate::rebuild::{self, PurgeFiles};
use crate::{Env, Error, Result, io_err};
use fotela_index::{self as index, Index};
use fotela_protocol::{FORMAT_VERSION, InstanceDoc, InstanceId, LibraryDoc, LibraryId, Mode, Slug};
use fotela_store::lock_state::{cache_epoch_path, data_epoch_path, lease_epoch_path, read_epoch, record_epoch};
use fotela_store::{
    BlobStore, DocScope, Durability, ExternalStore, Fence, FsFamily, FsKind, MetaStore, RealOps, Stores, fs_kind,
};
use std::cell::RefCell;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

pub(crate) const INSTANCE_DOC: &str = "instance.json";
pub(crate) const IMPORTING: &str = ".importing";
/// Present while a merge is being written: names the pairs, so that the
/// next writer can finish them (see `merge.rs`).
pub(crate) const MERGING: &str = ".merging";
const CONFIG: &str = "config.toml";

const DEFAULT_CONFIG: &str = "\
# fotela configuration.
#
# Nothing is configurable yet. The mode of this data directory (plain or
# encrypted) is recorded in instance.json and cannot be changed in place.
";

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
    /// Where `db/` and `derived/` live; the data root when no cache is set.
    pub(crate) cache_dir: PathBuf,
    pub(crate) data_kind: FsKind,
    pub(crate) doc: InstanceDoc,
    pub(crate) store: Stores,
    /// `None` only in a read-only instance whose index is missing or stale.
    pub(crate) index: Option<Index>,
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
    pub(crate) read_only: bool,
    /// What recovery did while opening, for the curious.
    pub(crate) notes: Vec<String>,
    /// Set in a read-only instance whose index is not the one the last
    /// writer kept up to date (see [`epoch_differs`]); always false in a
    /// writable one, whose open rebuilt such an index.
    pub(crate) epoch_stale: bool,
    _lock: DirLock,
}

/// The folder of an external library, looked at before the library is
/// created: a folder, by the path it really has (symbolic links resolved),
/// which is what `external_root` records. Looked at apart from the instance,
/// so that a server does it off its writer thread: a folder on a share that
/// hangs holds up the request, not every write.
#[derive(Debug, Clone)]
pub struct ExternalFolder(String);

impl ExternalFolder {
    pub fn check(dir: &Path) -> Result<ExternalFolder> {
        if !dir.is_dir() {
            return Err(Error::Rejected(format!("{} is not a folder", dir.display())));
        }
        let path = fs::canonicalize(dir).map_err(io_err(dir))?;
        match path.into_os_string().into_string() {
            Ok(text) => Ok(ExternalFolder(text)),
            Err(path) => Err(Error::Rejected(format!(
                "{} cannot be recorded: its path is not valid Unicode",
                Path::new(&path).display()
            ))),
        }
    }

    pub fn path(&self) -> &Path {
        Path::new(&self.0)
    }
}

/// Where folders recorded by their path lead now: a part of a recorded path
/// may have become a symbolic link since (a share mounted elsewhere). Looked
/// up apart from the instance, so that a server does it off its writer
/// thread: a share that hangs holds up the request, not every write. A path
/// that cannot be resolved is left out and compared as recorded.
#[derive(Debug, Clone, Default)]
pub struct Resolved(HashMap<String, PathBuf>);

impl Resolved {
    /// Resolve each recorded path.
    pub fn of<'a>(recorded: impl IntoIterator<Item = &'a str>) -> Resolved {
        let found = recorded
            .into_iter()
            .filter_map(|path| Some((path.to_owned(), fs::canonicalize(path).ok()?)));
        Resolved(found.collect())
    }

    /// The folders of the external libraries among `libraries`.
    pub fn external_roots(libraries: &[LibraryDoc]) -> Resolved {
        Resolved::of(libraries.iter().filter_map(|l| l.external_root.as_deref()))
    }

    /// Whether `dir` (a path with its links resolved) equals, contains or
    /// lies inside the folder recorded as `recorded`, as recorded or where it
    /// leads now.
    pub(crate) fn overlaps(&self, dir: &Path, recorded: &str) -> bool {
        overlaps(dir, Path::new(recorded)) || self.0.get(recorded).is_some_and(|now| overlaps(dir, now))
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
    let doc = InstanceDoc::parse(&bytes)?;
    if doc.mode != Mode::Plain {
        return Err(Error::Environment(
            "this data directory is encrypted; this build only supports plain mode".into(),
        ));
    }
    Ok(doc)
}

fn open_store(root: &Path, cache_dir: &Path, env: &Env, fence: Fence) -> Result<Stores> {
    let durability = if env.tuning.durable {
        Durability::Flush
    } else {
        Durability::Skip
    };
    Ok(Stores::open_fenced(root, cache_dir, durability, fence)?)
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

impl Instance {
    /// Create a new, empty data directory in plain mode.
    pub fn init(root: &Path, env: &Env) -> Result<InstanceDoc> {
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
            mode: Mode::Plain,
            created_at: env.clock.now(),
        };
        let Placement { cache_dir, .. } = place(root, &doc.instance_id, env, true)?;
        let store = open_store(root, &cache_dir, env, Fence::new())?;
        for dir in ["db", "derived"] {
            let p = cache_dir.join(dir);
            fs::create_dir_all(&p).map_err(io_err(&p))?;
        }
        store.put_doc(&DocScope::Instance, CONFIG, DEFAULT_CONFIG.as_bytes())?;
        Index::create(&cache_dir.join("db").join("index.db"), false)?.close()?;
        // Written last: its presence is what makes the directory an instance.
        store.put_doc(&DocScope::Instance, INSTANCE_DOC, &doc.to_bytes())?;
        Ok(doc)
    }

    /// Open for writing. Takes the exclusive lock and repairs whatever an
    /// interrupted run left behind (design doc §6.4).
    pub fn open(root: &Path, env: Env) -> Result<Self> {
        let doc = read_instance_doc(root)?;
        let placement = place(root, &doc.instance_id, &env, true)?;
        let lock = DirLock::acquire(root, &placement.data_kind, &env, true)?;
        let store = open_store(root, &placement.cache_dir, &env, lock.fence())?;
        let libraries = store.libraries()?;
        let lease = lock.mode() == LockMode::Lease;
        let mut this = Self {
            root: root.to_owned(),
            cache_dir: placement.cache_dir,
            data_kind: placement.data_kind,
            doc,
            store,
            index: None,
            env,
            libraries,
            journal: RefCell::new(HashMap::new()),
            appends: std::cell::Cell::new(0),
            watch_writes: std::cell::Cell::new(0),
            leftovers: RefCell::new(Vec::new()),
            read_only: false,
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
        let store = open_store(root, &placement.cache_dir, &env, lock.fence())?;
        let libraries = store.libraries()?;
        let index = Index::open_read_only(&placement.cache_dir.join("db").join("index.db"))?;
        let epoch_stale = epoch_differs(root, &placement.cache_dir)?;
        if epoch_stale && index.is_some() {
            env.warning(&format!(
                "the index in {} is stale: {EPOCH_STALE}; the next command that writes rebuilds it",
                placement.cache_dir.join("db").display()
            ));
        }
        let this = Self {
            root: root.to_owned(),
            cache_dir: placement.cache_dir,
            data_kind: placement.data_kind,
            doc,
            store,
            index,
            env,
            libraries,
            journal: RefCell::new(HashMap::new()),
            appends: std::cell::Cell::new(0),
            watch_writes: std::cell::Cell::new(0),
            leftovers: RefCell::new(Vec::new()),
            read_only: true,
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
                return Ok(Some(format!("an import into library {} did not finish", lib.slug)));
            }
            if self
                .meta()
                .get_doc(&DocScope::Library(lib.library_id.clone()), MERGING)?
                .is_some()
            {
                return Ok(Some(format!("a merge in library {} did not finish", lib.slug)));
            }
            let applied = index::applied_seq(ix.conn(), &lib.library_id)?;
            let last = self.journal_pos(&lib.library_id)?.last_seq;
            if applied < last {
                return Ok(Some(format!(
                    "library {} has {} journal records the index has not seen",
                    lib.slug,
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
    /// The store over the folder of an external library; `None` for a
    /// library whose originals are in the data directory. Only `scan`, the
    /// importer of an external library, and `verify` (to tell an unreachable
    /// folder from missing files) have a use for it: everything else learns
    /// what a library can do from `blobs().capabilities(lib)`.
    pub(crate) fn external(&self, lib: &LibraryId) -> Option<&ExternalStore> {
        self.store.external(lib)
    }
    pub(crate) fn index(&self) -> &Index {
        self.index.as_ref().expect("a writable instance always has an index")
    }
    pub(crate) fn index_path(&self) -> PathBuf {
        self.cache_dir.join("db").join("index.db")
    }

    /// How an index issue names the index: relative to the data directory
    /// when it lives there, otherwise by its full path.
    pub(crate) fn index_subject(&self) -> String {
        if self.env.storage.cache_root.is_none() {
            "db/index.db".to_owned()
        } else {
            self.index_path().display().to_string()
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

    /// How the data directory is held: `flock`, `lease` or `none` (§29).
    pub fn lock_mode(&self) -> &'static str {
        self._lock.mode().text()
    }

    /// The tunable values this instance was opened with.
    pub fn tuning(&self) -> &crate::Tuning {
        &self.env.tuning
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
    /// indexes it. The folder itself is not looked at again here: only its
    /// path, against the data directory, the other external libraries and
    /// the watched folders, each of these as recorded and where `watched`
    /// (the watched folders, resolved by the caller) says it leads now: a
    /// watched folder with the delete switch inside it would remove its files.
    pub fn create_external_library(
        &mut self,
        slug: &str,
        name: Option<&str>,
        folder: &ExternalFolder,
        watched: &Resolved,
    ) -> Result<LibraryDoc> {
        self.writable()?;
        let dir = folder.path();
        let data_dir = fs::canonicalize(&self.root).map_err(io_err(&self.root))?;
        if overlaps(dir, &data_dir) {
            return Err(Error::Rejected(
                "the external folder and the data directory must not contain one another".into(),
            ));
        }
        for other in &self.libraries {
            let Some(root) = &other.external_root else { continue };
            if overlaps(dir, Path::new(root)) {
                return Err(Error::Rejected(format!(
                    "{} overlaps the folder of library {}",
                    dir.display(),
                    other.slug
                )));
            }
        }
        for other in self.watch_folders()? {
            if watched.overlaps(dir, &other.dir) {
                return Err(Error::Rejected(format!(
                    "{} overlaps the watched folder {}",
                    dir.display(),
                    other.dir
                )));
            }
        }
        self.new_library(slug, name, Some(folder.0.clone()))
    }

    fn new_library(&mut self, slug: &str, name: Option<&str>, external_root: Option<String>) -> Result<LibraryDoc> {
        self.writable()?;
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
                    lib.slug
                ));
            }
            self.refresh_journal_pos(&lib.library_id)?;
        }

        // Before anything reads the sidecars: those of a half-done merge
        // list the same content twice.
        let merged = self.finish_merges()?;

        let db_dir = self.cache_dir.join("db");
        fs::create_dir_all(&db_dir).map_err(io_err(&db_dir))?;
        self.index = Index::open(&self.index_path(), self.env.tuning.durable)?;
        let stale = match &self.index {
            None => Some("the index is missing or from another version".to_owned()),
            Some(ix) => epoch_stale.map_or_else(|| self.index_is_stale(ix), |why| Ok(Some(why)))?,
        };
        // A merge is seen by the index only through a rebuild.
        let stale = stale.or_else(|| (!merged.is_empty()).then(|| "a merge was interrupted".to_owned()));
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
                    lib.slug, loaded.sidecars
                ));
            }
            let from = index::applied_seq(self.index().conn(), &lib.library_id)? + 1;
            let replayed = rebuild::replay(self, self.index(), &lib, from, PurgeFiles::Delete)?;
            if replayed.records > 0 {
                self.notes.push(format!(
                    "library {}: applied {} journal records the index had not seen",
                    lib.slug, replayed.records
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
            for lib in &self.libraries {
                // One id each: a position of one library means nothing in another.
                index::open_feed(conn, &lib.library_id, &ulid::Ulid::generate().to_string())?;
            }
            Ok(())
        })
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

//! `fotela scan`: the importer of an external library.
//!
//! An external library's originals are a folder of the user's. A scan walks
//! it and brings fotela's own record (`meta/<slug>/`) in line with what is
//! there now. Nothing in the folder is created, changed, renamed or removed:
//! files are opened for reading, through the store, and that is all.
//!
//! Identity is content. So:
//!
//! * content the library does not know becomes a new asset, one sidecar
//!   (the commit point) and one index transaction per file, so that a run
//!   that is killed is continued by the next;
//! * a blob whose content is no longer at its recorded place but is
//!   somewhere else has moved: its sidecar is rewritten, in the blob's
//!   `locator` and `original_name` and nowhere else;
//! * an asset with a file whose content is nowhere any more is tagged
//!   [`ORIGINAL_MISSING`], through the journal like any tag, and loses the
//!   tag when every one of its files is found again.
//!
//! A file edited in place is therefore a new asset, and the asset it used to
//! be is tagged.
//!
//! What was read is remembered in the index (`external_seen`: size,
//! modification time, hash), and a file that still looks the same is not
//! read again. That is a cache: a rebuild empties it, `--full` ignores it.
//!
//! Crash safety is the import's: `.importing` is put down before the first
//! sidecar is written and removed after the index has them all.
//!
//! A scan is taken in steps ([`ScanRun`]): listing the folder and reading its
//! files need no instance, and each step that writes is short, so `serve` can
//! scan without holding its writer thread for long (OpenSpec `admin-console`,
//! D5). `fotela scan` takes the same steps in one thread ([`Instance::scan`]).
//! A folder that cannot be listed, at the start or between two parts, ends
//! the scan as "offline".

use crate::import::Skipped;
use crate::instance::IMPORTING;
use crate::rebuild::read_sidecar;
use crate::{Error, GroupItem, Instance, Result, failpoint};
use fotela_index::{self as index, PutOutcome, Seen};
use fotela_media::{Kind, Sniff};
use fotela_protocol::sidecar::{SIDECAR_VERSION, role};
use fotela_protocol::{
    AssetId, BlobEntry, ContentHash, EXTRACTOR_VERSION, Exif, LibraryId, Locator, Op, Sidecar, SidecarFile, SidecarKey, Source,
};
use fotela_store::{BlobStore, DocScope, ExternalEntry, ExternalStore, StoreError};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::io::{Read, Seek, SeekFrom};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

/// The tag of an asset one of whose files is nowhere in the folder any more.
/// It is its own folded form.
pub const ORIGINAL_MISSING: &str = "original missing";

/// Who the journal says added and removed that tag.
const ACTOR: &str = "scan";

/// How many assets one tag operation names at most.
const TAG_BATCH: usize = 500;

#[derive(Debug, Clone, Copy, Default)]
pub struct ScanOptions {
    /// Read every file again instead of trusting size and modification time.
    pub full: bool,
    /// Go on although the folder holds no file at all.
    pub accept_empty: bool,
    /// Asked from the page: a folder found empty names the page's option
    /// to go on, not the command's.
    pub from_page: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize)]
pub struct ScanReport {
    /// Files found in the folder.
    pub scanned: u64,
    /// Of those: read in full this time.
    pub hashed: u64,
    /// New assets created.
    pub assets: u64,
    /// Their size.
    pub bytes: u64,
    /// Files whose content the library already has.
    pub duplicates: u64,
    /// Files of known assets found at another place than recorded.
    pub moved: u64,
    /// Assets newly tagged `original missing`.
    pub missing: u64,
    /// Assets that lost the tag: their files are back.
    pub found: u64,
    /// Something in the folder could not be read, so no asset was tagged as
    /// missing in this run: not finding a file proves nothing then.
    pub missing_not_checked: bool,
    /// Files that are not photos or videos, not supported yet, or whose
    /// content was purged.
    pub skipped: Vec<Skipped>,
    /// Files and folders that could not be read.
    pub failed: Vec<Skipped>,
}

/// What has to be done with a file before it can be judged.
enum Job {
    /// Its hash is remembered and the library has that content (or purged
    /// it): nothing is opened.
    Nothing(ContentHash),
    /// Its hash is remembered, but the library has no such content: look at
    /// what kind of file it is again, without hashing it again.
    Look(ContentHash),
    /// Read it in full.
    Read,
}

/// What looking at a file gave.
enum What {
    /// Not looked at: the content is known.
    Known,
    Media(Kind, Box<Exif>),
    Skip(String),
}

enum Looked {
    Done { hash: ContentHash, read: bool, what: What },
    Failed(String),
}

fn sniff_and_extract(reader: &mut (impl Read + Seek)) -> std::result::Result<What, String> {
    match fotela_media::sniff(reader) {
        Ok(Sniff::Supported(kind)) => {
            let exif = Box::new(fotela_media::extract(reader, &kind));
            Ok(What::Media(kind, exif))
        }
        Ok(Sniff::Deferred(what)) => Ok(What::Skip(format!("{what}: not supported yet"))),
        Ok(Sniff::Unknown) => Ok(What::Skip("not a photo or video".into())),
        Err(e) => Err(format!("cannot be read: {e}")),
    }
}

/// Runs on a worker thread: everything here goes through the store, and
/// only ever reads.
fn look(blobs: &dyn BlobStore, lib: &LibraryId, entry: &ExternalEntry, job: &Job, known: &HashSet<ContentHash>) -> Looked {
    let hash = match job {
        Job::Nothing(hash) => {
            return Looked::Done {
                hash: hash.clone(),
                read: false,
                what: What::Known,
            };
        }
        Job::Look(hash) => Some(hash.clone()),
        Job::Read => None,
    };
    if entry.len == 0 {
        return Looked::Done {
            hash: hash.unwrap_or_else(|| ContentHash::from_bytes(blake3::hash(b"").as_bytes())),
            read: false,
            what: What::Skip("empty file".into()),
        };
    }
    let mut reader = match blobs.open(lib, &entry.locator) {
        Ok(r) => r,
        Err(e) => return Looked::Failed(format!("cannot be opened: {e}")),
    };
    let (hash, read) = match hash {
        Some(hash) => (hash, false),
        None => {
            let mut hasher = blake3::Hasher::new();
            let mut size = 0u64;
            let mut buf = vec![0u8; 1 << 16];
            loop {
                match reader.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        hasher.update(&buf[..n]);
                        size += n as u64;
                    }
                    Err(e) => return Looked::Failed(format!("cannot be read: {e}")),
                }
            }
            if size != entry.len {
                // Someone is writing it. The next scan sees another size or
                // time than is remembered (nothing is) and reads it again.
                return Looked::Failed("changed while it was being read".into());
            }
            let hash = ContentHash::from_bytes(hasher.finalize().as_bytes());
            if known.contains(&hash) {
                return Looked::Done {
                    hash,
                    read: true,
                    what: What::Known,
                };
            }
            if let Err(e) = reader.seek(SeekFrom::Start(0)) {
                return Looked::Failed(format!("cannot be read: {e}"));
            }
            (hash, true)
        }
    };
    match sniff_and_extract(&mut reader) {
        Ok(what) => Looked::Done { hash, read, what },
        Err(why) => Looked::Failed(why),
    }
}

/// A walk error as a line of the report.
fn unreadable(e: StoreError) -> Skipped {
    match e {
        StoreError::Io { path, source } => Skipped {
            path: path.display().to_string(),
            reason: format!("cannot be read: {source}"),
        },
        other => Skipped {
            path: String::new(),
            reason: other.to_string(),
        },
    }
}

/// Look at the files of one part on worker threads. The results are in the
/// order of `entries`. Only the folder's store is read.
fn look_at_all(
    folder: &ExternalStore,
    lib: &LibraryId,
    entries: &[ExternalEntry],
    jobs: &[Job],
    known: &HashSet<ContentHash>,
    workers: usize,
) -> Vec<Looked> {
    let slots: Vec<Mutex<Option<Looked>>> = entries.iter().map(|_| Mutex::new(None)).collect();
    let next = AtomicUsize::new(0);
    let workers = workers.clamp(1, entries.len().max(1));
    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(entry) = entries.get(i) else { break };
                    *slots[i].lock().unwrap() = Some(look(folder, lib, entry, &jobs[i], known));
                }
            });
        }
    });
    slots
        .into_iter()
        .map(|s| s.into_inner().unwrap().expect("every slot is filled"))
        .collect()
}

/// Put `.importing` down before the first sidecar this run writes.
fn mark(inst: &Instance, lib: &LibraryId, marked: &mut bool) -> Result<()> {
    if !*marked {
        let scope = DocScope::Library(lib.clone());
        inst.meta()
            .put_doc(&scope, IMPORTING, inst.env.clock.now().to_string().as_bytes())?;
        *marked = true;
    }
    Ok(())
}

/// Where a scan is.
enum Phase {
    /// The folder is not listed yet.
    Walk,
    /// The files, a part at a time: what to do with each is planned on the
    /// instance, the files are read without it, what was found is recorded
    /// on it.
    New,
    /// The sidecars of files found at another place, a part at a time.
    Moves,
    /// The `original missing` tags.
    Tags,
    /// Nothing is left but [`ScanRun::finish`].
    Done,
}

/// The sidecar of an asset whose files were found elsewhere: for each such
/// file, the asset, its content and where it is now.
type Move = (SidecarKey, Vec<(String, ContentHash, Locator)>);

/// A scan under way (OpenSpec `admin-console`, D5). [`ScanRun::read`] lists
/// the folder and reads its files; it needs no instance and writes nothing,
/// so a server runs it off its writer thread. [`Instance::scan_begin`],
/// [`ScanRun::step`] and [`ScanRun::finish`] read and write the index and
/// `meta/`, each step at most one part (`batch_files` files or sidecars),
/// and run where the instance is. In order: `scan_begin`, then `read` and
/// `step` in turn until `step` says nothing is left, then `finish`.
/// [`Instance::scan`] does all of it in one thread.
pub struct ScanRun {
    slug: String,
    lib: LibraryId,
    /// The folder, as recorded.
    root: String,
    folder: ExternalStore,
    options: ScanOptions,
    batch: usize,
    workers: usize,
    /// Whether the library had any file when the scan began.
    had_files: bool,
    /// The content the library has; grows as assets are made.
    known: HashSet<ContentHash>,
    phase: Phase,
    /// What the walk found, in walk order.
    entries: Vec<ExternalEntry>,
    /// The entries before this one are dealt with.
    next: usize,
    /// What to do with the part of `entries` from `next` on; planned by `step`.
    jobs: Vec<Job>,
    /// What `read` found of that part.
    looked: Vec<Looked>,
    /// Content hash → where the walk found it, in walk order.
    present: HashMap<ContentHash, Vec<Locator>>,
    /// Something in the folder could not be listed.
    walk_incomplete: bool,
    /// Planned once the new content is in, taken from the front.
    moves: Option<Vec<Move>>,
    /// A file's own name, by where it is: what a moved blob's `original_name` becomes.
    names: HashMap<Locator, String>,
    marked: bool,
    report: ScanReport,
}

impl Instance {
    /// Begin a scan of external library `slug`. Reads the index, writes
    /// nothing, and does not look at the folder.
    pub fn scan_begin(&self, slug: &str, options: ScanOptions) -> Result<ScanRun> {
        self.changeable()?;
        let lib = self.library(slug)?;
        let Some(root) = &lib.external_root else {
            return Err(Error::Rejected(format!(
                "library {slug} is not an external library; use `fotela import`"
            )));
        };
        let id = lib.library_id.clone();
        let known: HashSet<ContentHash> = (index::library_blobs(self.index().conn(), &id)?.into_iter())
            .map(|b| b.content_hash)
            .collect();
        Ok(ScanRun {
            slug: slug.to_owned(),
            folder: ExternalStore::new(id.clone(), root),
            root: root.clone(),
            lib: id,
            options,
            batch: self.env.tuning.batch_files.max(1),
            workers: self.env.tuning.workers,
            had_files: !known.is_empty(),
            known,
            phase: Phase::Walk,
            entries: Vec::new(),
            next: 0,
            jobs: Vec::new(),
            looked: Vec::new(),
            present: HashMap::new(),
            walk_incomplete: false,
            moves: None,
            names: HashMap::new(),
            marked: false,
            report: ScanReport::default(),
        })
    }

    /// Bring the record of external library `slug` in line with its folder:
    /// every step of a [`ScanRun`], in this thread. Running it again when
    /// nothing changed changes nothing, and reads no file.
    pub fn scan(&self, slug: &str, options: ScanOptions) -> Result<ScanReport> {
        let mut run = self.scan_begin(slug, options)?;
        loop {
            if let Err(e) = run.read() {
                run.finish(self)?;
                return Err(e);
            }
            if !run.step(self)? {
                return run.finish(self);
            }
        }
    }
}

impl ScanRun {
    /// The library being scanned.
    pub fn slug(&self) -> &str {
        &self.slug
    }

    /// Files dealt with, of the files the walk found (none before it).
    pub fn progress(&self) -> (u64, u64) {
        (self.next as u64, self.entries.len() as u64)
    }

    /// What the scan has found so far.
    pub fn report(&self) -> &ScanReport {
        &self.report
    }

    /// Read what the next step needs from the folder: the first time, the
    /// listing; then the files of the part the last step planned. Touches
    /// neither the index nor `meta/`. `Err` when the folder cannot be reached
    /// (the library is offline): the scan ends there, and [`ScanRun::finish`]
    /// still takes the marker away.
    pub fn read(&mut self) -> Result<()> {
        match self.phase {
            Phase::Walk => self.walk(),
            Phase::New if self.looked.is_empty() && !self.jobs.is_empty() => {
                if !self.folder.online() {
                    return Err(Error::Environment(format!(
                        "library {} went offline during the scan: its folder {} cannot be listed any more; \
                         what was scanned before stays in the library",
                        self.slug, self.root
                    )));
                }
                let end = self.next + self.jobs.len();
                self.looked = look_at_all(
                    &self.folder,
                    &self.lib,
                    &self.entries[self.next..end],
                    &self.jobs,
                    &self.known,
                    self.workers,
                );
                Ok(())
            }
            _ => Ok(()),
        }
    }

    /// List the folder, deciding before anything is written whether it can
    /// be scanned at all.
    fn walk(&mut self) -> Result<()> {
        let offline = || {
            let remedy = if self.options.from_page {
                "scan it again and accept an empty folder".to_owned()
            } else {
                format!("run `fotela scan --library {} --accept-empty`", self.slug)
            };
            Error::Environment(format!(
                "library {} is offline: its folder {} is missing or empty; nothing was changed \
                 (if the folder really is empty now, {remedy})",
                self.slug, self.root
            ))
        };
        if !self.folder.online() {
            return Err(offline());
        }
        let mut entries = Vec::new();
        for entry in self.folder.entries().map_err(|_| offline())? {
            match entry {
                Ok(entry) => entries.push(entry),
                Err(e) => self.report.failed.push(unreadable(e)),
            }
        }
        // An unreadable folder is not evidence that its files are gone, so
        // what the walk could not see is neither forgotten nor tagged.
        self.walk_incomplete = !self.report.failed.is_empty();
        if entries.is_empty() && self.had_files && !self.options.accept_empty {
            // An unmounted disk looks just like this.
            return Err(offline());
        }
        self.report.scanned = entries.len() as u64;
        self.entries = entries;
        self.phase = Phase::New;
        Ok(())
    }

    /// Record what [`ScanRun::read`] found and plan the next part, or take
    /// the next part of what follows: at most `batch_files` sidecars are
    /// written. Whether a step is left before [`ScanRun::finish`].
    pub fn step(&mut self, inst: &Instance) -> Result<bool> {
        inst.changeable()?;
        match self.phase {
            // `read` lists the folder first.
            Phase::Walk => Ok(true),
            Phase::New => {
                if !self.looked.is_empty() {
                    self.record_new(inst)?;
                }
                if self.next < self.entries.len() {
                    self.plan(inst)?;
                } else {
                    // Anything unread is a reason not to conclude that a file is gone.
                    self.report.missing_not_checked = !self.report.failed.is_empty();
                    self.phase = Phase::Moves;
                }
                Ok(true)
            }
            Phase::Moves => {
                self.move_some(inst)?;
                Ok(true)
            }
            Phase::Tags => {
                self.tag(inst)?;
                self.phase = Phase::Done;
                Ok(false)
            }
            Phase::Done => Ok(false),
        }
    }

    /// What to do with each file of the next part: nothing, look at what it
    /// is, or read it in full.
    fn plan(&mut self, inst: &Instance) -> Result<()> {
        let conn = inst.index().conn();
        let end = (self.next + self.batch).min(self.entries.len());
        let mut jobs = Vec::with_capacity(end - self.next);
        for entry in &self.entries[self.next..end] {
            let remembered = match entry.modified_ns {
                Some(modified_ns) if !self.options.full => index::seen(conn, &self.lib, &entry.locator)?
                    .filter(|s| s.size == entry.len && s.modified_ns == modified_ns)
                    .map(|s| s.content_hash),
                _ => None,
            };
            jobs.push(match remembered {
                Some(hash) if self.known.contains(&hash) || index::is_purged(conn, &self.lib, &hash)? => Job::Nothing(hash),
                Some(hash) => Job::Look(hash),
                None => Job::Read,
            });
        }
        self.jobs = jobs;
        Ok(())
    }

    /// New content becomes assets, one sidecar and one index transaction
    /// per file; what was read is remembered.
    fn record_new(&mut self, inst: &Instance) -> Result<()> {
        let conn = inst.index().conn();
        let id = &self.lib;
        let looked = std::mem::take(&mut self.looked);
        self.jobs.clear();
        let end = self.next + looked.len();
        let chunk = &self.entries[self.next..end];
        self.next = end;
        let report = &mut self.report;

        // In walk order, so that the same folder gives the same ids.
        let mut to_remember: Vec<(&ExternalEntry, ContentHash)> = Vec::new();
        for (entry, looked) in chunk.iter().zip(looked) {
            let shown = entry.locator.to_string();
            let (hash, read, what) = match looked {
                Looked::Failed(reason) => {
                    report.failed.push(Skipped { path: shown, reason });
                    continue;
                }
                Looked::Done { hash, read, what } => (hash, read, what),
            };
            report.hashed += u64::from(read);
            if let What::Skip(reason) = &what
                && entry.len == 0
            {
                report.skipped.push(Skipped {
                    path: shown,
                    reason: reason.clone(),
                });
                continue;
            }
            self.present.entry(hash.clone()).or_default().push(entry.locator.clone());
            let remember = read && entry.modified_ns.is_some();
            if self.known.contains(&hash) {
                report.duplicates += 1;
            } else if index::is_purged(conn, id, &hash)? {
                report.skipped.push(Skipped {
                    path: shown,
                    reason: "this content was purged".into(),
                });
            } else {
                match what {
                    What::Skip(reason) => report.skipped.push(Skipped { path: shown, reason }),
                    What::Known => {
                        // Cannot be: `Known` is only said of content in `known`.
                        report.failed.push(Skipped {
                            path: shown,
                            reason: "was not looked at".into(),
                        });
                        continue;
                    }
                    What::Media(kind, exif) => {
                        mark(inst, id, &mut self.marked)?;
                        let now = inst.env.clock.now();
                        let asset_id = AssetId::from_u128(inst.env.new_id());
                        let key = inst.meta().sidecar_key(id, &entry.locator, &asset_id)?;
                        let sidecar = Sidecar {
                            v: SIDECAR_VERSION,
                            asset_id,
                            imported_at: now,
                            extractor: EXTRACTOR_VERSION,
                            blobs: vec![BlobEntry {
                                role: role::PRIMARY.to_owned(),
                                content_hash: hash.clone(),
                                size: entry.len,
                                mime: kind.mime.to_owned(),
                                locator: entry.locator.clone(),
                                original_name: Some(entry.name.clone()),
                            }],
                            exif: *exif,
                            sources: vec![Source {
                                kind: "scan".into(),
                                at: now,
                            }],
                            extra: Default::default(),
                        };
                        // The commit point.
                        inst.meta().put_sidecar(id, &key, &sidecar.to_bytes())?;
                        failpoint::hit("scan.sidecar_one");
                        let file = SidecarFile::Asset(Box::new(sidecar));
                        let outcome = inst.index().tx(|conn| -> Result<PutOutcome> {
                            let outcome = index::put_sidecar(conn, id, &key, &file)?;
                            if remember && let Some(modified_ns) = entry.modified_ns {
                                let seen = Seen {
                                    size: entry.len,
                                    modified_ns,
                                    content_hash: hash.clone(),
                                };
                                index::put_seen(conn, id, &entry.locator, &seen)?;
                            }
                            Ok(outcome)
                        })?;
                        if outcome != PutOutcome::Stored {
                            return Err(Error::Damaged(format!(
                                "library {}: the index would not take the new sidecar {key} ({outcome:?}); run `fotela verify`",
                                self.slug
                            )));
                        }
                        self.known.insert(hash);
                        report.assets += 1;
                        report.bytes += entry.len;
                        continue;
                    }
                }
            }
            if remember {
                to_remember.push((entry, hash));
            }
        }
        if !to_remember.is_empty() {
            inst.index().tx(|conn| -> Result<()> {
                for (entry, hash) in &to_remember {
                    let seen = Seen {
                        size: entry.len,
                        modified_ns: entry.modified_ns.expect("only files with a time are remembered"),
                        content_hash: hash.clone(),
                    };
                    index::put_seen(conn, id, &entry.locator, &seen)?;
                }
                Ok(())
            })?;
        }
        Ok(())
    }

    /// Rewrite the sidecars of the next part of the files found at another
    /// place than recorded; planned at the first call, from what the index
    /// knows then.
    fn move_some(&mut self, inst: &Instance) -> Result<()> {
        let conn = inst.index().conn();
        let id = &self.lib;
        let moves = match &mut self.moves {
            Some(moves) => moves,
            None => {
                let mut planned: BTreeMap<SidecarKey, Vec<(String, ContentHash, Locator)>> = BTreeMap::new();
                for blob in index::library_blobs(conn, id)? {
                    if let Some(at) = self.present.get(&blob.content_hash)
                        && !at.contains(&blob.locator)
                    {
                        let to = at[0].clone();
                        planned
                            .entry(blob.sidecar_key)
                            .or_default()
                            .push((blob.asset_id, blob.content_hash, to));
                    }
                }
                if !planned.is_empty() {
                    self.names = self.entries.iter().map(|e| (e.locator.clone(), e.name.clone())).collect();
                }
                self.moves.insert(planned.into_iter().collect())
            }
        };
        if moves.is_empty() {
            self.phase = Phase::Tags;
            return Ok(());
        }
        let part: Vec<Move> = moves.drain(..moves.len().min(self.batch)).collect();
        for (key, changes) in &part {
            // Between two steps a server may merge or purge: an asset that is
            // no longer this sidecar's is not this scan's to move.
            let current = index::asset_files(conn, id, &changes[0].0)?;
            if current.is_none_or(|files| files.sidecar_key != *key) {
                continue;
            }
            let shown = format!("sidecar {key}");
            let parsed = read_sidecar(inst.meta(), id, key)?;
            let Some(Ok(SidecarFile::Asset(mut sidecar))) = parsed else {
                self.report.failed.push(Skipped {
                    path: shown,
                    reason: "is not the asset sidecar the index says it is; run `fotela verify`".into(),
                });
                continue;
            };
            let mut changed = 0u64;
            for (asset_id, hash, to) in changes {
                if sidecar.asset_id.as_str() != asset_id {
                    continue;
                }
                if let Some(entry) = sidecar.blobs.iter_mut().find(|b| b.content_hash == *hash) {
                    entry.locator = to.clone();
                    entry.original_name = self.names.get(to).cloned();
                    changed += 1;
                }
            }
            if changed == 0 {
                self.report.failed.push(Skipped {
                    path: shown,
                    reason: "does not list the file the index says it does; run `fotela verify`".into(),
                });
                continue;
            }
            mark(inst, id, &mut self.marked)?;
            inst.meta().put_sidecar(id, key, &sidecar.to_bytes())?;
            failpoint::hit("scan.sidecar_one");
            let file = SidecarFile::Asset(sidecar);
            inst.index().tx(|conn| index::put_sidecar(conn, id, key, &file))?;
            self.report.moved += changed;
        }
        Ok(())
    }

    /// Tag the assets with a file that is nowhere, and untag those whose
    /// files are all back: per asset, from what the index knows now.
    fn tag(&mut self, inst: &Instance) -> Result<()> {
        let conn = inst.index().conn();
        let id = &self.lib;
        let blobs = index::library_blobs(conn, id)?;
        let mut assets: BTreeSet<&str> = BTreeSet::new();
        let mut lost: BTreeSet<&str> = BTreeSet::new();
        for blob in &blobs {
            assets.insert(&blob.asset_id);
            if !self.present.contains_key(&blob.content_hash) {
                lost.insert(&blob.asset_id);
            }
        }
        let tagged: BTreeSet<String> = index::assets_carrying_tag(conn, id, ORIGINAL_MISSING)?.into_iter().collect();
        let to_tag: Vec<String> = if self.report.missing_not_checked {
            Vec::new()
        } else {
            lost.iter()
                .filter(|a| !tagged.contains(**a))
                .map(|a| (*a).to_owned())
                .collect()
        };
        let to_untag: Vec<String> = assets
            .iter()
            .filter(|a| tagged.contains(**a) && !lost.contains(**a))
            .map(|a| (*a).to_owned())
            .collect();
        self.report.missing = to_tag.len() as u64;
        self.report.found = to_untag.len() as u64;
        let mut items = Vec::new();
        for chunk in to_tag.chunks(TAG_BATCH) {
            items.push(Op::TagAdd {
                assets: chunk.to_vec(),
                tag: ORIGINAL_MISSING.to_owned(),
            });
        }
        for chunk in to_untag.chunks(TAG_BATCH) {
            items.push(Op::TagRemove {
                assets: chunk.to_vec(),
                tag: ORIGINAL_MISSING.to_owned(),
            });
        }
        if !items.is_empty() {
            let items = items
                .into_iter()
                .map(|op| GroupItem {
                    op,
                    op_id: None,
                    actor: ACTOR.to_owned(),
                })
                .collect();
            for result in inst.submit_group(&self.slug, items)? {
                result.map_err(|why| Error::Damaged(format!("library {}: the scan could not record a tag: {why}", self.slug)))?;
            }
        }
        Ok(())
    }

    /// End the scan. Once every step is taken, the files no longer in the
    /// folder are forgotten; whatever the phase, the marker this run put down
    /// goes, as what it wrote is in the index by then. The report.
    pub fn finish(self, inst: &Instance) -> Result<ScanReport> {
        if matches!(self.phase, Phase::Done) {
            if !self.walk_incomplete {
                let here: HashSet<String> = self.entries.iter().map(|e| e.locator.to_string()).collect();
                inst.index().tx(|conn| index::forget_seen_except(conn, &self.lib, &here))?;
            }
            failpoint::hit("scan.sidecars");
        }
        if self.marked {
            inst.meta().delete_doc(&DocScope::Library(self.lib.clone()), IMPORTING)?;
        }
        Ok(self.report)
    }
}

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

use crate::import::Skipped;
use crate::instance::IMPORTING;
use crate::{Error, GroupItem, Instance, Result, failpoint};
use fotela_index::{self as index, PutOutcome, Seen};
use fotela_media::{Kind, Sniff};
use fotela_protocol::sidecar::{SIDECAR_VERSION, role};
use fotela_protocol::{
    AssetId, BlobEntry, ContentHash, EXTRACTOR_VERSION, Exif, LibraryId, Locator, Op, Sidecar, SidecarFile, SidecarKey, Source,
};
use fotela_store::{BlobStore, DocScope, ExternalEntry, StoreError};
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

impl Instance {
    /// Bring the record of external library `slug` in line with its folder.
    /// Running it again when nothing changed changes nothing, and reads no
    /// file.
    pub fn scan(&self, slug: &str, options: ScanOptions) -> Result<ScanReport> {
        self.writable()?;
        let lib = self.library(slug)?.clone();
        let id = &lib.library_id;
        let Some(store) = self.external(id) else {
            return Err(Error::Rejected(format!(
                "library {slug} is not an external library; use `fotela import`"
            )));
        };
        let conn = self.index().conn();
        let mut report = ScanReport::default();

        // ---- the walk: decided before anything is written ------------------
        let offline = || {
            Error::Environment(format!(
                "library {slug} is offline: its folder is missing or empty; nothing was changed \
                 (if the folder really is empty now, run again with --accept-empty)"
            ))
        };
        if !store.online() {
            return Err(offline());
        }
        let mut entries: Vec<ExternalEntry> = Vec::new();
        for entry in store.entries().map_err(|_| offline())? {
            match entry {
                Ok(entry) => entries.push(entry),
                Err(e) => report.failed.push(unreadable(e)),
            }
        }
        // An unreadable folder is not evidence that its files are gone, so
        // what the walk could not see is neither forgotten nor tagged.
        let walk_incomplete = !report.failed.is_empty();
        let before = index::library_blobs(conn, id)?;
        if entries.is_empty() && !before.is_empty() && !options.accept_empty {
            // An unmounted disk looks just like this.
            return Err(offline());
        }
        report.scanned = entries.len() as u64;

        let mut known: HashSet<ContentHash> = before.into_iter().map(|b| b.content_hash).collect();
        // Content hash → where the walk found it, in walk order.
        let mut present: HashMap<ContentHash, Vec<Locator>> = HashMap::new();
        let names: HashMap<Locator, String> = entries.iter().map(|e| (e.locator.clone(), e.name.clone())).collect();
        let scope = DocScope::Library(id.clone());
        let mut marked = false;
        let mark = |marked: &mut bool| -> Result<()> {
            if !*marked {
                self.meta()
                    .put_doc(&scope, IMPORTING, self.env.clock.now().to_string().as_bytes())?;
                *marked = true;
            }
            Ok(())
        };

        // ---- new content ----------------------------------------------------
        let batch = self.env.tuning.batch_files.max(1);
        for chunk in entries.chunks(batch) {
            let mut jobs = Vec::with_capacity(chunk.len());
            for entry in chunk {
                let remembered = match entry.modified_ns {
                    Some(modified_ns) if !options.full => index::seen(conn, id, &entry.locator)?
                        .filter(|s| s.size == entry.len && s.modified_ns == modified_ns)
                        .map(|s| s.content_hash),
                    _ => None,
                };
                jobs.push(match remembered {
                    Some(hash) if known.contains(&hash) || index::is_purged(conn, id, &hash)? => Job::Nothing(hash),
                    Some(hash) => Job::Look(hash),
                    None => Job::Read,
                });
            }
            let looked = self.look_at_all(id, chunk, &jobs, &known);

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
                present.entry(hash.clone()).or_default().push(entry.locator.clone());
                let remember = read && entry.modified_ns.is_some();
                if known.contains(&hash) {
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
                            mark(&mut marked)?;
                            let now = self.env.clock.now();
                            let asset_id = AssetId::from_u128(self.env.new_id());
                            let key = self.meta().sidecar_key(&entry.locator, &asset_id);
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
                            self.meta().put_sidecar(id, &key, &sidecar.to_bytes())?;
                            failpoint::hit("scan.sidecar_one");
                            let file = SidecarFile::Asset(Box::new(sidecar));
                            let outcome = self.index().tx(|conn| -> Result<PutOutcome> {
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
                                    "library {slug}: the index would not take the new sidecar {key} ({outcome:?}); run `fotela verify`"
                                )));
                            }
                            known.insert(hash);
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
                self.index().tx(|conn| -> Result<()> {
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
        }

        // ---- what the library knows: still there, moved, or gone ------------
        // Anything unread is a reason not to conclude that a file is gone.
        report.missing_not_checked = !report.failed.is_empty();
        let blobs = index::library_blobs(conn, id)?;
        let mut moves: BTreeMap<SidecarKey, Vec<(String, ContentHash, Locator)>> = BTreeMap::new();
        let mut assets: BTreeSet<&str> = BTreeSet::new();
        let mut lost: BTreeSet<&str> = BTreeSet::new();
        for blob in &blobs {
            assets.insert(&blob.asset_id);
            match present.get(&blob.content_hash) {
                Some(at) if at.contains(&blob.locator) => {}
                Some(at) => moves.entry(blob.sidecar_key.clone()).or_default().push((
                    blob.asset_id.clone(),
                    blob.content_hash.clone(),
                    at[0].clone(),
                )),
                None => {
                    lost.insert(&blob.asset_id);
                }
            }
        }
        for (key, changes) in &moves {
            let shown = format!("sidecar {key}");
            let parsed = self.meta().get_sidecar(id, key)?.map(|b| SidecarFile::parse(&b));
            let Some(Ok(SidecarFile::Asset(mut sidecar))) = parsed else {
                report.failed.push(Skipped {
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
                    entry.original_name = names.get(to).cloned();
                    changed += 1;
                }
            }
            if changed == 0 {
                report.failed.push(Skipped {
                    path: shown,
                    reason: "does not list the file the index says it does; run `fotela verify`".into(),
                });
                continue;
            }
            mark(&mut marked)?;
            self.meta().put_sidecar(id, key, &sidecar.to_bytes())?;
            failpoint::hit("scan.sidecar_one");
            let file = SidecarFile::Asset(sidecar);
            self.index().tx(|conn| index::put_sidecar(conn, id, key, &file))?;
            report.moved += changed;
        }

        // ---- the tag, per asset ---------------------------------------------
        let tagged: BTreeSet<String> = index::assets_carrying_tag(conn, id, ORIGINAL_MISSING)?.into_iter().collect();
        let to_tag: Vec<String> = if report.missing_not_checked {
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
        report.missing = to_tag.len() as u64;
        report.found = to_untag.len() as u64;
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
            for result in self.submit_group(slug, items)? {
                result.map_err(|why| Error::Damaged(format!("library {slug}: the scan could not record a tag: {why}")))?;
            }
        }

        // ---- done -------------------------------------------------------------
        if !walk_incomplete {
            let here: HashSet<String> = entries.iter().map(|e| e.locator.to_string()).collect();
            self.index().tx(|conn| index::forget_seen_except(conn, id, &here))?;
        }
        failpoint::hit("scan.sidecars");
        if marked {
            self.meta().delete_doc(&scope, IMPORTING)?;
        }
        Ok(report)
    }

    /// Look at the files of one batch on worker threads. The results are in
    /// the order of `entries`.
    fn look_at_all(&self, lib: &LibraryId, entries: &[ExternalEntry], jobs: &[Job], known: &HashSet<ContentHash>) -> Vec<Looked> {
        let slots: Vec<Mutex<Option<Looked>>> = entries.iter().map(|_| Mutex::new(None)).collect();
        let next = AtomicUsize::new(0);
        let workers = self.env.tuning.workers.clamp(1, entries.len().max(1));
        // `Instance` holds a database connection and is not `Sync`; the
        // workers only need the store, which is.
        let blobs = self.blobs();
        std::thread::scope(|scope| {
            for _ in 0..workers {
                scope.spawn(|| {
                    loop {
                        let i = next.fetch_add(1, Ordering::Relaxed);
                        let Some(entry) = entries.get(i) else { break };
                        *slots[i].lock().unwrap() = Some(look(blobs, lib, entry, &jobs[i], known));
                    }
                });
            }
        });
        slots
            .into_iter()
            .map(|s| s.into_inner().unwrap().expect("every slot is filled"))
            .collect()
    }
}

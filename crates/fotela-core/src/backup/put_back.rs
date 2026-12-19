//! Putting back originals and sidecars that fotela's own libraries have lost,
//! out of the backups (OpenSpec `backup-details-and-restore`, D11 to D15).
//!
//! First a look, which changes nothing: [`Instance::put_back_rows`] reads the
//! index on the writer thread, and [`Rows::look`] then compares the files with
//! it and asks the backups, beside the writer, which of them have what is
//! missing. Then [`Look::put_back`] brings the files out in small batches,
//! beside the writer too, and hands each batch to one writer job, which checks
//! once more that the file is still wanted and still wrong.
//!
//! Only bytes with the hash the index has from the sidecar are put back. A
//! damaged original is backed up as it is, so the newest backup may hold the
//! damage: a file that comes out wrong is looked for in the next older one.
//! Nothing purged comes back (the index no longer names it), no sidecar that
//! is there is replaced, and an external library is never looked at.

use super::{Listed, Target, tool_error};
use crate::{Error, Instance, Result, Writer};
use fotela_index as index;
use fotela_protocol::{ContentHash, LibraryId, Locator, SidecarFile, SidecarKey};
use fotela_store::Staged;
use fotela_store::backup::{Candidate, PutBackSource, Repo, Scratch, ToolError};
use serde::Serialize;
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

/// At most this many files, or about this many bytes, come out at a time.
const BATCH_FILES: usize = 64;
const BATCH_BYTES: u64 = 256 << 20;

struct Library {
    id: LibraryId,
    slug: String,
    blobs: Vec<index::LibraryBlob>,
    aliases: Vec<(String, SidecarKey)>,
}

/// What the index says there should be, with a reader of what there is.
pub struct Rows {
    libraries: Vec<Library>,
    source: PutBackSource,
    scratch: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum What {
    Original { locator: Locator, hash: ContentHash },
    Sidecar { key: SidecarKey, asset_id: String },
}

#[derive(Clone)]
struct Wanted {
    library: LibraryId,
    slug: String,
    what: What,
    size: Option<u64>,
    at: Candidate,
    wrong: &'static str,
    /// The newest backup that may have it, by its place in the list.
    first: Option<usize>,
}

impl Wanted {
    fn shown(&self) -> String {
        match &self.what {
            What::Original { locator, .. } => locator.to_string(),
            What::Sidecar { key, .. } => key.to_string(),
        }
    }
}

/// A file a look found missing or damaged.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Lost {
    /// The library's slug.
    pub library: String,
    pub file: String,
    /// `missing` or `damaged`.
    pub wrong: &'static str,
    /// When the backup was made that seems to have it; absent when none does.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub backup: Option<String>,
}

/// What a look found; [`Look::put_back`] acts on it.
pub struct Look {
    wanted: Vec<Wanted>,
    backups: Vec<Listed>,
    source: PutBackSource,
    scratch: PathBuf,
}

/// How a putting-back ended.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct PutBack {
    pub done: u64,
    /// What is still missing or damaged, each with why.
    pub left: Vec<Left>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Left {
    pub library: String,
    pub file: String,
    pub why: String,
}

const IN_NO_BACKUP: &str = "in no backup";

fn rejected(e: impl std::fmt::Display) -> Error {
    Error::Rejected(e.to_string())
}

fn stopped() -> Error {
    Error::Environment("stopped".into())
}

impl Instance {
    /// What the index says each of fotela's own libraries has. Quick; every
    /// failure is `Error::Rejected`.
    pub fn put_back_rows(&self) -> Result<Rows> {
        self.writable().map_err(rejected)?;
        let conn = self.index().conn();
        let mut libraries = Vec::new();
        for lib in self.libraries().iter().filter(|l| l.external_root.is_none()) {
            libraries.push(Library {
                id: lib.library_id.clone(),
                slug: lib.slug.to_string(),
                blobs: index::library_blobs(conn, &lib.library_id).map_err(rejected)?,
                aliases: index::library_aliases(conn, &lib.library_id).map_err(rejected)?,
            });
        }
        Ok(Rows {
            libraries,
            source: self.stores().put_back_source().map_err(rejected)?,
            scratch: self.cache_dir.join("db"),
        })
    }

    /// One file put back at its place, on the writer thread. `Ok(false)`: it is
    /// not wanted any more, or is not wrong any more.
    fn put_one(&self, wanted: &Wanted, found: Found) -> Result<bool> {
        let (lib, conn) = (&wanted.library, self.index().conn());
        match (&wanted.what, found) {
            (What::Original { locator, hash }, Found::Original(staged)) => {
                let listed = index::find_blob(conn, lib, hash)?.is_some_and(|row| &row.locator == locator);
                if !listed || index::is_purged(conn, lib, hash)? {
                    return Ok(false);
                }
                // Missing, of another size, or known from a full look to have other bytes.
                self.blobs().restore(lib, staged, locator)?;
                self.blobs().sync_dirs(lib)?;
                Ok(true)
            }
            (What::Sidecar { key, asset_id }, Found::Sidecar(bytes)) => {
                if self.meta().get_sidecar(lib, key)?.is_some() {
                    return Ok(false);
                }
                let file = SidecarFile::parse(&bytes).map_err(rejected)?;
                let known = match &file {
                    SidecarFile::Asset(_) => {
                        index::asset_files(conn, lib, asset_id)?.is_some_and(|a| &a.asset_id == asset_id && &a.sidecar_key == key)
                    }
                    SidecarFile::Stub(_) => index::library_aliases(conn, lib)?
                        .iter()
                        .any(|(id, k)| id == asset_id && k == key),
                };
                if !known {
                    return Ok(false);
                }
                self.meta().put_sidecar(lib, key, &bytes)?;
                self.index().tx(|conn| index::put_sidecar(conn, lib, key, &file))?;
                Ok(true)
            }
            _ => unreachable!("a file comes out as what it was wanted as"),
        }
    }
}

enum Found {
    Original(Staged),
    Sidecar(Vec<u8>),
}

impl Rows {
    /// Compare the files with the index, then ask the backups for what is
    /// missing or damaged. With `full` every original is read. Changes nothing.
    /// `progress` is told files: looked at, of how many.
    pub fn look(self, target: &Target, full: bool, progress: &(dyn Fn(u64, u64) + Sync), stop: &AtomicBool) -> Result<Look> {
        let total = self.libraries.iter().map(|l| l.blobs.len() as u64).sum();
        let mut done = 0;
        let mut wanted = Vec::new();
        for lib in &self.libraries {
            let mut sidecars: BTreeMap<&str, &SidecarKey> = lib.aliases.iter().map(|(id, key)| (id.as_str(), key)).collect();
            for blob in &lib.blobs {
                if stop.load(Ordering::SeqCst) {
                    return Err(stopped());
                }
                sidecars.insert(&blob.asset_id, &blob.sidecar_key);
                let wrong = match self.source.stat(&lib.id, &blob.locator)? {
                    None => Some("missing"),
                    Some(stat) if stat.len != blob.size => Some("damaged"),
                    Some(_) if full => match self.source.hash(&lib.id, &blob.locator, stop) {
                        Ok(None) => return Err(stopped()),
                        Ok(Some(hash)) if hash == blob.content_hash => None,
                        // Read or not, these are not its bytes.
                        Ok(Some(_)) | Err(_) => Some("damaged"),
                    },
                    Some(_) => None,
                };
                if let Some(wrong) = wrong {
                    wanted.push(Wanted {
                        library: lib.id.clone(),
                        slug: lib.slug.clone(),
                        at: self.source.original(&lib.id, &blob.locator)?,
                        what: What::Original {
                            locator: blob.locator.clone(),
                            hash: blob.content_hash.clone(),
                        },
                        size: Some(blob.size),
                        wrong,
                        first: None,
                    });
                }
                done += 1;
                progress(done, total);
            }
            for (asset_id, key) in sidecars {
                if !self.source.has_sidecar(&lib.id, key)? {
                    wanted.push(Wanted {
                        library: lib.id.clone(),
                        slug: lib.slug.clone(),
                        at: self.source.sidecar(&lib.id, key)?,
                        what: What::Sidecar {
                            key: key.clone(),
                            asset_id: asset_id.to_owned(),
                        },
                        size: None,
                        wrong: "missing",
                        first: None,
                    });
                }
            }
        }
        let mut backups = Vec::new();
        if !wanted.is_empty() {
            let repo = target.look_only()?;
            backups = target.backups()?;
            for (n, backup) in backups.iter().enumerate() {
                let Some(snapshot) = files_of(backup) else { continue };
                let open: Vec<&Candidate> = wanted.iter().filter(|w| w.first.is_none()).map(|w| &w.at).collect();
                if open.is_empty() {
                    break;
                }
                let held: HashMap<Candidate, u64> = self
                    .source
                    .held(&repo, snapshot, &open, stop)
                    .map_err(|e| tool_error(&target.doc.dir, e))?;
                for w in wanted.iter_mut().filter(|w| w.first.is_none()) {
                    if held.get(&w.at).is_some_and(|size| w.size.is_none_or(|s| s == *size)) {
                        w.first = Some(n);
                    }
                }
            }
        }
        Ok(Look {
            wanted,
            backups,
            source: self.source,
            scratch: self.scratch,
        })
    }
}

fn files_of(backup: &Listed) -> Option<&str> {
    backup.parts.iter().find(|p| p.part == "files").map(|p| p.snapshot.as_str())
}

/// Files that come out together.
fn batches(wanted: Vec<Wanted>) -> Vec<Vec<Wanted>> {
    let mut out: Vec<Vec<Wanted>> = Vec::new();
    let mut bytes = 0;
    for w in wanted {
        let size = w.size.unwrap_or(0);
        match out.last_mut() {
            Some(batch) if batch.len() < BATCH_FILES && bytes + size <= BATCH_BYTES => {
                bytes += size;
                batch.push(w);
            }
            _ => {
                bytes = size;
                out.push(vec![w]);
            }
        }
    }
    out
}

impl Look {
    /// What is missing or damaged, library by library.
    pub fn lost(&self) -> Vec<Lost> {
        (self.wanted.iter())
            .map(|w| Lost {
                library: w.slug.clone(),
                file: w.shown(),
                wrong: w.wrong,
                backup: w.first.map(|n| self.backups[n].time.clone()),
            })
            .collect()
    }

    /// How many files a backup seems to have.
    pub fn held(&self) -> usize {
        self.wanted.iter().filter(|w| w.first.is_some()).count()
    }

    /// Put back what the look found in a backup. Blocks; not on the writer
    /// thread. `Err`: the whole of it ended early, and what was put back until
    /// then stays. `progress` is told files: dealt with, of how many.
    pub fn put_back(
        self,
        target: &Target,
        writer: &Writer,
        progress: &(dyn Fn(u64, u64) + Sync),
        stop: &AtomicBool,
    ) -> Result<PutBack> {
        let dir = target.doc.dir.clone();
        let mut report = PutBack::default();
        let left = |w: &Wanted, why: &str| Left {
            library: w.slug.clone(),
            file: w.shown(),
            why: why.to_owned(),
        };
        let (held, none): (Vec<Wanted>, Vec<Wanted>) = self.wanted.into_iter().partition(|w| w.first.is_some());
        report.left.extend(none.iter().map(|w| left(w, IN_NO_BACKUP)));
        if held.is_empty() {
            return Ok(report);
        }
        let total = held.len() as u64;
        let repo = target.look_only()?;
        let scratch = Scratch::new(&self.scratch)?;
        // Originals first: a sidecar never names a file that is not there yet.
        let (sidecars, originals): (Vec<Wanted>, Vec<Wanted>) =
            held.into_iter().partition(|w| matches!(w.what, What::Sidecar { .. }));
        for mut open in [originals, sidecars] {
            for (n, backup) in self.backups.iter().enumerate() {
                let Some(snapshot) = files_of(backup) else { continue };
                let (now, later): (Vec<Wanted>, Vec<Wanted>) = open.into_iter().partition(|w| w.first.is_some_and(|f| f <= n));
                open = later;
                for batch in batches(now) {
                    if stop.load(Ordering::SeqCst) {
                        return Err(stopped());
                    }
                    let came = fetch(&self.source, &repo, snapshot, batch, &scratch, stop).map_err(|e| tool_error(&dir, e))?;
                    let mut right = Vec::new();
                    for (w, found) in came {
                        match found {
                            Some(found) => right.push((w, found)),
                            // Not there, or not the right bytes: an older one may have it.
                            None => open.push(w),
                        }
                    }
                    for (w, put) in put(writer, right)? {
                        match put {
                            Ok(true) => report.done += 1,
                            Ok(false) => {}
                            Err(why) => report.left.push(left(&w, &why)),
                        }
                    }
                    progress(report.done + report.left.len() as u64 - none.len() as u64, total);
                }
                if open.is_empty() {
                    break;
                }
            }
            report.left.extend(open.iter().map(|w| left(w, IN_NO_BACKUP)));
        }
        Ok(report)
    }
}

type Came = Vec<(Wanted, Option<Found>)>;

/// Bring a batch out, and keep what came out right.
fn fetch(
    source: &PutBackSource,
    repo: &Repo,
    snapshot: &str,
    batch: Vec<Wanted>,
    scratch: &Scratch,
    stop: &AtomicBool,
) -> std::result::Result<Came, ToolError> {
    let names: Vec<&Candidate> = batch.iter().map(|w| &w.at).collect();
    if let Err(e) = source.fetch(repo, snapshot, &names, scratch, stop) {
        // One file it cannot read is that file's trouble; a folder that is gone is everyone's.
        if !matches!(e, ToolError::Failed { .. }) || repo.id().is_err() {
            return Err(e);
        }
    }
    let trouble = |e: fotela_store::StoreError| ToolError::Failed {
        what: "restore",
        message: e.to_string(),
    };
    batch
        .into_iter()
        .map(|w| {
            let found = match &w.what {
                What::Original { hash, .. } => source
                    .staged(&w.library, &w.at, scratch)
                    .map_err(trouble)?
                    .filter(|staged| staged.content_hash() == hash)
                    .map(Found::Original),
                What::Sidecar { asset_id, .. } => source
                    .read(&w.at, scratch)
                    .map_err(trouble)?
                    .filter(|bytes| SidecarFile::parse(bytes).is_ok_and(|f| f.asset_id().as_str() == asset_id))
                    .map(Found::Sidecar),
            };
            Ok((w, found))
        })
        .collect()
}

type Outcome = std::result::Result<bool, String>;

/// One writer job for a batch. Whatever goes wrong with a file is that
/// file's; nothing here stops the writer.
fn put(writer: &Writer, batch: Vec<(Wanted, Found)>) -> Result<Vec<(Wanted, Outcome)>> {
    if batch.is_empty() {
        return Ok(Vec::new());
    }
    writer.run(move |inst| {
        Ok(batch
            .into_iter()
            .map(|(w, found)| {
                let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| inst.put_one(&w, found)))
                    .unwrap_or_else(|_| Err(Error::Rejected("it could not be put back".into())))
                    .map_err(|e| e.to_string());
                (w, done)
            })
            .collect())
    })
}

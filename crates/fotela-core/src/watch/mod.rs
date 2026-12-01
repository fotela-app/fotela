//! The watched folder (design doc §26): a folder some sync tool fills, whose
//! files are imported without anyone asking.
//!
//! * [`config`]: which folders are watched, for which library (`watch.json`).
//! * [`settle`]: listing a folder and deciding which files have stopped
//!   changing. No access to the library.
//! * [`apply`]: importing a batch of ready files through the import pipeline
//!   and remembering what became of each.
//! * `remove`: taking a file out of a folder that has the delete switch, once
//!   it is proven to be in the library. The only code that deletes outside
//!   the data directory.
//! * [`run`]: the thread that keeps looking, and the one-shot scan.
//!
//! What the watcher has dealt with is remembered in the index (`watch_seen`),
//! a cache: after a rebuild every file is read once more and found to be in
//! the library already.

pub mod apply;
pub mod config;
#[doc(hidden)]
pub mod remove;
pub mod run;
pub mod settle;

use crate::{Instance, Result, Skipped};
use fotela_index as index;
use fotela_index::WatchSeen;
use fotela_protocol::{LibraryId, Timestamp};
use serde::{Deserialize, Serialize};
use std::path::Path;

/// The outcomes a `watch_seen` row can record.
pub const IMPORTED: &str = "imported";
pub const DUPLICATE: &str = "duplicate";
pub const SKIPPED: &str = "skipped";
pub const FAILED: &str = "failed";

/// One watched folder, as `watch.json` records it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WatchFolder {
    /// The folder: absolute, canonical, valid UTF-8.
    pub dir: String,
    /// The library its files are imported into.
    pub library_id: LibraryId,
    /// Remove each file once it is safely in the library.
    #[serde(default)]
    pub delete_after_import: bool,
}

/// One file of a watched folder as a listing saw it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// Relative to the watched folder, components joined by `/`.
    pub path: String,
    pub size: u64,
    /// Nanoseconds since the Unix epoch.
    pub modified_ns: i64,
}

/// How one watched folder is doing.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct FolderStatus {
    pub dir: String,
    /// The slug of its library; empty when the library no longer exists.
    pub library: String,
    pub delete_after_import: bool,
    /// Whether the folder could be listed at the last look.
    pub reachable: bool,
    /// Anything that keeps the folder from being imported, in words.
    pub problem: Option<String>,
    /// Files still in the folder that were imported from it ...
    pub imported: u64,
    /// ... and that the library already had.
    pub duplicates: u64,
    pub skipped: Vec<Skipped>,
    pub failed: Vec<Skipped>,
    /// Files seen but not yet settled. Known only to a running watcher.
    pub waiting: u64,
    /// Whether file-system notifications work for this folder. Known only
    /// to a running watcher.
    pub notifications: Option<bool>,
    /// When the folder was last listed. Known only to a running watcher.
    pub last_scan: Option<Timestamp>,
}

impl Instance {
    /// Everything remembered of the watched folder `dir`, ordered by path.
    /// Empty when this (read-only) instance has no usable index.
    pub fn watch_seen(&self, dir: &str) -> Result<Vec<(String, WatchSeen)>> {
        match &self.index {
            Some(ix) => Ok(index::watch_seen_all(ix.conn(), dir)?),
            None => Ok(Vec::new()),
        }
    }

    /// Whether the watched folder `dir` was gone through completely since the
    /// index was built: a file that appears after that is newly seen.
    pub fn watch_baseline(&self, dir: &str) -> Result<bool> {
        match &self.index {
            Some(ix) => Ok(index::watch_baseline(ix.conn(), dir)?),
            None => Ok(false),
        }
    }

    /// Remember that the watched folder `dir` was gone through completely.
    pub(crate) fn watch_set_baseline(&self, dir: &str) -> Result<()> {
        self.writable()?;
        self.index()
            .tx(|conn| -> Result<()> { Ok(index::put_watch_baseline(conn, dir)?) })
    }

    /// Remember what became of files of `dir`, in one index transaction.
    pub fn watch_remember(&self, dir: &str, rows: &[(String, WatchSeen)]) -> Result<()> {
        self.writable()?;
        self.index().tx(|conn| -> Result<()> {
            for (path, seen) in rows {
                index::put_watch_seen(conn, dir, path, seen)?;
            }
            Ok(())
        })
    }

    /// Forget files of `dir` that are no longer there.
    pub fn watch_forget(&self, dir: &str, paths: &[String]) -> Result<()> {
        self.writable()?;
        self.index().tx(|conn| -> Result<()> {
            for path in paths {
                index::forget_watch_seen(conn, dir, path)?;
            }
            Ok(())
        })
    }

    /// How every watched folder is doing, going by `watch.json`, what the
    /// index remembers and whether the folder is there right now. One entry
    /// per folder, in the order of [`Instance::watch_folders`].
    pub fn watch_status(&self) -> Result<Vec<FolderStatus>> {
        let mut out = Vec::new();
        for folder in self.watch_folders()? {
            let library = self
                .libraries()
                .iter()
                .find(|l| l.library_id == folder.library_id)
                .map(|l| l.slug.to_string());
            let mut status = FolderStatus {
                reachable: Path::new(&folder.dir).is_dir(),
                problem: library
                    .is_none()
                    .then(|| format!("the library of the watched folder {} no longer exists", folder.dir)),
                library: library.unwrap_or_default(),
                delete_after_import: folder.delete_after_import,
                ..FolderStatus::default()
            };
            for (path, seen) in self.watch_seen(&folder.dir)? {
                let listed = |reason: Option<String>| Skipped {
                    path: path.clone(),
                    reason: reason.unwrap_or_default(),
                };
                match seen.outcome.as_str() {
                    IMPORTED => status.imported += 1,
                    DUPLICATE => status.duplicates += 1,
                    SKIPPED => status.skipped.push(listed(seen.reason)),
                    _ => status.failed.push(listed(seen.reason)),
                }
            }
            status.dir = folder.dir;
            out.push(status);
        }
        Ok(out)
    }

    /// The watcher's numbers: settle period and longest time between full
    /// scans in milliseconds, and how many files go to the writer at a time.
    pub fn watch_tuning(&self) -> (u64, u64, usize) {
        let t = &self.env.tuning;
        (t.watch_settle_ms, t.watch_scan_every_ms, t.watch_batch_files.max(1))
    }
}

/// Size and modification time (nanoseconds since the Unix epoch, negative
/// before it) of the file at `path`, without following a symbolic link.
pub(crate) fn stat(path: &Path) -> std::io::Result<(u64, i64)> {
    let meta = std::fs::symlink_metadata(path)?;
    Ok((meta.len(), modified_ns(&meta)?))
}

/// The modification time in `meta` as nanoseconds since the Unix epoch.
pub(crate) fn modified_ns(meta: &std::fs::Metadata) -> std::io::Result<i64> {
    let ns = match meta.modified()?.duration_since(std::time::UNIX_EPOCH) {
        Ok(after) => i64::try_from(after.as_nanos()).unwrap_or(i64::MAX),
        Err(before) => i64::try_from(before.duration().as_nanos()).map(|n| -n).unwrap_or(i64::MIN),
    };
    Ok(ns)
}

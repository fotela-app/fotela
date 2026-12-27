//! Importing a batch of ready files and remembering what became of each. Brief 05.

use crate::import::FileOutcome;
use crate::watch::remove::{IN_TRASH, ReadBack, Removal, read_back, remove_one, remove_sources, source_path};
use crate::watch::{DUPLICATE, Entry, FAILED, IMPORTED, SKIPPED, WatchFolder, stat};
use crate::{Error, Instance, Result};
use fotela_index::{self as index, WatchSeen};
use fotela_protocol::{ContentHash, LibraryId, Locator};
use fotela_store::Stores;
use std::path::{Path, PathBuf};

/// What one batch did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BatchReport {
    /// Rows written to `watch_seen` for this batch: (path, row). The caller adds them to what it holds in memory.
    pub recorded: Vec<(String, WatchSeen)>,
    /// Paths removed from the folder (delete-after-import).
    pub removed: Vec<String>,
    /// Paths left for a later look because the file changed or vanished since it was listed.
    pub deferred: Vec<String>,
    pub imported: u64,
    pub duplicates: u64,
    pub skipped: u64,
    pub failed: u64,
    /// Files whose original is in a storage, to be read back beside the writer
    /// ([`Unproven::read_back`]) before they are removed. In none of the above.
    pub unproven: Vec<Unproven>,
}

impl BatchReport {
    pub(crate) fn add(&mut self, more: BatchReport) {
        self.recorded.extend(more.recorded);
        self.removed.extend(more.removed);
        self.deferred.extend(more.deferred);
        self.unproven.extend(more.unproven);
        self.imported += more.imported;
        self.duplicates += more.duplicates;
        self.skipped += more.skipped;
        self.failed += more.failed;
    }
}

/// A file that is in the library, and is removed from its folder once the original was read back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unproven {
    entry: Entry,
    hash: ContentHash,
    locator: Locator,
    imported: bool,
}

impl Unproven {
    pub fn read_back(&self, stores: &Stores, lib: &LibraryId) -> ReadBack {
        read_back(stores, lib, &self.locator, &self.hash)
    }
}

impl Instance {
    /// Every step in this thread: [`Instance::watch_import_as`], the reading back, and
    /// [`Instance::watch_proven`].
    pub fn watch_import(&self, folder: &WatchFolder, units: &[Vec<Entry>]) -> Result<BatchReport> {
        let report = self.watch_import_as(folder, units, false)?;
        self.watch_prove(folder, report)
    }

    /// What is left to do after [`Instance::watch_import_as`], in this thread.
    pub fn watch_prove(&self, folder: &WatchFolder, mut report: BatchReport) -> Result<BatchReport> {
        let unproven = std::mem::take(&mut report.unproven);
        if !unproven.is_empty() {
            let read = |file: Unproven| {
                let read = file.read_back(self.stores(), &folder.library_id);
                (file, read)
            };
            report.add(self.watch_proven(folder, unproven.into_iter().map(read).collect())?);
        }
        Ok(report)
    }

    /// Import `units` (each inner Vec is one unit, as `watch::settle::look` returned it) from `folder`.
    ///
    /// Nothing about the watched folder is an `Err`: a file that vanished or
    /// changed defers its whole unit, a file that cannot be read is a `failed` row.
    ///
    /// What is in the trash stays there; with `restore`, for files that are
    /// newly seen, an asset in the trash with a file's content is restored.
    ///
    /// Originals in a storage are not read back here: see [`BatchReport::unproven`].
    pub fn watch_import_as(&self, folder: &WatchFolder, units: &[Vec<Entry>], restore: bool) -> Result<BatchReport> {
        self.changeable()?;
        if !self.libraries().iter().any(|l| l.library_id == folder.library_id) {
            return Err(Error::Rejected(format!(
                "the library of the watched folder {} no longer exists",
                folder.dir
            )));
        }
        let dir = Path::new(&folder.dir);
        let mut report = BatchReport::default();

        // Units whose files are all still as they were listed.
        let mut ready: Vec<&Vec<Entry>> = Vec::new();
        for unit in units {
            let as_listed = unit.iter().all(|entry| {
                stat(&source_path(dir, &entry.path)).is_ok_and(|(size, ns)| size == entry.size && ns == entry.modified_ns)
            });
            if as_listed {
                ready.push(unit);
            } else {
                report.deferred.extend(unit.iter().map(|e| e.path.clone()));
            }
        }
        if ready.is_empty() {
            return Ok(report);
        }

        let paths: Vec<Vec<PathBuf>> = ready
            .iter()
            .map(|unit| unit.iter().map(|e| source_path(dir, &e.path)).collect())
            .collect();
        let results = self.import_chosen(&folder.library_id, paths, restore.then_some("watch"))?;
        let entries = ready.iter().flat_map(|unit| unit.iter());

        let mut rows: Vec<(String, WatchSeen)> = Vec::new();
        let mut to_remove: Vec<(Entry, ContentHash)> = Vec::new();
        let mut was_imported: Vec<bool> = Vec::new();
        for (entry, file) in entries.zip(results) {
            let row = |outcome: &str, reason: Option<String>, content_hash: Option<ContentHash>| WatchSeen {
                size: entry.size,
                modified_ns: entry.modified_ns,
                outcome: outcome.to_owned(),
                reason,
                content_hash,
            };
            let (outcome, hash) = match file.outcome {
                FileOutcome::Imported => {
                    report.imported += 1;
                    (IMPORTED, file.content_hash)
                }
                FileOutcome::Duplicate => {
                    report.duplicates += 1;
                    (DUPLICATE, file.content_hash)
                }
                FileOutcome::Skipped(reason) => {
                    report.skipped += 1;
                    rows.push((entry.path.clone(), row(SKIPPED, Some(reason), None)));
                    continue;
                }
                FileOutcome::Failed(reason) => {
                    report.failed += 1;
                    rows.push((entry.path.clone(), row(FAILED, Some(reason), None)));
                    continue;
                }
            };
            match (folder.delete_after_import, hash) {
                // The library holds it only until the trash is emptied: this
                // may be the last copy then.
                (true, Some(hash)) if index::trashed_with(self.index().conn(), &folder.library_id, &hash)?.is_some() => {
                    report.duplicates -= u64::from(outcome == DUPLICATE);
                    report.imported -= u64::from(outcome == IMPORTED);
                    report.skipped += 1;
                    rows.push((entry.path.clone(), row(SKIPPED, Some(IN_TRASH.into()), Some(hash))));
                }
                (true, Some(hash)) => {
                    to_remove.push((entry.clone(), hash));
                    was_imported.push(outcome == IMPORTED);
                }
                (_, hash) => rows.push((entry.path.clone(), row(outcome, None, hash))),
            }
        }

        if !to_remove.is_empty() {
            let removals = remove_sources(self, &folder.library_id, dir, &to_remove)?;
            for (((entry, hash), imported), removal) in to_remove.into_iter().zip(was_imported).zip(removals) {
                self.settle(folder, (entry, hash, imported), removal, &mut report, &mut rows)?;
            }
        }

        self.watch_remember(&folder.dir, &rows)?;
        report.recorded = rows;
        Ok(report)
    }

    /// Removes the files of [`BatchReport::unproven`] whose originals were read back. One whose
    /// storage did not answer is unproven still.
    pub fn watch_proven(&self, folder: &WatchFolder, read: Vec<(Unproven, ReadBack)>) -> Result<BatchReport> {
        self.changeable()?;
        let (lib, dir) = (&folder.library_id, Path::new(&folder.dir));
        let mut report = BatchReport::default();
        let mut rows = Vec::new();
        for (file, read) in read {
            match file.imported {
                true => report.imported += 1,
                false => report.duplicates += 1,
            }
            let removal = remove_one(self, lib, dir, &file.entry, &file.hash, Some((&file.locator, read)))?;
            self.settle(
                folder,
                (file.entry, file.hash, file.imported),
                removal,
                &mut report,
                &mut rows,
            )?;
        }
        self.watch_remember(&folder.dir, &rows)?;
        report.recorded = rows;
        Ok(report)
    }

    /// Puts into `report` what became of a file that was counted as imported or as a duplicate.
    fn settle(
        &self,
        folder: &WatchFolder,
        (entry, hash, imported): (Entry, ContentHash, bool),
        removal: Removal,
        report: &mut BatchReport,
        rows: &mut Vec<(String, WatchSeen)>,
    ) -> Result<()> {
        let why = match removal {
            Removal::Removed => {
                report.removed.push(entry.path);
                return Ok(());
            }
            Removal::NotReadBack => {
                uncount(report, imported);
                match index::find_blob(self.index().conn(), &folder.library_id, &hash)? {
                    Some(row) => report.unproven.push(Unproven {
                        entry,
                        hash,
                        locator: row.locator,
                        imported,
                    }),
                    None => report.deferred.push(entry.path),
                }
                return Ok(());
            }
            Removal::Changed => {
                let looks_the_same = stat(&source_path(Path::new(&folder.dir), &entry.path))
                    .is_ok_and(|(size, ns)| size == entry.size && ns == entry.modified_ns);
                if !looks_the_same {
                    // Neither imported nor a duplicate until it has been looked at again.
                    uncount(report, imported);
                    report.deferred.push(entry.path);
                    return Ok(());
                }
                // Not the file that was imported, yet the same size and time: left for later it
                // would be read again at every look, for nothing.
                "the file is not the one that was imported; it stays".into()
            }
            Removal::Kept(reason) => reason,
        };
        uncount(report, imported);
        report.failed += 1;
        rows.push((
            entry.path,
            WatchSeen {
                size: entry.size,
                modified_ns: entry.modified_ns,
                outcome: FAILED.to_owned(),
                reason: Some(why),
                content_hash: Some(hash),
            },
        ));
        Ok(())
    }
}

/// Takes back that a file was counted.
fn uncount(report: &mut BatchReport, imported: bool) {
    match imported {
        true => report.imported -= 1,
        false => report.duplicates -= 1,
    }
}

//! Importing a batch of ready files and remembering what became of each. Brief 05.

use crate::import::FileOutcome;
use crate::watch::remove::{IN_TRASH, Removal, remove_sources, source_path};
use crate::watch::{DUPLICATE, Entry, FAILED, IMPORTED, SKIPPED, WatchFolder, stat};
use crate::{Error, Instance, Result};
use fotela_index::{self as index, WatchSeen};
use fotela_protocol::ContentHash;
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
}

impl Instance {
    /// Import `units` (each inner Vec is one unit, as `watch::settle::look` returned it) from `folder`.
    ///
    /// Nothing about the watched folder is an `Err`: a file that vanished or
    /// changed defers its whole unit, a file that cannot be read is a `failed` row.
    ///
    /// What is in the trash stays there.
    pub fn watch_import(&self, folder: &WatchFolder, units: &[Vec<Entry>]) -> Result<BatchReport> {
        self.watch_import_as(folder, units, false)
    }

    /// Like [`Instance::watch_import`]; with `restore`, for files that are
    /// newly seen, an asset in the trash with a file's content is restored.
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
            let was_imported = std::mem::take(&mut was_imported);
            for (((entry, hash), was_imported), removal) in to_remove.into_iter().zip(was_imported).zip(removals) {
                match removal {
                    Removal::Removed => report.removed.push(entry.path),
                    Removal::Changed => {
                        let looks_the_same = stat(&source_path(dir, &entry.path))
                            .is_ok_and(|(size, ns)| size == entry.size && ns == entry.modified_ns);
                        if looks_the_same {
                            // Not the file that was imported, yet the same
                            // size and time: left for later it would be
                            // read again at every look, for nothing.
                            if was_imported {
                                report.imported -= 1;
                            } else {
                                report.duplicates -= 1;
                            }
                            report.failed += 1;
                            rows.push((
                                entry.path.clone(),
                                WatchSeen {
                                    size: entry.size,
                                    modified_ns: entry.modified_ns,
                                    outcome: FAILED.to_owned(),
                                    reason: Some("the file is not the one that was imported; it stays".into()),
                                    content_hash: Some(hash),
                                },
                            ));
                        } else {
                            // Counted as imported or duplicate above; it is
                            // neither until it has been looked at again.
                            if was_imported {
                                report.imported -= 1;
                            } else {
                                report.duplicates -= 1;
                            }
                            report.deferred.push(entry.path);
                        }
                    }
                    Removal::Kept(reason) => {
                        // Counted as imported or duplicate above: take that back.
                        if was_imported {
                            report.imported -= 1;
                        } else {
                            report.duplicates -= 1;
                        }
                        rows.push((
                            entry.path.clone(),
                            WatchSeen {
                                size: entry.size,
                                modified_ns: entry.modified_ns,
                                outcome: FAILED.to_owned(),
                                reason: Some(reason),
                                content_hash: Some(hash),
                            },
                        ));
                        report.failed += 1;
                    }
                }
            }
        }

        self.watch_remember(&folder.dir, &rows)?;
        report.recorded = rows;
        Ok(report)
    }
}

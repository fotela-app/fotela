//! Turning truth files into index rows (design doc §8.2).
//!
//! The same two functions serve every caller: [`load_sidecars`] for a full
//! rebuild and for reconciling after an interrupted import, [`replay`] for a
//! full rebuild and for catching up after a crash between a journal append
//! and its index update.

use crate::ops::delete_asset_files;
use crate::{Error, Instance, Result, io_err};
use fotela_index::{self as index, Index, PutOutcome};
use fotela_protocol::{LibraryDoc, LibraryId, Op, Record, SidecarFile, SidecarKey};
use fotela_store::MetaStore;
use rusqlite::Connection;
use std::fs;
use std::time::Instant;

/// What to do about the files of an asset whose purge is being replayed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PurgeFiles {
    /// Finish the purge: delete what is still there. For writers.
    Delete,
    /// Touch nothing. For `verify`.
    Leave,
}

#[derive(Debug, Default, Clone)]
pub(crate) struct Loaded {
    pub sidecars: u64,
    pub stubs: u64,
    pub problems: Vec<String>,
}

#[derive(Debug, Default, Clone)]
pub(crate) struct Replayed {
    pub records: u64,
    pub unknown_ops: u64,
    pub invalid: u64,
    pub skipped_refs: u64,
    pub purges_finished: u64,
}

#[derive(Debug, Default, Clone, serde::Serialize)]
pub struct LibraryRebuild {
    pub slug: String,
    pub sidecars: u64,
    pub stubs: u64,
    pub journal_records: u64,
    pub unknown_ops: u64,
    pub invalid_ops: u64,
    pub skipped_refs: u64,
    pub purges_finished: u64,
    pub problems: Vec<String>,
}

#[derive(Debug, Default, Clone, serde::Serialize)]
pub struct RebuildReport {
    pub libraries: Vec<LibraryRebuild>,
    pub elapsed_ms: u64,
}

/// The sidecar at `key`, or why what is there cannot be used: it does not parse, or does not open.
pub(crate) fn read_sidecar(
    meta: &dyn MetaStore,
    lib: &LibraryId,
    key: &SidecarKey,
) -> Result<Option<std::result::Result<SidecarFile, String>>> {
    Ok(match meta.get_sidecar(lib, key) {
        Ok(bytes) => bytes.map(|bytes| SidecarFile::parse(&bytes).map_err(|e| e.to_string())),
        Err(e) if e.is_damage() => Some(Err(e.to_string())),
        Err(e) => return Err(e.into()),
    })
}

/// Write every sidecar of a library into the index, in key order.
/// A sidecar that cannot be used is left out and noted; `verify` reports it.
pub(crate) fn load_sidecars(meta: &dyn MetaStore, conn: &Connection, lib: &LibraryDoc) -> Result<Loaded> {
    let mut out = Loaded::default();
    for key in meta.list_sidecars(&lib.library_id)? {
        let key = key?;
        let Some(file) = read_sidecar(meta, &lib.library_id, &key)? else {
            continue;
        };
        let file = match file {
            Ok(f) => f,
            Err(e) => {
                out.problems.push(format!("sidecar {key}: {e}"));
                continue;
            }
        };
        match &file {
            SidecarFile::Asset(_) => out.sidecars += 1,
            SidecarFile::Stub(_) => out.stubs += 1,
        }
        match index::put_sidecar(conn, &lib.library_id, &key, &file)? {
            PutOutcome::Stored => {}
            PutOutcome::DuplicateAssetId { kept_key } => out.problems.push(format!(
                "sidecar {key}: asset id {} is already used by {kept_key}",
                file.asset_id()
            )),
            PutOutcome::DuplicateContent { hashes } => out.problems.push(format!(
                "sidecar {key}: content {} belongs to another asset",
                hashes.join(", ")
            )),
        }
    }
    Ok(out)
}

/// Apply the journal records with `seq >= from`.
pub(crate) fn replay(inst: &Instance, index: &Index, lib: &LibraryDoc, from: u64, files: PurgeFiles) -> Result<Replayed> {
    let id = &lib.library_id;
    let mut out = Replayed::default();
    let mut entries = inst.meta().journal_read(id, from)?.peekable();
    while entries.peek().is_some() {
        // One transaction per chunk keeps memory flat and commits progress.
        index.tx(|conn| -> Result<()> {
            for entry in entries.by_ref().take(1000) {
                let entry = entry?;
                let record = Record::parse(&entry.bytes).map_err(|e| {
                    Error::Damaged(format!(
                        "library {}: journal record {} is unreadable: {e}",
                        inst.log_name(lib),
                        entry.seq
                    ))
                })?;
                if record.seq != entry.seq {
                    return Err(Error::Damaged(format!(
                        "library {}: journal record at position {} says it is number {}",
                        inst.log_name(lib),
                        entry.seq,
                        record.seq
                    )));
                }
                if files == PurgeFiles::Delete
                    && let Ok(Some(Op::AssetPurge { asset, .. })) = record.parsed_op()
                    && let Some(found) = index::asset_files(conn, id, &asset)?
                {
                    // The purge was recorded but the index still has the
                    // asset: the process died in between. Finish the job.
                    if finish_purge(inst, id, &found)? {
                        out.purges_finished += 1;
                    }
                }
                let applied = index::apply_record(conn, id, &record)?;
                out.records += 1;
                out.unknown_ops += u64::from(applied.unknown_op);
                out.invalid += u64::from(applied.invalid);
                out.skipped_refs += u64::from(applied.skipped_refs);
            }
            Ok(())
        })?;
    }
    index.tx(|conn| index::prune_ops(conn, id, inst.env.tuning.op_window))?;
    Ok(out)
}

/// Delete what is left of a purged asset — but only what the *sidecar on
/// disk* says belongs to it.
///
/// The index row that led here may be stale (an index restored from an older
/// copy). The same content may since have been imported again, as a new asset
/// that sits at the very same locator and sidecar key. So the row is treated
/// as a hint about where to look, never as authority to delete: the sidecar
/// must still be there and must still carry the purged asset's id.
fn finish_purge(inst: &Instance, lib: &fotela_protocol::LibraryId, row: &index::AssetFiles) -> Result<bool> {
    // Blobs go first, the sidecar last: no sidecar means nothing is left.
    let Some(Ok(SidecarFile::Asset(sidecar))) = read_sidecar(inst.meta(), lib, &row.sidecar_key)? else {
        return Ok(false);
    };
    if sidecar.asset_id.as_str() != row.asset_id {
        return Ok(false);
    }
    let mut alias_keys = Vec::new();
    for key in &row.alias_keys {
        if let Some(Ok(SidecarFile::Stub(stub))) = read_sidecar(inst.meta(), lib, key)?
            && stub.merged_into == sidecar.asset_id
        {
            alias_keys.push(key.clone());
        }
    }
    let files = index::AssetFiles {
        asset_id: row.asset_id.clone(),
        sidecar_key: row.sidecar_key.clone(),
        blobs: sidecar
            .blobs
            .iter()
            .map(|b| (b.content_hash.clone(), b.locator.clone()))
            .collect(),
        alias_keys,
    };
    delete_asset_files(inst, lib, &files)?;
    Ok(true)
}

/// Fill an empty index from the truth files of every library.
pub(crate) fn build(inst: &Instance, index: &Index, files: PurgeFiles) -> Result<RebuildReport> {
    let started = Instant::now();
    let mut report = RebuildReport::default();
    for lib in &inst.libraries {
        let loaded = index.tx(|conn| -> Result<_> {
            index::upsert_library(conn, lib)?;
            load_sidecars(inst.meta(), conn, lib)
        })?;
        let replayed = replay(inst, index, lib, 1, files)?;
        report.libraries.push(LibraryRebuild {
            slug: lib.slug.to_string(),
            sidecars: loaded.sidecars,
            stubs: loaded.stubs,
            journal_records: replayed.records,
            unknown_ops: replayed.unknown_ops,
            invalid_ops: replayed.invalid,
            skipped_refs: replayed.skipped_refs,
            purges_finished: replayed.purges_finished,
            problems: loaded.problems,
        });
    }
    report.elapsed_ms = started.elapsed().as_millis() as u64;
    Ok(report)
}

impl Instance {
    /// Throw the index away and build it again from `meta/`.
    pub fn rebuild_index(&mut self) -> Result<RebuildReport> {
        self.writable()?;
        if let Some(old) = self.index.take() {
            old.close()?;
        }
        let file = self.index_file().clone();
        let fresh_file = file.with_extension("db.rebuild");
        let (path, tmp) = (file.path(), fresh_file.path());
        let side_files = |p: &std::path::Path| {
            ["-wal", "-shm", "-journal"].map(|suffix| {
                let mut name = p.as_os_str().to_owned();
                name.push(suffix);
                std::path::PathBuf::from(name)
            })
        };
        // What a kill left of a refresh goes too.
        let refresh = path.with_extension("db.refresh");
        for stale in [tmp.to_owned(), refresh].into_iter().chain(side_files(tmp)) {
            match fs::remove_file(&stale) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(io_err(&stale)(e)),
            }
        }
        let fresh = Index::create(&fresh_file, true)?;
        let report = build(self, &fresh, PurgeFiles::Delete)?;
        fresh.close()?;
        // Opened for writing: Windows refuses to flush a read-only handle.
        fs::File::options()
            .write(true)
            .open(tmp)
            .and_then(|f| f.sync_all())
            .map_err(io_err(tmp))?;

        for stale in side_files(path) {
            let _ = fs::remove_file(stale);
        }
        fs::rename(tmp, path).map_err(io_err(path))?;
        self.index = Index::open(&file, self.env.tuning.durable)?;
        if self.index.is_none() {
            return Err(Error::Environment(format!(
                "the freshly built index at {} cannot be opened",
                path.display()
            )));
        }
        // A new file: no position given before can be continued in it.
        self.open_feeds()?;
        // Every sidecar was just read, so no interrupted import is pending.
        for lib in &self.libraries {
            let scope = fotela_store::DocScope::Library(lib.library_id.clone());
            self.meta().delete_doc(&scope, crate::instance::IMPORTING)?;
            self.meta().delete_doc(&scope, crate::instance::RETURNING)?;
        }
        self.record_recovered_leftovers();
        Ok(report)
    }

    /// Build the rows again from `meta/` and take them into the live index at
    /// once, so that what reads beside the writer goes on. Deletes no file.
    pub fn refresh_index(&self) -> Result<()> {
        self.writable()?;
        let file = self.index_file().with_extension("db.refresh");
        let tmp = file.path();
        let clear = || match fs::remove_file(tmp) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(io_err(tmp)(e)),
            _ => Ok(()),
        };
        clear()?;
        let fresh = Index::create(&file, true)?;
        build(self, &fresh, PurgeFiles::Leave)?;
        fresh.close()?;
        let replaced = self.index().replace_from(tmp, &self.new_opens());
        clear()?;
        Ok(replaced?)
    }
}

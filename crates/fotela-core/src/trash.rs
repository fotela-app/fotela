//! The trash: assets a person put there, kept for [`RETENTION_DAYS`], and
//! the emptying of it in small writer jobs (design: change `trash-and-gc`).
//!
//! An emptying is a [`Run`]: [`begin`] plans and writes the run document,
//! [`Run::step`] purges 64 assets at a time, [`Run::finish`] retries files an
//! earlier purge could not remove and writes the outcome into the document.

use crate::{Error, GroupItem, Instance, Result, Submitted};
use fotela_index as index;
use fotela_protocol::ids::ulid_string;
use fotela_protocol::trash::{Outcome, Planned, TRASH_FOLDER, TRASH_RUN_VERSION, TrashRun};
use fotela_protocol::{AssetId, ContentHash, Leftover, LibraryId, Locator, Op, Timestamp};
use fotela_store::{DocScope, Known, StoreError};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::Read;

/// How long an asset stays in the trash before an emptying may purge it.
pub const RETENTION_DAYS: u32 = 30;

/// Assets purged in one writer job.
const BATCH: usize = 64;
const PAGE: u32 = 500;

fn library_id(inst: &Instance, slug: &str) -> Result<LibraryId> {
    Ok(inst.library(slug)?.library_id.clone())
}

fn change(inst: &Instance, slug: &str, op: Op, actor: &str) -> Result<Submitted> {
    let op_id = ulid_string(inst.env.new_id());
    inst.submit(slug, op, Some(&op_id), actor)
}

/// Put assets in the trash. An unknown asset refuses the whole request.
pub fn trash(inst: &Instance, slug: &str, assets: &[String], actor: &str) -> Result<Submitted> {
    if assets.is_empty() {
        return Err(Error::Rejected("no assets given".into()));
    }
    change(inst, slug, Op::AssetTrash { assets: assets.to_vec() }, actor)
}

/// Take assets out of the trash.
pub fn restore(inst: &Instance, slug: &str, assets: &[String], actor: &str) -> Result<Submitted> {
    if assets.is_empty() {
        return Err(Error::Rejected("no assets given".into()));
    }
    change(inst, slug, Op::AssetRestore { assets: assets.to_vec() }, actor)
}

/// One asset in the trash.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Listed {
    pub asset_id: String,
    pub name: Option<String>,
    pub mime: String,
    pub trashed_at: Timestamp,
    /// When an emptying may purge it: `trashed_at` plus [`RETENTION_DAYS`].
    pub kept_until: Timestamp,
    /// Of all its files together.
    pub bytes: u64,
}

fn parse_time(text: &str) -> Result<Timestamp> {
    Timestamp::parse(text).ok_or_else(|| Error::Damaged(format!("the index holds a time that does not parse: {text:?}")))
}

/// The trash of a library, most recently trashed first.
pub fn list(inst: &Instance, slug: &str) -> Result<Vec<Listed>> {
    let lib = library_id(inst, slug)?;
    let conn = inst.index().conn();
    // Every trashed asset: '~' sorts after any digit.
    let bytes: HashMap<String, u64> = index::expired(conn, &lib, "~")?
        .into_iter()
        .map(|e| (e.asset_id, e.bytes))
        .collect();
    let mut out = Vec::new();
    let mut after: Option<index::TrashCursor> = None;
    loop {
        let rows = index::trash(conn, &lib, after.as_ref(), PAGE, true)?;
        let Some(last) = rows.last() else { break };
        after = Some(index::TrashCursor {
            trashed_at: last.trashed_at.clone(),
            asset_id: last.row.asset_id.clone(),
        });
        for row in rows {
            let trashed_at = parse_time(&row.trashed_at)?;
            out.push(Listed {
                bytes: bytes.get(&row.row.asset_id).copied().unwrap_or(0),
                asset_id: row.row.asset_id,
                name: row.row.original_name,
                mime: row.row.mime,
                trashed_at,
                kept_until: Timestamp::from_unix_seconds(trashed_at.unix_seconds() + i64::from(RETENTION_DAYS) * 86_400),
            });
        }
    }
    Ok(out)
}

/// An asset an emptying would purge.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Expired {
    pub asset_id: String,
    pub trashed_at: Timestamp,
    pub bytes: u64,
}

/// What an emptying would do.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Plan {
    pub assets: Vec<Expired>,
    pub bytes: u64,
    /// Files of earlier purges that an emptying would still try to remove.
    pub leftovers: Vec<Leftover>,
}

/// A failure of one document's file is no reason to stop a server's writer:
/// the run is refused, and nothing was removed. Anything else (a closed fence)
/// is as bad as ever.
fn refused(what: &str, e: StoreError) -> Error {
    match e {
        StoreError::Io { .. } => Error::Rejected(format!("{what}: {e}")),
        e => e.into(),
    }
}

/// Every run document of the library that can be read; one that cannot is
/// skipped with a warning.
fn run_documents(inst: &Instance, lib: &LibraryId) -> Result<Vec<TrashRun>> {
    let scope = DocScope::Library(lib.clone());
    let mut runs = Vec::new();
    let names = inst
        .meta()
        .list_docs(&scope, TRASH_FOLDER)
        .map_err(|e| refused("the records of earlier emptyings cannot be listed", e))?;
    for name in names {
        let bytes = match inst.meta().get_doc(&scope, &name) {
            Ok(Some(bytes)) => bytes,
            Ok(None) => continue,
            Err(e @ StoreError::Io { .. }) => {
                inst.env.warning(&format!("{name} cannot be read and is skipped: {e}"));
                continue;
            }
            Err(e) => return Err(e.into()),
        };
        match TrashRun::parse(&bytes) {
            Ok(run) => runs.push(run),
            Err(e) => inst
                .env
                .warning(&format!("{name} is not a readable trash run and is skipped: {e}")),
        }
    }
    Ok(runs)
}

/// The leftovers of every run document, each (content, place) once.
fn recorded_leftovers(inst: &Instance, lib: &LibraryId) -> Result<Vec<Leftover>> {
    let mut seen: HashSet<(ContentHash, Locator)> = HashSet::new();
    let mut out = Vec::new();
    for run in run_documents(inst, lib)? {
        for leftover in run.outcome.into_iter().flat_map(|o| o.leftovers) {
            if seen.insert((leftover.content_hash.clone(), leftover.locator.clone())) {
                out.push(leftover);
            }
        }
    }
    Ok(out)
}

/// The places of files that a purge could not remove, for `verify`. A library
/// whose documents cannot be listed has none.
pub(crate) fn leftover_locators(inst: &Instance, lib: &LibraryId) -> HashSet<Locator> {
    recorded_leftovers(inst, lib)
        .unwrap_or_default()
        .into_iter()
        .map(|l| l.locator)
        .collect()
}

#[derive(Debug, PartialEq, Eq)]
enum Retried {
    /// Nothing to do: in use again, gone, or not the file it was.
    Skipped,
    /// Removed (or, when only looking, would be).
    Removed,
    Stays(String),
}

/// What a store says of a place a damaged document named, or of a library
/// nothing is removed from: there is nothing to do. A closed fence stays an error.
fn not_a_file(e: StoreError) -> Result<Retried> {
    match e {
        StoreError::BadKey(_) | StoreError::Unsupported(_) => Ok(Retried::Skipped),
        e => Err(e.into()),
    }
}

/// Try to remove one leftover. `remove` false only looks.
fn retry_one(inst: &Instance, lib: &LibraryId, leftover: &Leftover, remove: bool) -> Result<Retried> {
    let conn = inst.index().conn();
    if index::find_blob(conn, lib, &leftover.content_hash)?.is_some() || index::blob_at(conn, lib, &leftover.locator)?.is_some() {
        return Ok(Retried::Skipped);
    }
    // Of one in a storage only the local file can be left behind: deleting it there is noted.
    if inst.stores().has_storage(lib) && !matches!(inst.stores().known(lib, &leftover.locator), Ok(Known::Here(_))) {
        return Ok(Retried::Skipped);
    }
    let mut file = match inst.blobs().open(lib, &leftover.locator) {
        Ok(f) => f,
        Err(StoreError::Io { source, .. }) if source.kind() == std::io::ErrorKind::NotFound => return Ok(Retried::Skipped),
        Err(StoreError::Io { source, .. }) => return Ok(Retried::Stays(source.to_string())),
        Err(e) => return not_a_file(e),
    };
    let mut hasher = blake3::Hasher::new();
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        match file.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                hasher.update(&buf[..n]);
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Ok(Retried::Stays(e.to_string())),
        }
    }
    drop(file);
    if ContentHash::from_bytes(hasher.finalize().as_bytes()) != leftover.content_hash {
        return Ok(Retried::Skipped);
    }
    if !remove {
        return Ok(Retried::Removed);
    }
    match inst.blobs().delete(lib, &leftover.locator) {
        Ok(()) => {}
        Err(StoreError::Io { source, .. }) => return Ok(Retried::Stays(source.to_string())),
        Err(e) => return not_a_file(e),
    }
    match inst.blobs().sync_dirs(lib) {
        Ok(()) => Ok(Retried::Removed),
        Err(StoreError::Io { source, .. }) => Ok(Retried::Stays(source.to_string())),
        Err(e) => Err(e.into()),
    }
}

fn not_after(inst: &Instance, older_than_s: u64) -> Timestamp {
    let secs = i64::try_from(older_than_s).unwrap_or(i64::MAX);
    // Not before 1970, where a time still compares as text.
    Timestamp::from_unix_seconds(inst.env.clock.now().unix_seconds().saturating_sub(secs).max(0))
}

/// What an emptying of the assets in the trash for at least `older_than_s`
/// seconds would do. Writes nothing.
pub fn plan(inst: &Instance, slug: &str, older_than_s: u64) -> Result<Plan> {
    let lib = library_id(inst, slug)?;
    plan_at(inst, &lib, not_after(inst, older_than_s))
}

fn plan_at(inst: &Instance, lib: &LibraryId, not_after: Timestamp) -> Result<Plan> {
    let mut assets = Vec::new();
    let mut bytes = 0;
    for e in index::expired(inst.index().conn(), lib, &not_after.to_string())? {
        bytes += e.bytes;
        assets.push(Expired {
            trashed_at: parse_time(&e.trashed_at)?,
            asset_id: e.asset_id,
            bytes: e.bytes,
        });
    }
    let mut leftovers = Vec::new();
    for leftover in recorded_leftovers(inst, lib)? {
        if retry_one(inst, lib, &leftover, false)? != Retried::Skipped {
            leftovers.push(leftover);
        }
    }
    Ok(Plan {
        assets,
        bytes,
        leftovers,
    })
}

fn asset_id(e: &Expired) -> Result<AssetId> {
    AssetId::parse(&e.asset_id).map_err(|err| Error::Damaged(err.to_string()))
}

/// An emptying under way.
pub struct Run {
    slug: String,
    lib: LibraryId,
    actor: String,
    not_after: Timestamp,
    /// The document, when this run has one.
    doc: Option<TrashRun>,
    planned: Vec<Expired>,
    next: usize,
    purged: Vec<AssetId>,
    purged_bytes: u64,
    kept: Vec<AssetId>,
    /// Files of this run's own purges that could not be removed.
    leftovers: Vec<Leftover>,
    /// Files of earlier runs, to try at the end.
    old: Vec<Leftover>,
}

/// Plan an emptying and, when there are assets, write its document. `None`
/// when there is nothing to do.
pub fn begin(inst: &Instance, slug: &str, older_than_s: u64, actor: &str) -> Result<Option<Run>> {
    inst.changeable()?;
    let lib = library_id(inst, slug)?;
    let started = inst.env.clock.now();
    let not_after = not_after(inst, older_than_s);
    let plan = plan_at(inst, &lib, not_after)?;
    if plan.assets.is_empty() && plan.leftovers.is_empty() {
        return Ok(None);
    }
    let mut doc = None;
    if !plan.assets.is_empty() {
        let run = TrashRun {
            v: TRASH_RUN_VERSION,
            run_id: ulid_string(inst.env.new_id()),
            actor: actor.to_owned(),
            older_than_s,
            started,
            planned: plan
                .assets
                .iter()
                .map(|e| {
                    Ok(Planned {
                        asset_id: asset_id(e)?,
                        trashed_at: e.trashed_at,
                        bytes: e.bytes,
                        extra: BTreeMap::new(),
                    })
                })
                .collect::<Result<_>>()?,
            outcome: None,
            extra: BTreeMap::new(),
        };
        inst.meta()
            .put_doc(&DocScope::Library(lib.clone()), &run.doc_name(), &run.to_bytes())
            .map_err(|e| refused("the record of the emptying cannot be written, so nothing was removed", e))?;
        crate::failpoint::hit("trash.run_written");
        doc = Some(run);
    }
    Ok(Some(Run {
        slug: slug.to_owned(),
        lib,
        actor: actor.to_owned(),
        not_after,
        doc,
        planned: plan.assets,
        next: 0,
        purged: Vec::new(),
        purged_bytes: 0,
        kept: Vec::new(),
        leftovers: Vec::new(),
        old: plan.leftovers,
    }))
}

impl Run {
    /// The run's id, when it has a document.
    pub fn run_id(&self) -> Option<&str> {
        self.doc.as_ref().map(|d| d.run_id.as_str())
    }

    /// Purge the next batch. Whether more is left. Once the server is look only nothing is: what
    /// was still to be purged is kept, and [`Run::finish`] records what was.
    pub fn step(&mut self, inst: &Instance) -> Result<bool> {
        if inst.look_only().is_on() {
            for e in self.planned.drain(self.next..) {
                self.kept.push(asset_id(&e)?);
            }
            return Ok(false);
        }
        let end = (self.next + BATCH).min(self.planned.len());
        let batch = self.planned[self.next..end].to_vec();
        self.next = end;
        let mut items = Vec::new();
        let mut candidates = Vec::new();
        {
            let conn = inst.index().conn();
            let mut stmt = conn.prepare_cached(
                "SELECT trashed_at FROM asset WHERE asset_id = ?1 AND library_id = ?2 AND trashed_at IS NOT NULL",
            )?;
            let limit = self.not_after.to_string();
            for e in batch {
                let id = asset_id(&e)?;
                let at: Option<String> = rusqlite::OptionalExtension::optional(
                    stmt.query_row(rusqlite::params![e.asset_id, self.lib.as_str()], |r| r.get(0)),
                )?;
                if at.is_some_and(|at| at <= limit) {
                    items.push(GroupItem {
                        op: Op::AssetPurge {
                            asset: e.asset_id.clone(),
                            content_hashes: vec![],
                        },
                        op_id: None,
                        actor: self.actor.clone(),
                    });
                    candidates.push((id, e.bytes));
                } else {
                    self.kept.push(id);
                }
            }
        }
        if !items.is_empty() {
            let results = inst.submit_group(&self.slug, items)?;
            for ((id, bytes), result) in candidates.into_iter().zip(results) {
                match result {
                    Ok(_) => {
                        self.purged_bytes += bytes;
                        self.purged.push(id);
                    }
                    Err(_) => self.kept.push(id),
                }
            }
        }
        self.leftovers.extend(inst.take_purge_leftovers(&self.lib));
        crate::failpoint::hit("trash.batch_done");
        Ok(self.next < self.planned.len())
    }

    /// Retry the files of earlier purges and write the outcome.
    pub fn finish(mut self, inst: &Instance) -> Result<EmptyReport> {
        self.leftovers.extend(inst.take_purge_leftovers(&self.lib));
        let mut removed = 0;
        let mut staying = Vec::new();
        let remove = !inst.look_only().is_on();
        for leftover in std::mem::take(&mut self.old) {
            match retry_one(inst, &self.lib, &leftover, remove)? {
                Retried::Removed if !remove => staying.push(leftover),
                Retried::Removed => removed += 1,
                Retried::Skipped => {}
                Retried::Stays(_) => staying.push(leftover),
            }
        }
        if let Some(mut doc) = self.doc.take() {
            doc.outcome = Some(Outcome {
                finished: inst.env.clock.now(),
                purged: self.purged.clone(),
                kept: self.kept.clone(),
                leftovers: self.leftovers.clone(),
                extra: BTreeMap::new(),
            });
            let scope = DocScope::Library(self.lib.clone());
            match inst.meta().put_doc(&scope, &doc.doc_name(), &doc.to_bytes()) {
                Ok(()) => {}
                // The purges are in the journal; what is missing is the end of their record.
                Err(e @ StoreError::Io { .. }) => inst
                    .env
                    .warning(&format!("the end of the emptying {} could not be recorded: {e}", doc.run_id)),
                Err(e) => return Err(e.into()),
            }
            self.doc = Some(doc);
        }
        let mut leftovers = self.leftovers;
        leftovers.extend(staying);
        Ok(EmptyReport {
            run_id: self.doc.map(|d| d.run_id),
            purged: self.purged.len() as u64,
            kept: self.kept.len() as u64,
            bytes: self.purged_bytes,
            removed_leftovers: removed,
            leftovers,
        })
    }
}

/// What an emptying did.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct EmptyReport {
    /// The document's id; none for a run that only retried old leftovers.
    pub run_id: Option<String>,
    pub purged: u64,
    pub kept: u64,
    /// Of the assets purged.
    pub bytes: u64,
    /// Files of earlier purges removed now.
    pub removed_leftovers: u64,
    /// This run's, and the old ones that stayed.
    pub leftovers: Vec<Leftover>,
}

/// Purge what has been in the trash for at least `older_than_s` seconds.
pub fn empty(inst: &Instance, slug: &str, older_than_s: u64, actor: &str) -> Result<Option<EmptyReport>> {
    let Some(mut run) = begin(inst, slug, older_than_s, actor)? else {
        return Ok(None);
    };
    while run.step(inst)? {}
    Ok(Some(run.finish(inst)?))
}

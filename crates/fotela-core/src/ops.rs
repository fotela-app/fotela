//! Journal operations: the live path (design doc §6.5).

use crate::{Error, Instance, Result, failpoint};
use fotela_index::{self as index, AssetFiles};
use fotela_protocol::ids::{is_ulid, ulid_string};
use fotela_protocol::trash::{Outcome, TRASH_RUN_VERSION, TrashRun};
use fotela_protocol::{AssetId, Leftover, LibraryId, Op, Record, journal::JOURNAL_VERSION};
use fotela_store::{DerivedStore, DocScope, StoreError};
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Submitted {
    pub seq: u64,
    pub op_id: String,
    /// This `op_id` had been submitted before; nothing was appended.
    pub duplicate: bool,
}

/// Remove an asset's files: thumbnails, then blobs, then the sidecar, so that
/// an interruption never leaves an original without a sidecar (which would
/// look like an orphan).
///
/// A blob that cannot be removed does not stop anything: it is kept among the
/// instance's purge leftovers, and the sidecar goes all the same. What is left
/// is an orphan with purged content, which is never adopted. A sidecar that
/// stayed would be worse: re-read after an interrupted import it would bring
/// the asset back, and the same content imported again would take its id,
/// which a later rebuild purges. Only the removal of that one file may fail;
/// a closed fence or a failing sidecar is an error as before.
///
/// Where the store cannot delete (an external library: the files are the
/// user's), the blobs stay and only fotela's own record of the asset goes.
/// The content is in `purged` all the same, which is what keeps the next
/// scan from indexing the file again.
pub(crate) fn delete_asset_files(inst: &Instance, lib: &LibraryId, files: &AssetFiles) -> Result<()> {
    for (hash, _) in &files.blobs {
        // A cache: one that stays is a nuisance, not a failure.
        if let Err(e) = inst.stores().remove_derived(lib, hash) {
            inst.env
                .warning(&format!("a thumbnail of a purged asset could not be removed: {e}"));
        }
    }
    if inst.blobs().capabilities(lib).deletable {
        for (hash, locator) in &files.blobs {
            match inst.blobs().delete(lib, locator) {
                Ok(()) => failpoint::hit("purge.blob_deleted"),
                Err(StoreError::Io { source, .. }) => {
                    inst.env.warning(&format!(
                        "{locator} of a purged asset could not be removed ({source}); the next emptying of the trash tries again"
                    ));
                    let asset_id = AssetId::parse(&files.asset_id).map_err(|e| Error::Damaged(e.to_string()))?;
                    inst.leftovers.borrow_mut().push((
                        lib.clone(),
                        Leftover {
                            asset_id,
                            content_hash: hash.clone(),
                            locator: locator.clone(),
                            reason: source.to_string(),
                            extra: BTreeMap::new(),
                        },
                    ));
                }
                Err(e) => return Err(e.into()),
            }
        }
        inst.blobs().sync_dirs(lib)?;
    }
    inst.meta().delete_sidecar(lib, &files.sidecar_key)?;
    for key in &files.alias_keys {
        inst.meta().delete_sidecar(lib, key)?;
    }
    failpoint::hit("purge.sidecar_deleted");
    Ok(())
}

/// One operation of a group: see [`Instance::submit_group`].
#[derive(Debug, Clone, PartialEq)]
pub struct GroupItem {
    pub op: Op,
    /// The caller's idempotency key (a ULID). Generated if absent.
    pub op_id: Option<String>,
    pub actor: String,
}

/// What became of one item of a group: recorded (or recognised as recorded
/// before), or refused with the reason.
pub type ItemResult = std::result::Result<Submitted, String>;

impl Instance {
    /// Append one operation to a library's journal and apply it.
    ///
    /// `op_id` is the caller's idempotency key; submitting the same key again
    /// is a no-op that returns the original sequence number.
    pub fn submit(&self, slug: &str, op: Op, op_id: Option<&str>, actor: &str) -> Result<Submitted> {
        let item = GroupItem {
            op,
            op_id: op_id.map(str::to_owned),
            actor: actor.to_owned(),
        };
        let mut results = self.submit_group(slug, vec![item])?;
        results.pop().expect("one result per item").map_err(Error::Rejected)
    }

    /// Record several operations of one library, in order, with one flush of
    /// the journal: the only way an operation reaches the journal.
    ///
    /// Each item is checked as if the ones before it had already been
    /// applied, so an album can be created and filled in one group, and the
    /// same `op_id` twice is one record. An item that is refused takes no
    /// sequence number and does not affect the others.
    ///
    /// The outer error tells the caller how bad it is. [`Error::Rejected`]:
    /// the call as a whole was refused (no such library) and nothing was
    /// recorded. Anything else: the journal or the index failed part way; what
    /// reached the journal will be applied at the next start, and this
    /// instance must not be written through again.
    ///
    /// A group that would overfill the journal's current segment is flushed
    /// in as many parts as the segments it spans, so segments end where they
    /// would have ended had the operations come one by one.
    pub fn submit_group(&self, slug: &str, items: Vec<GroupItem>) -> Result<Vec<ItemResult>> {
        self.changeable()?;
        let lib = self.library(slug)?.library_id.clone();
        let mut results = Vec::with_capacity(items.len());
        let mut items = items.into_iter().peekable();
        while items.peek().is_some() {
            self.submit_part(&lib, &mut items, &mut results)?;
        }
        Ok(results)
    }

    /// Take items until the journal's current segment is full, and record
    /// them: one index transaction, one append.
    fn submit_part(
        &self,
        lib: &LibraryId,
        items: &mut std::iter::Peekable<std::vec::IntoIter<GroupItem>>,
        results: &mut Vec<ItemResult>,
    ) -> Result<()> {
        let t = &self.env.tuning;
        let start = self.journal_pos(lib)?;
        let mut pos = start;
        let mut lines: Vec<Vec<u8>> = Vec::new();
        let mut purges: Vec<AssetFiles> = Vec::new();

        self.index().tx(|conn| -> Result<()> {
            // Applied before it is appended, but inside a transaction that is
            // committed only after the append: nothing is visible, or
            // durable in the index, that is not in the journal first.
            // At least one record per part, even when the tail is already
            // full (a crash or failure between append and seal leaves it so):
            // one-by-one submission appended then sealed, and so does this.
            while lines.is_empty() || (pos.tail_records < t.segment_max_records && pos.tail_bytes < t.segment_max_bytes) {
                let Some(item) = items.next() else { break };
                let op_id = match item.op_id {
                    Some(id) if is_ulid(&id) => id,
                    Some(id) => {
                        results.push(Err(format!("op_id {id:?} is not a ULID")));
                        continue;
                    }
                    None => ulid_string(self.env.new_id()),
                };
                // Sees the items before this one too: they are applied.
                if let Some(seq) = index::find_op(conn, lib, &op_id)? {
                    results.push(Ok(Submitted {
                        seq,
                        op_id,
                        duplicate: true,
                    }));
                    continue;
                }
                if let Err(why) = index::validate_op(conn, lib, &item.op)? {
                    results.push(Err(why));
                    continue;
                }
                // A purge names the content it destroys, so that the set of
                // purged hashes can be rebuilt from the journal alone.
                let op = match item.op {
                    Op::AssetPurge { asset, .. } => {
                        let Some(files) = index::asset_files(conn, lib, &asset)? else {
                            results.push(Err(format!("no asset {asset} in this library")));
                            continue;
                        };
                        let op = Op::AssetPurge {
                            asset: files.asset_id.clone(),
                            content_hashes: files.blobs.iter().map(|(h, _)| h.clone()).collect(),
                        };
                        purges.push(files);
                        op
                    }
                    other => other,
                };
                let record = Record {
                    v: JOURNAL_VERSION,
                    seq: pos.last_seq + 1,
                    ts: self.env.clock.now(),
                    actor: item.actor,
                    op_id: op_id.clone(),
                    op: op.name().to_owned(),
                    args: op.args(),
                };
                index::apply_record(conn, lib, &record)?;
                let line = record.to_line();
                pos.last_seq = record.seq;
                pos.tail_records += 1;
                pos.tail_bytes += line.len() as u64 + 1;
                lines.push(line);
                results.push(Ok(Submitted {
                    seq: record.seq,
                    op_id,
                    duplicate: false,
                }));
            }
            if lines.is_empty() {
                return Ok(());
            }
            failpoint::hit("op.validated");

            self.appends.set(self.appends.get() + 1);
            let seq = match self.meta().journal_append(lib, &lines) {
                Ok(seq) => seq,
                Err(e) => {
                    self.journal.borrow_mut().remove(lib);
                    return Err(e.into());
                }
            };
            if seq != pos.last_seq {
                self.journal.borrow_mut().remove(lib);
                return Err(Error::Damaged(format!(
                    "journal of library {lib} moved underneath us: expected to write up to record {}, wrote up to {seq}",
                    pos.last_seq
                )));
            }
            // From here on the operations have happened: they are durable in
            // the journal and will be applied on the next start if we die now.
            self.journal.borrow_mut().insert(lib.clone(), pos);
            failpoint::hit("op.appended");

            for files in &purges {
                delete_asset_files(self, lib, files)?;
            }
            index::prune_ops(conn, lib, t.op_window)?;
            Ok(())
        })?;

        if pos.last_seq != start.last_seq && (pos.tail_records >= t.segment_max_records || pos.tail_bytes >= t.segment_max_bytes)
        {
            self.meta().journal_seal_segment(lib)?;
            self.refresh_journal_pos(lib)?;
        }
        Ok(())
    }

    /// The files of purged assets of `lib` that could not be removed since
    /// this was last asked.
    pub(crate) fn take_purge_leftovers(&self, lib: &LibraryId) -> Vec<Leftover> {
        let mut all = self.leftovers.borrow_mut();
        let (mine, others) = std::mem::take(&mut *all).into_iter().partition(|(of, _)| of == lib);
        *all = others;
        let mine: Vec<(LibraryId, Leftover)> = mine;
        mine.into_iter().map(|(_, leftover)| leftover).collect()
    }

    /// After finishing purges that a crash interrupted: put what could not be
    /// removed on record, as a run of its own, so that the next emptying tries
    /// again. Not being able to is no reason not to open.
    pub(crate) fn record_recovered_leftovers(&mut self) {
        for lib in self.libraries.clone() {
            let leftovers = self.take_purge_leftovers(&lib.library_id);
            if leftovers.is_empty() {
                continue;
            }
            let now = self.env.clock.now();
            let mut purged: Vec<AssetId> = leftovers.iter().map(|l| l.asset_id.clone()).collect();
            purged.dedup();
            self.notes.push(format!(
                "library {}: {} file(s) of purged assets could not be removed; the next emptying of the trash tries again",
                self.log_name(&lib),
                leftovers.len()
            ));
            let run = TrashRun {
                v: TRASH_RUN_VERSION,
                run_id: ulid_string(self.env.new_id()),
                actor: "recovery".into(),
                older_than_s: 0,
                started: now,
                planned: Vec::new(),
                outcome: Some(Outcome {
                    finished: now,
                    purged,
                    kept: Vec::new(),
                    leftovers,
                    extra: BTreeMap::new(),
                }),
                extra: BTreeMap::new(),
            };
            let scope = DocScope::Library(lib.library_id.clone());
            if let Err(e) = self.meta().put_doc(&scope, &run.doc_name(), &run.to_bytes()) {
                self.env.warning(&format!(
                    "library {}: what is left of a purge could not be recorded: {e}",
                    self.log_name(&lib)
                ));
            }
        }
    }

    /// How many times this instance has appended to a journal: one per flush.
    pub fn journal_appends(&self) -> u64 {
        self.appends.get()
    }
}

/// The most assets one batch may name (design: web-organise D1).
pub const MAX_BATCH: usize = 1000;

/// What became of a batch: see [`Instance::submit_batch`].
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Batched {
    pub op_id: String,
    /// The record's sequence number; absent when nothing was recorded
    /// because every asset was gone.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seq: Option<u64>,
    /// This `op_id` had been recorded before; nothing was appended.
    pub duplicate: bool,
    /// The assets named that the library does not have (now), in the order given.
    pub left_out: Vec<String>,
}

/// The assets of an operation a batch may carry: the list operations.
fn batch_assets(op: &mut Op) -> Option<&mut Vec<String>> {
    match op {
        Op::TagAdd { assets, .. }
        | Op::TagRemove { assets, .. }
        | Op::FavoriteSet { assets, .. }
        | Op::AlbumAdd { assets, .. }
        | Op::AlbumRemove { assets, .. }
        | Op::AssetTrash { assets }
        | Op::AssetRestore { assets } => Some(assets),
        _ => None,
    }
}

impl Instance {
    /// Record one list operation on up to [`MAX_BATCH`] assets, leaving out
    /// the assets the library does not have instead of refusing the whole
    /// operation as [`Instance::submit`] does.
    ///
    /// Repeated assets count once. The `op_id` is the caller's (a ULID) and
    /// makes the batch idempotent: sent again, nothing is recorded and the
    /// answer is a duplicate, with what is missing worked out again. When no
    /// asset is left, nothing is recorded and the answer has no `seq`.
    /// Everything recorded goes through [`Instance::submit_group`]. A batch
    /// that cannot be recorded as asked is [`Error::Rejected`].
    pub fn submit_batch(&self, slug: &str, mut op: Op, op_id: &str, actor: &str) -> Result<Batched> {
        let name = op.name();
        let Some(assets) = batch_assets(&mut op) else {
            return Err(Error::Rejected(format!("{name} is not an operation on a list of assets")));
        };
        if !is_ulid(op_id) {
            return Err(Error::Rejected(format!("op_id {op_id:?} is not a ULID")));
        }
        let mut seen = std::collections::HashSet::new();
        assets.retain(|a| seen.insert(a.clone()));
        if assets.is_empty() {
            return Err(Error::Rejected("no assets given".into()));
        }
        if assets.len() > MAX_BATCH {
            return Err(Error::Rejected(format!(
                "{} assets in one batch; at most {MAX_BATCH}",
                assets.len()
            )));
        }
        self.changeable()?;
        let lib = self.library(slug)?.library_id.clone();
        let conn = self.index().conn();
        let left_out = index::missing_assets(conn, &lib, assets)?;
        if let Some(seq) = index::find_op(conn, &lib, op_id)? {
            return Ok(Batched {
                op_id: op_id.to_owned(),
                seq: Some(seq),
                duplicate: true,
                left_out,
            });
        }
        let gone: std::collections::HashSet<&String> = left_out.iter().collect();
        assets.retain(|a| !gone.contains(a));
        if assets.is_empty() {
            return Ok(Batched {
                op_id: op_id.to_owned(),
                seq: None,
                duplicate: false,
                left_out,
            });
        }
        let item = GroupItem {
            op,
            op_id: Some(op_id.to_owned()),
            actor: actor.to_owned(),
        };
        match self.submit_group(slug, vec![item])?.pop().expect("one result per item") {
            Ok(s) => Ok(Batched {
                op_id: s.op_id,
                seq: Some(s.seq),
                duplicate: s.duplicate,
                left_out,
            }),
            Err(why) => Err(Error::Rejected(why)),
        }
    }
}

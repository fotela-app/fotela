//! Dealing with uploads left in a library's staging folder, on a schedule. Brief 03.

use super::{UploadEntry, UploadId, UploadOutcome, UploadState};
use crate::{Error, Instance, Result};
use fotela_protocol::LibraryId;
use std::collections::{BTreeMap, HashSet};

/// What one sweep did.
#[derive(Debug, Default, Clone, PartialEq, Eq, serde::Serialize)]
pub struct SweepReport {
    /// Complete uploads imported (alone or as pairs).
    pub imported: u64,
    /// Of those, halves imported without their partner.
    pub alone: u64,
    /// Originals given their sidecar.
    pub adopted: u64,
    /// Abandoned uploads, and files without their other half.
    pub removed: u64,
    /// One line per upload that could not be dealt with, with why.
    pub problems: Vec<String>,
}

impl Instance {
    /// Deal with what is left in every internal library's staging folder.
    ///
    /// `now_ms` is Unix milliseconds, from the caller. `at_start`: the server
    /// has just opened, so unfinished bytes are first cut back to their
    /// recorded offsets. A per-upload problem is a line in `problems`; only a
    /// failure to write the truth is an `Err`. While look only, complete uploads are left as they
    /// are, however long that lasts, and only abandoned ones go.
    pub fn sweep_uploads(&self, now_ms: i64, at_start: bool) -> Result<SweepReport> {
        self.writable()?;
        let mut report = SweepReport::default();
        let tuning = self.tuning();
        let (pair_wait, abandon) = (tuning.upload_pair_wait_ms as i64, tuning.upload_abandon_ms as i64);
        // Outside the sweep at start, a complete upload changed this recently
        // is left to the request that completed it, which imports it a moment
        // later; importing it first would leave that request with an upload
        // that is gone.
        let recent = tuning.upload_recent_ms as i64;
        let area = self.stores().upload_area();
        let libraries: Vec<LibraryId> = self
            .libraries()
            .iter()
            .filter(|l| self.blobs().capabilities(&l.library_id).writable)
            .map(|l| l.library_id.clone())
            .collect();

        for lib in libraries {
            let entries = match area.list(&lib) {
                Ok(entries) => entries,
                Err(e) => {
                    report
                        .problems
                        .push(format!("the staging folder of library {lib} cannot be listed: {e}"));
                    continue;
                }
            };
            // Every state, read once; a state that cannot be read is a problem.
            let mut states: BTreeMap<UploadId, UploadState> = BTreeMap::new();
            for e in entries.iter().filter(|e| e.has_state) {
                match area.state(&lib, &e.id) {
                    Ok(Some(state)) => {
                        states.insert(e.id.clone(), state);
                    }
                    Ok(None) => {}
                    Err(err) => report
                        .problems
                        .push(format!("upload {}: its state cannot be read: {err}", e.id)),
                }
            }

            let mut units: Vec<Vec<UploadId>> = Vec::new();
            let mut alone: HashSet<UploadId> = HashSet::new();
            let mut taken: HashSet<UploadId> = HashSet::new();
            for UploadEntry {
                id,
                has_bytes,
                has_state,
            } in &entries
            {
                if taken.contains(id) {
                    continue;
                }
                if *has_bytes && !*has_state {
                    // Nothing says what these bytes are. While the server runs they may be an upload
                    // that has just begun: its bytes are made before its state.
                    if !at_start {
                        continue;
                    }
                    match area.remove(&lib, id) {
                        Ok(()) => report.removed += 1,
                        Err(e) => report.problems.push(format!("upload {id}: cannot be removed: {e}")),
                    }
                    continue;
                }
                let Some(state) = states.get(id) else { continue };
                if !state.complete {
                    if *has_bytes
                        && at_start
                        && let Err(e) = area.cut_back(&lib, id, state.offset)
                    {
                        report
                            .problems
                            .push(format!("upload {id}: its bytes cannot be cut back: {e}"));
                        continue;
                    }
                    if now_ms - state.updated_ms >= abandon || super::guest_upload_over(state, tuning, now_ms) {
                        match area.remove(&lib, id) {
                            Ok(()) => report.removed += 1,
                            Err(e) => report.problems.push(format!("upload {id}: cannot be removed: {e}")),
                        }
                    }
                    continue;
                }
                if self.look_only().is_on() {
                    continue;
                }
                if !*has_bytes {
                    match self.adopt_upload(&lib, id) {
                        Ok(Some(UploadOutcome::Failed(why))) => {
                            report.problems.push(format!("upload {id}: cannot be adopted: {why}"))
                        }
                        Ok(Some(_)) => report.adopted += 1,
                        Ok(None) => {}
                        Err(Error::Rejected(why)) => report.problems.push(format!("upload {id}: {why}")),
                        Err(e) => return Err(e),
                    }
                    continue;
                }
                // Complete, with both files.
                // At start no request of this process completed anything yet.
                if !at_start && now_ms - state.updated_ms < recent {
                    continue;
                }
                if state.parts == 2 && state.group.is_some() {
                    let mut other = None;
                    let mut leave = false;
                    for o in entries.iter().filter(|o| &o.id != id && o.has_bytes) {
                        let Some(theirs) = states.get(&o.id).filter(|s| {
                            s.complete
                                && s.parts == 2
                                && s.group == state.group
                                && s.owner == state.owner
                                && !taken.contains(&o.id)
                        }) else {
                            continue;
                        };
                        // A partner its own request has just completed is that
                        // request's to import, with this half.
                        if !at_start && now_ms - theirs.updated_ms < recent {
                            leave = true;
                            break;
                        }
                        if !area.same_bytes(&lib, id, &o.id).unwrap_or(false) {
                            other = Some(o);
                            break;
                        }
                        // The same half sent twice is not a pair: the later one waits on.
                        let repeat = super::earlier((id, state), (&o.id, theirs));
                        taken.insert(repeat.clone());
                        match area.remove(&lib, repeat) {
                            Ok(()) => {
                                report.removed += 1;
                                self.settled_uploads.borrow_mut().put(repeat, UploadOutcome::Held);
                            }
                            Err(e) => report.problems.push(format!("upload {repeat}: cannot be removed: {e}")),
                        }
                        if repeat == id {
                            leave = true;
                            break;
                        }
                    }
                    if leave {
                        continue;
                    }
                    match other {
                        Some(o) => {
                            taken.insert(o.id.clone());
                            taken.insert(id.clone());
                            units.push(vec![id.clone(), o.id.clone()]);
                        }
                        None if now_ms - state.updated_ms >= pair_wait => {
                            alone.insert(id.clone());
                            units.push(vec![id.clone()]);
                        }
                        None => {}
                    }
                } else {
                    units.push(vec![id.clone()]);
                }
            }

            if units.is_empty() {
                continue;
            }
            match self.import_uploads(&lib, units) {
                Ok(outcomes) => {
                    for (id, outcome) in outcomes {
                        match outcome {
                            UploadOutcome::Imported { .. } | UploadOutcome::Duplicate { .. } | UploadOutcome::AlreadyThere => {
                                report.imported += 1;
                                if alone.contains(&id) {
                                    report.alone += 1;
                                }
                            }
                            UploadOutcome::Failed(why) => report.problems.push(format!("upload {id}: {why}")),
                            _ => {}
                        }
                    }
                }
                Err(Error::Rejected(why)) => report.problems.push(format!("library {lib}: {why}")),
                Err(e) => return Err(e),
            }
        }
        Ok(report)
    }
}

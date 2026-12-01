//! Merging two assets into one (design doc §5.3): a picture and the video
//! that belongs to it, imported apart.
//!
//! A merge is an importer action and its whole record is two sidecars. The
//! kept asset's sidecar gains the absorbed asset's blob, with the role
//! `live_video`; the absorbed asset's sidecar becomes a stub naming the kept
//! one. No original moves and nothing is written to the journal: rebuild
//! turns the stub into an alias, and every journal record that names the
//! absorbed asset then applies to the kept one.
//!
//! The index is not patched afterwards but rebuilt. What the journal says
//! about the two assets has to be combined in journal order (a tag added on
//! one side and removed later on the other is gone), and index rows do not
//! remember the order in which they were written.
//!
//! Crash safety: `.merging` is put down before the first sidecar is
//! rewritten and names every pair, with both sidecar keys. The kept sidecar
//! is written before the stub, so the absorbed asset's blob is listed by at
//! least one sidecar at every moment. A writer that finds the marker at
//! start finishes each pair from the sidecars alone ([`Instance::finish_merges`]),
//! rebuilds the index and removes the marker. `.importing` could not do
//! this: reading the sidecars of a half-done merge again does not finish it.

use crate::instance::MERGING;
use crate::{Error, Instance, Result, failpoint};
use fotela_index as index;
use fotela_protocol::sidecar::{SIDECAR_VERSION, role};
use fotela_protocol::{LibraryDoc, LibraryId, Sidecar, SidecarFile, SidecarKey, Stub};
use fotela_store::DocScope;
use rusqlite::OptionalExtension;
use std::collections::HashSet;

/// Two assets to make one of: `absorbed` (a video) becomes a file of `kept`
/// (a picture).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergePair {
    pub kept: String,
    pub absorbed: String,
}

/// One merge that was made (or, in a dry run, would be).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Merged {
    pub kept: String,
    pub absorbed: String,
    /// The role the absorbed asset's file has in the kept asset.
    pub role: String,
    pub content_hash: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize)]
pub struct MergeReport {
    /// False for a dry run.
    pub applied: bool,
    pub merged: Vec<Merged>,
}

/// The content of `.merging`.
#[derive(Debug, serde::Serialize, serde::Deserialize)]
struct Marker {
    v: u32,
    pairs: Vec<MarkedPair>,
}

#[derive(Debug, serde::Serialize, serde::Deserialize)]
struct MarkedPair {
    kept: String,
    kept_key: String,
    absorbed: String,
    absorbed_key: String,
}

const MARKER_VERSION: u32 = 1;

/// One checked pair, ready to be written.
struct Planned {
    kept_key: SidecarKey,
    absorbed_key: SidecarKey,
    /// The kept sidecar with the absorbed blob already in it.
    kept: Sidecar,
    stub: Stub,
}

/// Give `kept` the one blob of `absorbed`, as its `live_video`. The entry is
/// copied unchanged apart from the role. Returns `false`, changing nothing,
/// if `kept` already lists that content.
fn absorb(kept: &mut Sidecar, absorbed: &Sidecar) -> bool {
    let Some(blob) = absorbed.blobs.first() else { return false };
    if kept.blobs.iter().any(|b| b.content_hash == blob.content_hash) {
        return false;
    }
    let mut blob = blob.clone();
    blob.role = role::LIVE_VIDEO.to_owned();
    kept.blobs.push(blob);
    true
}

fn stub_for(kept: &Sidecar, absorbed: &Sidecar) -> Stub {
    Stub {
        v: SIDECAR_VERSION,
        asset_id: absorbed.asset_id.clone(),
        merged_into: kept.asset_id.clone(),
    }
}

impl Instance {
    /// Merge each `absorbed` asset into its `kept` asset. All pairs are
    /// checked first; one that cannot be merged refuses the whole call with
    /// [`Error::Rejected`] and nothing is written. With `apply` false nothing
    /// is written either way.
    ///
    /// Only a picture and its video are merged: the kept asset's primary
    /// file is a picture and it has no video half yet, the absorbed asset is
    /// exactly one video file.
    pub fn merge(&mut self, slug: &str, pairs: &[MergePair], apply: bool) -> Result<MergeReport> {
        self.writable()?;
        let lib = self.library(slug)?.clone();
        let id = &lib.library_id;
        let mut report = MergeReport {
            applied: apply,
            merged: Vec::new(),
        };
        let mut seen: HashSet<&str> = HashSet::new();
        let mut planned = Vec::new();
        for pair in pairs {
            if pair.kept == pair.absorbed {
                return Err(Error::Rejected(format!("{} cannot be merged into itself", pair.kept)));
            }
            for asset in [&pair.kept, &pair.absorbed] {
                if !seen.insert(asset) {
                    return Err(Error::Rejected(format!("{asset} is named more than once")));
                }
            }
            let (kept_key, mut kept) = self.mergeable(&lib, &pair.kept)?;
            let (absorbed_key, absorbed) = self.mergeable(&lib, &pair.absorbed)?;
            let picture = kept.primary().is_some_and(|b| b.mime.starts_with("image/"));
            if !picture {
                return Err(Error::Rejected(format!(
                    "{} is not a picture; the asset that is kept must be the picture",
                    pair.kept
                )));
            }
            if kept.blobs.iter().any(|b| b.role == role::LIVE_VIDEO) {
                return Err(Error::Rejected(format!("{} already has a video", pair.kept)));
            }
            if absorbed.blobs.len() != 1 {
                return Err(Error::Rejected(format!(
                    "{} has more than one file; only a single video can be merged into a picture",
                    pair.absorbed
                )));
            }
            if !absorbed.blobs[0].mime.starts_with("video/") {
                return Err(Error::Rejected(format!(
                    "{} is not a video; only a video can be merged into a picture",
                    pair.absorbed
                )));
            }
            let stub = stub_for(&kept, &absorbed);
            absorb(&mut kept, &absorbed);
            report.merged.push(Merged {
                kept: pair.kept.clone(),
                absorbed: pair.absorbed.clone(),
                role: role::LIVE_VIDEO.to_owned(),
                content_hash: absorbed.blobs[0].content_hash.to_string(),
            });
            planned.push(Planned {
                kept_key,
                absorbed_key,
                kept,
                stub,
            });
        }
        if !apply || planned.is_empty() {
            return Ok(report);
        }

        let scope = DocScope::Library(id.clone());
        let marker = Marker {
            v: MARKER_VERSION,
            pairs: planned
                .iter()
                .map(|p| MarkedPair {
                    kept: p.kept.asset_id.to_string(),
                    kept_key: p.kept_key.to_string(),
                    absorbed: p.stub.asset_id.to_string(),
                    absorbed_key: p.absorbed_key.to_string(),
                })
                .collect(),
        };
        let marker = serde_json::to_vec(&marker).expect("the marker serialises");
        self.meta().put_doc(&scope, MERGING, &marker)?;
        failpoint::hit("merge.marked");
        for p in &planned {
            self.meta().put_sidecar(id, &p.kept_key, &p.kept.to_bytes())?;
            failpoint::hit("merge.kept_written");
            self.meta().put_sidecar(id, &p.absorbed_key, &p.stub.to_bytes())?;
            failpoint::hit("merge.stub_written");
        }
        self.rebuild_index()?;
        failpoint::hit("merge.rebuilt");
        self.meta().delete_doc(&scope, MERGING)?;
        Ok(report)
    }

    /// The sidecar of an asset that may take part in a merge, with its key:
    /// an asset of this library, not itself merged away, not in the trash.
    /// The sidecar on disk is what is read; the index only says where it is.
    fn mergeable(&self, lib: &LibraryDoc, asset: &str) -> Result<(SidecarKey, Sidecar)> {
        let conn = self.index().conn();
        let Some(files) = index::asset_files(conn, &lib.library_id, asset)? else {
            return Err(Error::Rejected(format!("no asset {asset} in this library")));
        };
        if files.asset_id != asset {
            return Err(Error::Rejected(format!("{asset} was already merged into {}", files.asset_id)));
        }
        let trashed: Option<bool> = conn
            .query_row("SELECT trashed_at IS NOT NULL FROM asset WHERE asset_id = ?1", [asset], |r| {
                r.get(0)
            })
            .optional()?;
        if trashed.unwrap_or(false) {
            return Err(Error::Rejected(format!("{asset} is in the trash; restore it before merging")));
        }
        let bytes = self.meta().get_sidecar(&lib.library_id, &files.sidecar_key)?;
        match bytes.as_deref().map(SidecarFile::parse) {
            Some(Ok(SidecarFile::Asset(sidecar))) if sidecar.asset_id.as_str() == asset => Ok((files.sidecar_key, *sidecar)),
            _ => Err(Error::Damaged(format!(
                "library {}: sidecar {} is not the sidecar of asset {asset} the index says it is; run `fotela verify`",
                lib.slug, files.sidecar_key
            ))),
        }
    }

    /// Finish the merges an interrupted run left behind, from the sidecars
    /// alone. Returns the libraries that had a marker; the caller rebuilds
    /// the index and then calls [`Instance::clear_merge_markers`].
    ///
    /// Finishing is idempotent, so a crash in here is the same case again.
    pub(crate) fn finish_merges(&mut self) -> Result<Vec<LibraryId>> {
        let mut marked = Vec::new();
        for lib in self.libraries.clone() {
            let id = &lib.library_id;
            let Some(bytes) = self.meta().get_doc(&DocScope::Library(id.clone()), MERGING)? else {
                continue;
            };
            let unreadable = |why: String| {
                Error::Damaged(format!(
                    "library {}: the record of an interrupted merge (meta/{}/{MERGING}) cannot be used: {why}",
                    lib.slug, lib.slug
                ))
            };
            let marker: Marker = serde_json::from_slice(&bytes).map_err(|e| unreadable(e.to_string()))?;
            if marker.v != MARKER_VERSION {
                return Err(unreadable(format!("it is version {}", marker.v)));
            }
            for pair in &marker.pairs {
                self.finish_pair(&lib, pair).map_err(|e| match e {
                    Error::Rejected(why) => unreadable(why),
                    other => other,
                })?;
            }
            self.notes.push(format!(
                "library {}: a merge was interrupted; finished {}",
                lib.slug,
                marker.pairs.len()
            ));
            marked.push(id.clone());
        }
        Ok(marked)
    }

    /// Bring one pair to its end state. A [`Error::Rejected`] from here means
    /// the sidecars are not what any moment of that merge leaves behind.
    fn finish_pair(&self, lib: &LibraryDoc, pair: &MarkedPair) -> Result<()> {
        let id = &lib.library_id;
        let kept_key = SidecarKey::from_raw(pair.kept_key.clone());
        let absorbed_key = SidecarKey::from_raw(pair.absorbed_key.clone());
        let read = |key: &SidecarKey| -> Result<SidecarFile> {
            let Some(bytes) = self.meta().get_sidecar(id, key)? else {
                return Err(Error::Rejected(format!("sidecar {key} is gone")));
            };
            SidecarFile::parse(&bytes).map_err(|e| Error::Rejected(format!("sidecar {key}: {e}")))
        };
        let absorbed = match read(&absorbed_key)? {
            SidecarFile::Stub(stub) if stub.asset_id.as_str() == pair.absorbed && stub.merged_into.as_str() == pair.kept => {
                return Ok(());
            }
            SidecarFile::Asset(s) if s.asset_id.as_str() == pair.absorbed && s.blobs.len() == 1 => *s,
            _ => {
                return Err(Error::Rejected(format!(
                    "sidecar {absorbed_key} is neither asset {} nor what is left of it after the merge",
                    pair.absorbed
                )));
            }
        };
        let mut kept = match read(&kept_key)? {
            SidecarFile::Asset(s) if s.asset_id.as_str() == pair.kept => *s,
            _ => {
                return Err(Error::Rejected(format!("sidecar {kept_key} is not asset {}", pair.kept)));
            }
        };
        if absorb(&mut kept, &absorbed) {
            self.meta().put_sidecar(id, &kept_key, &kept.to_bytes())?;
        }
        self.meta()
            .put_sidecar(id, &absorbed_key, &stub_for(&kept, &absorbed).to_bytes())?;
        Ok(())
    }

    pub(crate) fn clear_merge_markers(&self, libraries: &[LibraryId]) -> Result<()> {
        for id in libraries {
            self.meta().delete_doc(&DocScope::Library(id.clone()), MERGING)?;
        }
        Ok(())
    }
}

//! Files that arrive over the network (design doc §30, OpenSpec `upload-api`).
//!
//! An upload is a staged file that arrives in pieces: its bytes go straight
//! into the library's staging folder (`fotela_store::UploadArea`), written
//! by the server's handlers through a [`Desk`], beside the writer. Once the
//! last byte is on disk the writer imports it with the import's own batches
//! ([`Instance::complete_upload`]), without a second copy. A Live Photo's
//! two halves carry one group key and are imported together.
//!
//! Nothing about an upload is an `Err` on the writer: an upload that cannot
//! be dealt with is an [`UploadOutcome`], a request that makes no sense is
//! `Error::Rejected`. Only a failure to write the truth is an `Err`, as for
//! any import.

mod sweep;
pub use sweep::SweepReport;

use crate::import::{HASH_MISMATCH, ImportSource};
use crate::{Error, FileOutcome, Instance, Result};
use fotela_index as index;
use fotela_media::{Class, Sniff};
use fotela_protocol::sidecar::{SIDECAR_VERSION, role};
use fotela_protocol::{
    AssetId, BlobEntry, ContentHash, EXTRACTOR_VERSION, LibraryDoc, LibraryId, Locator, Sidecar, SidecarFile, Source,
};
use fotela_store::UploadArea;
pub use fotela_store::{UploadEntry, UploadId, UploadState, UploadWrite};
use std::collections::HashSet;

/// The sources kind of an uploaded asset's sidecar.
pub const SOURCE_KIND: &str = "upload";

/// Receiving uploads beside the writer: cheap to clone, used from any thread.
#[derive(Clone)]
pub struct Desk {
    area: UploadArea,
    libraries: Vec<LibraryDoc>,
    external: HashSet<LibraryId>,
}

impl Desk {
    /// An internal library by slug; `Err(Rejected)` naming an external
    /// library, `Ok(None)` for no such slug.
    pub fn library(&self, slug: &str) -> Result<Option<LibraryDoc>> {
        match self.libraries.iter().find(|l| l.slug.as_str() == slug) {
            None => Ok(None),
            Some(doc) if self.external.contains(&doc.library_id) => Err(Error::Rejected(format!(
                "library {slug} is an external library: its files stay where they are, and nothing can be uploaded to it"
            ))),
            Some(doc) => Ok(Some(doc.clone())),
        }
    }

    pub fn create(&self, lib: &LibraryId, id: &UploadId, state: &UploadState) -> Result<()> {
        Ok(self.area.create(lib, id, state)?)
    }

    pub fn state(&self, lib: &LibraryId, id: &UploadId) -> Result<Option<UploadState>> {
        Ok(self.area.state(lib, id)?)
    }

    pub fn put_state(&self, lib: &LibraryId, id: &UploadId, state: &UploadState) -> Result<()> {
        Ok(self.area.put_state(lib, id, state)?)
    }

    pub fn open_append(&self, lib: &LibraryId, id: &UploadId, offset: u64) -> Result<Box<dyn UploadWrite>> {
        Ok(self.area.open_append(lib, id, offset)?)
    }

    pub fn remove(&self, lib: &LibraryId, id: &UploadId) -> Result<()> {
        Ok(self.area.remove(lib, id)?)
    }

    pub fn find(&self, id: &UploadId) -> Result<Option<(LibraryId, UploadState)>> {
        Ok(self.area.find(id)?)
    }

    pub fn free_space(&self, lib: &LibraryId) -> Result<Option<u64>> {
        Ok(self.area.free_space(lib)?)
    }
}

/// What became of an upload once its last byte arrived.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UploadOutcome {
    Imported {
        asset_id: String,
    },
    Duplicate {
        asset_id: String,
    },
    /// Waiting for the other half of its group.
    Held,
    /// Not a photo or video, empty, or purged content; with why.
    Skipped(String),
    /// The bytes do not match the stated hash; the upload was removed.
    HashMismatch,
    Failed(String),
}

impl UploadOutcome {
    /// The upload is finished with: its state file can go.
    fn settled(&self) -> bool {
        !matches!(self, UploadOutcome::Held | UploadOutcome::Failed(_))
    }
}

impl Instance {
    /// Taken before the instance moves to the writer, like `Viewer::beside`.
    pub fn upload_desk(&self) -> Desk {
        Desk {
            area: self.stores().upload_area(),
            libraries: self.libraries().to_vec(),
            external: self
                .libraries()
                .iter()
                .filter(|l| !self.blobs().capabilities(&l.library_id).writable)
                .map(|l| l.library_id.clone())
                .collect(),
        }
    }

    /// On the writer, once an upload's last byte is on disk and its state
    /// says so: import it alone, hold it for its partner, or import the pair.
    /// The stated hash is checked as it is imported.
    pub fn complete_upload(&self, lib: &LibraryId, id: &UploadId) -> Result<UploadOutcome> {
        self.writable()?;
        self.internal_library(lib)?;
        let area = self.stores().upload_area();
        let state = match area.state(lib, id) {
            Ok(Some(state)) => state,
            Ok(None) => return Ok(UploadOutcome::Failed("the upload is gone".into())),
            Err(e) => return Ok(UploadOutcome::Failed(format!("its state cannot be read: {e}"))),
        };
        if !state.complete {
            return Err(Error::Rejected(format!("upload {id} is not complete")));
        }
        let mut unit = vec![id.clone()];
        if state.parts == 2 && state.group.is_some() {
            match partner(&area, lib, id, &state) {
                Some(other) => unit.push(other),
                None => return Ok(UploadOutcome::Held),
            }
        }
        let outcomes = self.import_uploads(lib, vec![unit])?;
        Ok(outcomes
            .into_iter()
            .find(|(u, _)| u == id)
            .map(|(_, o)| o)
            .unwrap_or_else(|| UploadOutcome::Failed("the import said nothing about it".into())))
    }

    /// Import complete uploads in units (a pair is one unit); one outcome per
    /// upload, in order. The state file of every settled upload is removed
    /// once the batches' sidecars and index are written; a held or failed
    /// one keeps it.
    pub fn import_uploads(&self, lib: &LibraryId, units: Vec<Vec<UploadId>>) -> Result<Vec<(UploadId, UploadOutcome)>> {
        self.writable()?;
        let doc = self.internal_library(lib)?;
        let area = self.stores().upload_area();
        // Each upload in order: either an early answer or a place in `sources`.
        let mut slots: Vec<(UploadId, Option<UploadOutcome>)> = Vec::new();
        let mut sources: Vec<Vec<(ImportSource, u64)>> = Vec::new();
        for unit in units {
            let mut batch = Vec::new();
            for id in unit {
                match area.state(lib, &id) {
                    Ok(Some(state)) if state.complete => {
                        let len = state.offset;
                        batch.push((
                            ImportSource::Upload {
                                id: id.clone(),
                                state: Box::new(state),
                                area: area.clone(),
                            },
                            len,
                        ));
                        slots.push((id, None));
                    }
                    Ok(Some(_)) => slots.push((id, Some(UploadOutcome::Failed("the upload is not complete".into())))),
                    Ok(None) => slots.push((id, Some(UploadOutcome::Failed("the upload is gone".into())))),
                    Err(e) => slots.push((id, Some(UploadOutcome::Failed(format!("its state cannot be read: {e}"))))),
                }
            }
            if !batch.is_empty() {
                sources.push(batch);
            }
        }
        let mut files = self.import_sources(&doc, sources)?.into_iter();
        let mut out = Vec::new();
        for (id, early) in slots {
            let outcome = match early {
                Some(outcome) => outcome,
                None => match files.next() {
                    Some(file) => outcome_of(file.outcome, file.asset_id),
                    None => UploadOutcome::Failed("the import said nothing about it".into()),
                },
            };
            if outcome.settled() {
                // The bytes are at their final path or gone; the state is not
                // needed any more. Failing to remove it leaves work for the
                // sweep, never a wrong answer.
                let _ = area.remove(lib, &id);
            }
            out.push((id, outcome));
        }
        Ok(out)
    }

    /// A complete upload whose bytes are gone (moved by `commit`) while its
    /// content has no asset: a crash came between the commit and the
    /// sidecar. Gives that original, and its partner's when the pair went
    /// together, the sidecar the import would have written. `Ok(None)` when
    /// there was nothing to adopt; the state file is removed either way,
    /// unless an original could not be read.
    pub fn adopt_upload(&self, lib: &LibraryId, id: &UploadId) -> Result<Option<UploadOutcome>> {
        self.writable()?;
        self.internal_library(lib)?;
        let area = self.stores().upload_area();
        let state = match area.state(lib, id) {
            Ok(Some(state)) if state.complete => state,
            _ => return Ok(None),
        };
        let has_bytes = |u: &UploadId| area.list(lib).is_ok_and(|all| all.iter().any(|e| &e.id == u && e.has_bytes));
        if has_bytes(id) {
            return Ok(None);
        }
        let forget = |ids: &[&UploadId]| {
            for u in ids {
                let _ = area.remove(lib, u);
            }
        };
        let Some(hash) = state.hash.clone() else {
            forget(&[id]);
            return Ok(None);
        };
        let conn = self.index().conn();
        if index::find_blob(conn, lib, &hash)?.is_some() {
            forget(&[id]);
            return Ok(None);
        }
        // Its partner, when the pair was committed together.
        let other = if state.parts == 2 && state.group.is_some() {
            partner_without_bytes(&area, lib, id, &state, &has_bytes)
        } else {
            None
        };

        let search = |hash: &ContentHash, near: Option<&Locator>| self.stores().find_original(lib, hash, near);
        let other_hash = other
            .as_ref()
            .and_then(|(_, o)| o.hash.clone())
            .filter(|h| index::find_blob(conn, lib, h).ok().flatten().is_none());
        let (mut mine, mut theirs) = match (search(&hash, None), other_hash.as_ref().map(|h| search(h, None))) {
            (Ok(mine), None) => (mine, None),
            (Ok(mine), Some(Ok(theirs))) => (mine, theirs),
            (Err(e), _) | (_, Some(Err(e))) => {
                return Ok(Some(UploadOutcome::Failed(format!("the originals cannot be searched: {e}"))));
            }
        };
        // A Live Photo's video is named after its picture, not its hash.
        if let (None, Some(near)) = (&mine, &theirs) {
            mine = search(&hash, Some(near)).ok().flatten();
        }
        if let (Some(near), None, Some(h)) = (&mine, &theirs, &other_hash) {
            theirs = search(h, Some(near)).ok().flatten();
        }
        let mut halves: Vec<(Locator, UploadState)> = Vec::new();
        if let Some(loc) = mine {
            halves.push((loc, state.clone()));
        }
        if let (Some(loc), Some((_, other_state))) = (theirs, &other) {
            halves.push((loc, other_state.clone()));
        }
        if halves.is_empty() {
            forget(&[id]);
            return Ok(None);
        }

        // Each half's kind, facts and size.
        let mut read: Vec<(Locator, UploadState, fotela_media::Kind, fotela_protocol::Exif, u64)> = Vec::new();
        for (loc, half) in halves {
            let size = match self.blobs().stat(lib, &loc) {
                Ok(Some(stat)) => stat.len,
                Ok(None) => return Ok(Some(UploadOutcome::Failed(format!("{loc} is gone")))),
                Err(e) => return Ok(Some(UploadOutcome::Failed(format!("{loc} cannot be read: {e}")))),
            };
            let mut reader = match self.blobs().open(lib, &loc) {
                Ok(r) => r,
                Err(e) => return Ok(Some(UploadOutcome::Failed(format!("{loc} cannot be opened: {e}")))),
            };
            let kind = match fotela_media::sniff(&mut reader) {
                Ok(Sniff::Supported(kind)) => kind,
                _ => {
                    forget(&[id]);
                    return Ok(None);
                }
            };
            let exif = fotela_media::extract(&mut reader, &kind);
            read.push((loc, half, kind, exif, size));
        }
        // The still image is the primary; a lone half is its own primary.
        read.sort_by_key(|(_, _, kind, _, _)| kind.class != Class::Image);
        let primary_loc = read[0].0.clone();
        let exif = read[0].3.clone();
        let now = self.env.clock.now();
        let asset_id = AssetId::from_u128(self.env.new_id());
        let key = self.meta().sidecar_key(&primary_loc, &asset_id);
        let settled: Vec<UploadId> = std::iter::once(id.clone())
            .chain(other.as_ref().map(|(o, _)| o.clone()))
            .collect();
        if self.meta().get_sidecar(lib, &key)?.is_some() {
            forget(&settled.iter().collect::<Vec<_>>());
            return Ok(None);
        }
        let blobs = read
            .into_iter()
            .enumerate()
            .map(|(i, (locator, half, kind, _, size))| BlobEntry {
                role: if i == 0 { role::PRIMARY } else { role::LIVE_VIDEO }.to_owned(),
                content_hash: half.hash.clone().expect("found by its hash"),
                size,
                mime: kind.mime.to_owned(),
                locator,
                original_name: Some(half.name.clone()),
            })
            .collect();
        let asset = asset_id.to_string();
        let sidecar = Sidecar {
            v: SIDECAR_VERSION,
            asset_id,
            imported_at: now,
            extractor: EXTRACTOR_VERSION,
            blobs,
            exif,
            sources: vec![Source {
                kind: SOURCE_KIND.into(),
                at: now,
            }],
            extra: Default::default(),
        };
        self.meta().put_sidecar(lib, &key, &sidecar.to_bytes())?;
        let file = SidecarFile::Asset(Box::new(sidecar));
        self.index().tx(|conn| index::put_sidecar(conn, lib, &key, &file))?;
        forget(&settled.iter().collect::<Vec<_>>());
        Ok(Some(UploadOutcome::Imported { asset_id: asset }))
    }

    /// The document of an internal library, or `Rejected`.
    fn internal_library(&self, lib: &LibraryId) -> Result<LibraryDoc> {
        let doc = self
            .libraries()
            .iter()
            .find(|l| &l.library_id == lib)
            .cloned()
            .ok_or_else(|| Error::Rejected(format!("no library with the id {lib}")))?;
        if !self.blobs().capabilities(lib).writable {
            return Err(Error::Rejected(format!(
                "library {} is an external library: nothing can be uploaded to it",
                doc.slug
            )));
        }
        Ok(doc)
    }
}

fn outcome_of(outcome: FileOutcome, asset_id: Option<String>) -> UploadOutcome {
    match outcome {
        FileOutcome::Imported => UploadOutcome::Imported {
            asset_id: asset_id.unwrap_or_default(),
        },
        FileOutcome::Duplicate => UploadOutcome::Duplicate {
            asset_id: asset_id.unwrap_or_default(),
        },
        FileOutcome::Skipped(why) => UploadOutcome::Skipped(why),
        FileOutcome::Failed(why) if why == HASH_MISMATCH => UploadOutcome::HashMismatch,
        FileOutcome::Failed(why) => UploadOutcome::Failed(why),
    }
}

/// The other complete half of `id`'s group, with its bytes: same library,
/// same owner, same group key.
fn partner(area: &UploadArea, lib: &LibraryId, id: &UploadId, state: &UploadState) -> Option<UploadId> {
    let entries = area.list(lib).ok()?;
    entries
        .into_iter()
        .filter(|e| &e.id != id && e.has_bytes && e.has_state)
        .find(|e| {
            area.state(lib, &e.id).ok().flatten().is_some_and(|other| {
                other.complete && other.parts == 2 && other.group == state.group && other.owner == state.owner
            })
        })
        .map(|e| e.id)
}

/// The other half of `id`'s group whose bytes are gone too.
fn partner_without_bytes(
    area: &UploadArea,
    lib: &LibraryId,
    id: &UploadId,
    state: &UploadState,
    has_bytes: &dyn Fn(&UploadId) -> bool,
) -> Option<(UploadId, UploadState)> {
    let entries = area.list(lib).ok()?;
    entries
        .into_iter()
        .filter(|e| &e.id != id && e.has_state && !has_bytes(&e.id))
        .find_map(|e| {
            let other = area.state(lib, &e.id).ok().flatten()?;
            (other.complete && other.parts == 2 && other.group == state.group && other.owner == state.owner)
                .then_some((e.id, other))
        })
}

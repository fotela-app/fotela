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
use crate::ops::GroupItem;
use crate::rebuild::read_sidecar;
use crate::{Error, FileOutcome, Instance, Result, Tuning, Viewer};
use fotela_index as index;
use fotela_media::{Class, Sniff};
use fotela_protocol::journal::link_actor;
use fotela_protocol::sidecar::{SIDECAR_VERSION, role};
use fotela_protocol::{
    AssetId, BlobEntry, ContentHash, EXTRACTOR_VERSION, LibraryDoc, LibraryId, Locator, Op, Sidecar, SidecarFile, Source,
    Timestamp,
};
pub use fotela_store::Promised;
pub use fotela_store::{GuestMark, UploadEntry, UploadId, UploadState, UploadWrite};
use fotela_store::{Known, UploadArea};
use std::collections::{HashSet, VecDeque};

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

    /// `(free, total)` bytes of the disk the library's originals are on.
    pub fn space(&self, lib: &LibraryId) -> Result<Option<(u64, u64)>> {
        Ok(self.area.space(lib)?)
    }
}

/// Why a guest's file is turned away before any byte is stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuestRefusal {
    LinkFull,
    LinkTooBig,
    LowSpace,
}

impl std::fmt::Display for GuestRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            GuestRefusal::LinkFull => "this link has taken all the files it can",
            GuestRefusal::LinkTooBig => "this link has taken all the bytes it can",
            GuestRefusal::LowSpace => "there is not enough room for more files from guests",
        })
    }
}

impl Viewer {
    /// Whether a guest of the collect link may send one more file of `length`
    /// bytes (when known), judged from the index and the staged uploads, at `now_ms`.
    pub fn guest_room(
        &self,
        desk: &Desk,
        tuning: &Tuning,
        lib: &LibraryId,
        link_id: &str,
        length: Option<u64>,
        now_ms: i64,
    ) -> Result<std::result::Result<(), GuestRefusal>> {
        let ix = self.index.lock().unwrap();
        room(ix.conn(), &desk.area, tuning, lib, link_id, length, now_ms)
    }

    /// Room for a file of `bytes` among the originals that wait for their storage.
    pub fn promise(&self, lib: &LibraryId, bytes: u64) -> Result<Promised> {
        self.stores().promise(lib, bytes)?.ok_or(Error::StorageBehind)
    }
}

/// Whether a guest's staged upload has gone `guest_idle_ms` without a byte at `now_ms`. Then the
/// upload is over: it counts for nothing against the link or the disk floor, a guest cannot go on
/// with it, and the next sweep removes it. So an upload begun and left (or begun to hold a link's
/// room, or the disk floor) holds nothing for long, and one taken up again cannot slip past the
/// limits it was judged by when it began.
pub fn guest_upload_over(state: &UploadState, tuning: &Tuning, now_ms: i64) -> bool {
    // A complete upload is all there: it waits to be imported (or for the other half of a pair,
    // up to a day), and until it is in the index it counts whole.
    state.guest.is_some() && !state.complete && now_ms.saturating_sub(state.updated_ms) > tuning.guest_idle_ms as i64
}

fn room(
    conn: &rusqlite::Connection,
    area: &UploadArea,
    tuning: &Tuning,
    lib: &LibraryId,
    link_id: &str,
    length: Option<u64>,
    now_ms: i64,
) -> Result<std::result::Result<(), GuestRefusal>> {
    let (_, mut bytes) = index::collect_usage(conn, link_id)?;
    let mut files = index::collect_file_count(conn, link_id)?;
    // What guests of every link have yet to send: those bytes are spoken for.
    let mut coming = 0u64;
    for entry in area.list(lib)?.into_iter().filter(|e| e.has_state) {
        if let Ok(Some(state)) = area.state(lib, &entry.id)
            && let Some(guest) = &state.guest
        {
            if guest_upload_over(&state, tuning, now_ms) {
                continue;
            }
            let whole = state.length.unwrap_or(state.offset);
            coming = coming.saturating_add(whole.saturating_sub(state.offset));
            if guest.link_id == link_id {
                files += 1;
                bytes += whole;
            }
        }
    }
    let length = length.unwrap_or(0);
    if files >= tuning.guest_files_per_link {
        return Ok(Err(GuestRefusal::LinkFull));
    }
    if bytes.saturating_add(length) > tuning.guest_bytes_per_link {
        return Ok(Err(GuestRefusal::LinkTooBig));
    }
    if let Some(free) = area.free_space(lib)?
        && free.saturating_sub(coming).saturating_sub(length) < tuning.guest_floor_bytes
    {
        return Ok(Err(GuestRefusal::LowSpace));
    }
    Ok(Ok(()))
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
    /// A guest's upload through a link that is gone, off or ended; the word
    /// is `link_gone`, `link_off` or `link_ended`. Its bytes were removed.
    Refused(&'static str),
    /// A guest's upload of content the library already has and keeps to
    /// itself (in the trash, waiting, or through a reviewing link): nothing
    /// was recorded, and the answer names no asset.
    AlreadyThere,
}

impl UploadOutcome {
    /// The upload is finished with: its state file can go.
    fn settled(&self) -> bool {
        !matches!(self, UploadOutcome::Held | UploadOutcome::Failed(_))
    }
}

/// What became of uploads that were settled before the request that completed them asked: the
/// halves of a Live Photo can be complete together, and whichever is looked at first takes the
/// other with it. In memory only, as the request is. The newest [`SETTLED_AT_MOST`] are kept: a
/// half answered `held` long before is settled here too, and nobody asks about it again.
#[derive(Default)]
pub(crate) struct Settled(VecDeque<(UploadId, UploadOutcome)>);

/// Far more than the requests that can be waiting at once.
const SETTLED_AT_MOST: usize = 1024;

impl Settled {
    fn put(&mut self, id: &UploadId, outcome: UploadOutcome) {
        if self.0.len() == SETTLED_AT_MOST {
            self.0.pop_front();
        }
        self.0.push_back((id.clone(), outcome));
    }

    fn take(&mut self, id: &UploadId) -> Option<UploadOutcome> {
        let at = self.0.iter().rposition(|(u, _)| u == id)?;
        self.0.remove(at).map(|(_, outcome)| outcome)
    }
}

/// An upload of a batch: its id, its early answer, its guest's mark, and the queue its file is in
/// (`Some(true)`: a guest's, `Some(false)`: an account's; `None`: not batched).
type Slot = (UploadId, Option<UploadOutcome>, Option<GuestMark>, Option<bool>);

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
        self.changeable()?;
        self.internal_library(lib)?;
        let area = self.stores().upload_area();
        let state = match area.state(lib, id) {
            Ok(Some(state)) => state,
            // Settled with its other half, which was looked at first.
            Ok(None) => {
                return Ok((self.settled_uploads.borrow_mut().take(id))
                    .unwrap_or_else(|| UploadOutcome::Failed("the upload is gone".into())));
            }
            Err(e) => return Ok(UploadOutcome::Failed(format!("its state cannot be read: {e}"))),
        };
        if !state.complete {
            return Err(Error::Rejected(format!("upload {id} is not complete")));
        }
        let mut unit = vec![id.clone()];
        if state.parts == 2 && state.group.is_some() {
            loop {
                let Some((other, other_state)) = partner(&area, lib, id, &state) else {
                    return Ok(UploadOutcome::Held);
                };
                // Bytes that cannot be compared are the import's to report.
                if !area.same_bytes(lib, id, &other).unwrap_or(false) {
                    unit.push(other);
                    break;
                }
                // The same half once more: its client had no answer the first time.
                let repeat = earlier((id, &state), (&other, &other_state)).clone();
                if let Err(e) = area.remove(lib, &repeat) {
                    return Ok(UploadOutcome::Failed(format!(
                        "the same file sent before cannot be removed: {e}"
                    )));
                }
                if &repeat == id {
                    return Ok(UploadOutcome::Held);
                }
                self.settled_uploads.borrow_mut().put(&repeat, UploadOutcome::Held);
            }
        }
        let outcomes = self.import_uploads(lib, vec![unit])?;
        // This one is answered now.
        self.settled_uploads.borrow_mut().take(id);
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
        self.changeable()?;
        let doc = self.internal_library(lib)?;
        let area = self.stores().upload_area();
        // Each upload in order: either an early answer or a place in one of the two queues
        // (`Some(true)`: a guest's, `Some(false)`: an account's), filled in once its unit's is known.
        let mut slots: Vec<Slot> = Vec::new();
        // An account's uploads and a guest's go in separate imports: only an
        // account's upload takes its content out of the trash.
        let mut sources: Vec<Vec<(ImportSource, u64)>> = Vec::new();
        let mut guest_sources: Vec<Vec<(ImportSource, u64)>> = Vec::new();
        for unit in units {
            let mut batch = Vec::new();
            let mut batched: Vec<usize> = Vec::new();
            let mut a_guests = false;
            for id in unit {
                match area.state(lib, &id) {
                    Ok(Some(state)) if state.complete => {
                        if let Some(mark) = &state.guest
                            && let Some(word) = self.guest_link_refusal(lib, mark)
                        {
                            let _ = area.remove(lib, &id);
                            slots.push((id, Some(UploadOutcome::Refused(word)), None, None));
                            continue;
                        }
                        let len = state.offset;
                        let guest = state.guest.clone();
                        batch.push((
                            ImportSource::Upload {
                                id: id.clone(),
                                state: Box::new(state),
                                area: area.clone(),
                            },
                            len,
                        ));
                        a_guests |= guest.is_some();
                        batched.push(slots.len());
                        slots.push((id, None, guest, None));
                    }
                    Ok(Some(_)) => slots.push((
                        id,
                        Some(UploadOutcome::Failed("the upload is not complete".into())),
                        None,
                        None,
                    )),
                    Ok(None) => slots.push((id, Some(UploadOutcome::Failed("the upload is gone".into())), None, None)),
                    Err(e) => slots.push((
                        id,
                        Some(UploadOutcome::Failed(format!("its state cannot be read: {e}"))),
                        None,
                        None,
                    )),
                }
            }
            if !batch.is_empty() {
                // The halves of a unit have one owner: all a guest's, or none. Judged by the halves
                // batched, not by one that was answered early.
                for &at in &batched {
                    slots[at].3 = Some(a_guests);
                }
                if a_guests {
                    guest_sources.push(batch);
                } else {
                    sources.push(batch);
                }
            }
        }
        let mut files = self.import_sources(&doc, sources, true)?.into_iter();
        let mut guest_files = self.import_sources(&doc, guest_sources, false)?.into_iter();
        let mut out = Vec::new();
        let mut recorded: HashSet<String> = HashSet::new();
        for (id, early, guest, queue) in slots {
            // Only an upload that was batched takes a file of its queue.
            let next = match (&early, queue) {
                (None, Some(true)) => guest_files.next(),
                (None, Some(false)) => files.next(),
                _ => None,
            };
            let mut outcome = match early {
                Some(outcome) => outcome,
                None => match next {
                    Some(file) => outcome_of(file.outcome, file.asset_id),
                    None => UploadOutcome::Failed("the import said nothing about it".into()),
                },
            };
            // A guest's upload is recorded as the link's before its state goes.
            // The two halves of a Live Photo are one asset, recorded once.
            if let Some(mark) = &guest
                && let UploadOutcome::Imported { asset_id } | UploadOutcome::Duplicate { asset_id } = &outcome
                && recorded.insert(asset_id.clone())
            {
                crate::failpoint::hit("guest.imported");
                outcome = self.record_guest(&doc, mark, outcome)?;
            }
            if outcome.settled() {
                // The bytes are at their final path or gone; the state is not
                // needed any more. Failing to remove it leaves work for the
                // sweep, never a wrong answer.
                let _ = area.remove(lib, &id);
                self.settled_uploads.borrow_mut().put(&id, outcome.clone());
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
        self.changeable()?;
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
        if let Some(blob) = index::find_blob(conn, lib, &hash)? {
            // A guest's upload whose import was recorded as an asset but not as
            // the link's: a crash between the two. Only an asset made since the
            // upload began is the guest's; what the library had is not. The
            // asset's time has second precision, so the comparison does too.
            let mut outcome = None;
            if let Some(mark) = &state.guest
                && let Some(detail) = index::asset_detail(conn, lib, &blob.asset_id)?
                && detail.guest_name.is_none()
                && !detail.waiting
                && Timestamp::parse(&detail.imported_at).is_some_and(|at| at.unix_seconds() >= state.created_ms.div_euclid(1000))
            {
                let doc = self.internal_library(lib)?;
                let imported = UploadOutcome::Imported {
                    asset_id: blob.asset_id.clone(),
                };
                outcome = Some(self.record_guest(&doc, mark, imported)?);
            }
            match outcome {
                // Not recorded: the state stays for the next sweep to try again.
                Some(UploadOutcome::Failed(why)) => return Ok(Some(UploadOutcome::Failed(why))),
                other => {
                    forget(&[id]);
                    return Ok(other);
                }
            }
        }
        // Its partner, when the pair was committed together.
        let other = if state.parts == 2 && state.group.is_some() {
            partner_without_bytes(&area, lib, id, &state, &has_bytes)
        } else {
            None
        };

        let search = |hash: &ContentHash, near: Option<&Locator>| -> Result<Option<Locator>> {
            let purged = index::times_purged(conn, lib, hash)?;
            Ok(self.stores().find_original(lib, hash, purged, near)?)
        };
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
            // Here, as nothing moves that no sidecar names.
            let size = match self.stores().known(lib, &loc) {
                Ok(Known::Here(len)) => len,
                Ok(_) => return Ok(Some(UploadOutcome::Failed(format!("{loc} is gone")))),
                Err(e) => return Ok(Some(UploadOutcome::Failed(format!("{loc} cannot be read: {e}")))),
            };
            let mut reader = match self.stores().open_here(lib, &loc) {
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
        let key = self.meta().sidecar_key(lib, &primary_loc, &asset_id)?;
        let settled: Vec<UploadId> = std::iter::once(id.clone())
            .chain(other.as_ref().map(|(o, _)| o.clone()))
            .collect();
        if read_sidecar(self.meta(), lib, &key)?.is_some() {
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
        let mut outcome = UploadOutcome::Imported { asset_id: asset };
        if let Some(mark) = &state.guest {
            let doc = self.internal_library(lib)?;
            crate::failpoint::hit("guest.imported");
            outcome = self.record_guest(&doc, mark, outcome)?;
            if matches!(outcome, UploadOutcome::Failed(_)) {
                // The asset is there without the link's record; the state stays,
                // and the next sweep finishes it as it finishes a crash.
                return Ok(Some(outcome));
            }
        }
        forget(&settled.iter().collect::<Vec<_>>());
        Ok(Some(outcome))
    }

    /// Whether a guest's upload may still be taken: the link as the index has
    /// it now. `None` when it may.
    fn guest_link_refusal(&self, lib: &LibraryId, mark: &GuestMark) -> Option<&'static str> {
        let row = match index::collect_link(self.index().conn(), &mark.link_id) {
            Ok(Some(row)) if !row.removed && &row.library_id == lib => row,
            _ => return Some("link_gone"),
        };
        if !row.on {
            return Some("link_off");
        }
        if let Some(ends) = &row.ends {
            // A time that cannot be read is an end that has passed.
            let now = self.env.clock.now();
            if Timestamp::parse(ends).is_none_or(|ends| ends < now) {
                return Some("link_ended");
            }
        }
        None
    }

    /// An import's `Imported` or `Duplicate` of a guest's upload, recorded
    /// through the journal as the link's doing. A rejected item is `Failed`,
    /// never an `Err`; only a failure to write the truth is.
    fn record_guest(&self, doc: &LibraryDoc, mark: &GuestMark, outcome: UploadOutcome) -> Result<UploadOutcome> {
        let link = match index::collect_link(self.index().conn(), &mark.link_id)? {
            Some(link) if link.library_id == doc.library_id => link,
            _ => return Ok(UploadOutcome::Refused("link_gone")),
        };
        // The writer checked the link just before the import; it can have
        // changed only when a sweep finishes an import a crash cut short. A
        // file already imported is then still the guest's, and waits: it never
        // becomes an ordinary photo of the library.
        let refused = self.guest_link_refusal(&doc.library_id, mark);
        let review = link.review || refused.is_some();
        if let (Some(word), UploadOutcome::Duplicate { .. }) = (refused, &outcome) {
            return Ok(UploadOutcome::Refused(word));
        }
        let actor = link_actor(&mark.link_id);
        let item = |op| GroupItem {
            op,
            op_id: None,
            actor: actor.clone(),
        };
        let (asset_id, mut items) = match &outcome {
            UploadOutcome::Imported { asset_id } => (
                asset_id.clone(),
                vec![item(Op::AssetGuest {
                    asset_id: asset_id.clone(),
                    album_id: link.album_id.clone(),
                    link_id: mark.link_id.clone(),
                    guest_id: mark.guest_id.clone(),
                    name: mark.name.clone(),
                    waiting: review,
                })],
            ),
            UploadOutcome::Duplicate { asset_id } => {
                let conn = self.index().conn();
                let kept_back = index::trashed_among(conn, &doc.library_id, std::slice::from_ref(asset_id))?
                    .iter()
                    .any(|a| a == asset_id)
                    || index::asset_waiting(conn, asset_id)?;
                if kept_back || review {
                    return Ok(UploadOutcome::AlreadyThere);
                }
                (asset_id.clone(), Vec::new())
            }
            _ => return Ok(outcome),
        };
        if !review {
            items.push(item(Op::AlbumAdd {
                album_id: link.album_id.clone(),
                assets: vec![asset_id.clone()],
            }));
        }
        for result in self.submit_group(doc.slug.as_str(), items)? {
            if let Err(why) = result {
                return Ok(UploadOutcome::Failed(format!("the link's record was refused: {why}")));
            }
        }
        Ok(outcome)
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

/// Of two uploads of the same half, the one begun first: its client gave it up
/// and sent the other, so that one is kept.
fn earlier<'a>(one: (&'a UploadId, &UploadState), other: (&'a UploadId, &UploadState)) -> &'a UploadId {
    if (one.1.created_ms, one.0) < (other.1.created_ms, other.0) {
        one.0
    } else {
        other.0
    }
}

/// The other complete half of `id`'s group, with its bytes: same library,
/// same owner, same group key. It may be the same file sent twice.
fn partner(area: &UploadArea, lib: &LibraryId, id: &UploadId, state: &UploadState) -> Option<(UploadId, UploadState)> {
    let entries = area.list(lib).ok()?;
    entries
        .into_iter()
        .filter(|e| &e.id != id && e.has_bytes && e.has_state)
        .find_map(|e| {
            let other = area.state(lib, &e.id).ok().flatten()?;
            (other.complete && other.parts == 2 && other.group == state.group && other.owner == state.owner)
                .then_some((e.id, other))
        })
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

//! Putting back originals and sidecars that fotela's own libraries have lost,
//! out of the backups (OpenSpec `backup-details-and-restore`, D11 to D15).
//!
//! First a look ([`look`]), which changes nothing. What should be there is told
//! by the backups' lists of files, from the newest complete backup on, as a
//! copy that skips what exists does; the index adds what no backup has. So a
//! photo whose sidecar was lost is found also when the index was rebuilt since
//! and has forgotten it. Then [`Look::put_back`] brings the files out in small
//! batches, beside the writer, and hands each batch to one writer job, which
//! checks once more that the file is still wanted and still wrong.
//!
//! Only bytes with the hash the sidecar asks for are put back. A damaged
//! original is backed up as it is, so the newest backup may hold the damage: a
//! file that comes out wrong is looked for in the next older one. Nothing
//! purged comes back, no sidecar that is there is replaced, and an external
//! library is never looked at.
//!
//! Sidecars the index has forgotten come back all in one writer job, which
//! then builds the index again: what was decided about those photos is in the
//! journal, and the rebuild had skipped it. A sidecar no backup has is made
//! again from its photo: under its old id while the index knows it, else as
//! `repair --adopt-orphans` does.
//!
//! Where the originals are in a storage, the look lists it once and asks it for each that is not
//! there as it should be. One that is put back goes into the data directory with a delete note
//! before it, and the mover does the rest; so no more come back at a time than may wait for the
//! storage. A backup that has a list has its originals as copies beside restic's files, which are
//! read where they lie.

use super::originals::Desk;
use super::{Listed, Shared, Target, lists, tool_error};
use crate::instance::RETURNING;
use crate::repair::{Orphan, examine};
use crate::{Error, Instance, Result, Writer, failpoint};
use fotela_index as index;
use fotela_protocol::sidecar::{SIDECAR_VERSION, role};
use fotela_protocol::{
    AssetId, BlobEntry, ContentHash, CopyState, EXTRACTOR_VERSION, Exif, LibraryDoc, LibraryId, Locator, Sidecar, SidecarFile,
    SidecarKey, Source, Stub, Timestamp,
};
use fotela_store::backup::{Candidate, Copies, PutBackSource, Repo, Scratch, ToolError};
use fotela_store::{DocScope, Promised, Staged, StoreError, Stores, Waits};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

/// At most this many files, or about this many bytes, come out at a time.
const BATCH_FILES: usize = 64;
const BATCH_BYTES: u64 = 256 << 20;

/// Sidecars put back in one writer job.
const BATCH_SIDECARS: usize = 64;

/// Sidecars read at a time; restic is given each by name.
const READ_FILES: usize = 200;

/// Above this many sidecars restic is given the libraries' whole folders of them, once.
const READ_WHOLE: usize = 1000;

/// Originals a storage is asked for at a time, and those that are read from it.
const ASKED_AT_ONCE: usize = 8;
const READ_AT_ONCE: usize = 4;

/// Without room among the originals that wait for the storage: so many pauses until one that is
/// away is given up, and until one of which nothing is known but that nothing moves.
const PAUSES_AWAY: u32 = 5;
const PAUSES_STILL: u32 = 60;
/// Between two looks whether there is room.
const LOOK_FOR_ROOM: Duration = Duration::from_millis(500);

const IN_NO_BACKUP: &str = "in no backup";

struct Library {
    id: LibraryId,
    slug: String,
    blobs: Vec<index::LibraryBlob>,
    aliases: Vec<(String, SidecarKey)>,
    purged: HashSet<String>,
}

#[derive(Clone)]
enum What {
    /// `forgotten`: the index does not know it; its sidecar comes back after it.
    Original {
        locator: Locator,
        hash: ContentHash,
        forgotten: bool,
    },
    /// One the index knows.
    Sidecar { key: SidecarKey, asset_id: String },
}

#[derive(Clone)]
struct Wanted {
    library: LibraryId,
    slug: String,
    what: What,
    size: Option<u64>,
    at: Candidate,
    wrong: &'static str,
    /// The newest backup that may have it, by its place in the list.
    first: Option<usize>,
    /// A sidecar in no backup that can be made again from the index and the photo.
    remade: bool,
    /// Its copy beside restic's files was read and is not it: the older backups have the same one.
    copy_is_wrong: bool,
}

impl Wanted {
    fn is_original(&self) -> bool {
        matches!(self.what, What::Original { .. })
    }
}

/// A sidecar a backup has and neither the data directory nor the index has.
struct Forgotten {
    library: LibraryId,
    slug: String,
    key: SidecarKey,
    at: Candidate,
    bytes: Vec<u8>,
    file: SidecarFile,
    /// The backup it was read from.
    from: usize,
    /// Its originals are there or in a backup.
    whole: bool,
}

/// An original no sidecar names, here or in a backup.
struct Loose {
    library: LibraryId,
    slug: String,
    at: Candidate,
    orphan: Orphan,
}

/// A file a look found missing or damaged.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Lost {
    /// The library's slug.
    pub library: String,
    /// Its place in the data directory.
    pub file: String,
    /// `missing` or `damaged`; `unlisted` for a photo whose metadata is gone everywhere.
    pub wrong: &'static str,
    /// When the backup was made that seems to have it; absent when none does.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub backup: Option<String>,
    /// Its metadata can be made again: `kept`, with all that was decided about
    /// the photo, or `bare`, without.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remade: Option<&'static str>,
}

/// What a look found; [`Look::put_back`] acts on it.
pub struct Look {
    wanted: Vec<Wanted>,
    forgotten: Vec<Forgotten>,
    loose: Vec<Loose>,
    again: usize,
    backups: Vec<Listed>,
    /// Those of the backups, by their place in the list, that have their originals as copies.
    beside: BTreeSet<usize>,
    source: PutBackSource,
    scratch: PathBuf,
    pause: Duration,
}

/// How a putting-back ended.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct PutBack {
    pub done: u64,
    /// Of those, photos that came back without what was decided about them.
    pub bare: u64,
    /// What is still missing or damaged, each with why.
    pub left: Vec<Left>,
    /// Why it ended before everything was tried. The look has the rest, and can be put back again.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ended: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Left {
    pub library: String,
    pub file: String,
    pub why: String,
}

fn rejected(e: impl std::fmt::Display) -> Error {
    Error::Rejected(e.to_string())
}

fn stopped() -> Error {
    Error::Environment("stopped".into())
}

/// A job on the writer thread none of whose failures stops it.
fn on_writer<T: Send + 'static>(writer: &Writer, work: impl FnOnce(&Instance) -> Result<T> + Send + 'static) -> Result<T> {
    writer.run(move |inst| {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| work(inst)))
            .unwrap_or_else(|_| Err(rejected("an unexpected error; see what the server printed")))
            .map_err(rejected)
    })
}

impl Instance {
    fn own_libraries(&self) -> impl Iterator<Item = &LibraryDoc> {
        self.libraries().iter().filter(|l| l.external_root.is_none())
    }

    /// What the index says each of fotela's own libraries has.
    fn put_back_rows(&self) -> Result<Vec<Library>> {
        let conn = self.index().conn();
        self.own_libraries()
            .map(|lib| {
                Ok(Library {
                    id: lib.library_id.clone(),
                    slug: lib.slug.to_string(),
                    blobs: index::library_blobs(conn, &lib.library_id)?,
                    aliases: index::library_aliases(conn, &lib.library_id)?,
                    purged: index::purged_hashes(conn, &lib.library_id)?.into_iter().collect(),
                })
            })
            .collect()
    }

    /// One file put back at its place, on the writer thread. `Ok(false)`: it is
    /// not wanted any more, or is not wrong any more.
    fn put_one(&self, wanted: &Wanted, found: Found) -> Result<bool> {
        let (lib, conn) = (&wanted.library, self.index().conn());
        match (&wanted.what, found) {
            (
                What::Original {
                    locator,
                    hash,
                    forgotten,
                },
                Found::Original(staged),
            ) => {
                let row = index::find_blob(conn, lib, hash)?;
                let due = match forgotten {
                    false => row.is_some_and(|row| &row.locator == locator),
                    // Nothing the index knows of may be at its place either.
                    true => row.is_none() && !index::locator_known(conn, lib, locator)?,
                };
                if !due || index::is_purged(conn, lib, hash)? {
                    return Ok(false);
                }
                // Missing, of another size, or known from a full look to have other bytes.
                self.blobs().restore(lib, staged, locator)?;
                self.blobs().sync_dirs(lib)?;
                Ok(true)
            }
            (What::Sidecar { key, asset_id }, Found::Sidecar(bytes)) => {
                if self.meta().get_sidecar(lib, key)?.is_some() {
                    return Ok(false);
                }
                let file = SidecarFile::parse(&bytes).map_err(rejected)?;
                let known = match &file {
                    SidecarFile::Asset(_) => {
                        index::asset_files(conn, lib, asset_id)?.is_some_and(|a| &a.asset_id == asset_id && &a.sidecar_key == key)
                    }
                    SidecarFile::Stub(_) => index::library_aliases(conn, lib)?
                        .iter()
                        .any(|(id, k)| id == asset_id && k == key),
                };
                if !known {
                    return Ok(false);
                }
                self.put_known(lib, key, &bytes, &file)?;
                Ok(true)
            }
            _ => unreachable!("a file comes out as what it was wanted as"),
        }
    }

    fn put_known(&self, lib: &LibraryId, key: &SidecarKey, bytes: &[u8], file: &SidecarFile) -> Result<()> {
        self.meta().put_sidecar(lib, key, bytes)?;
        self.index().tx(|conn| index::put_sidecar(conn, lib, key, file))?;
        Ok(())
    }

    /// The original [`Instance::remake`] wants read; none for a merged asset or an unknown one.
    fn photo_of(&self, lib: &LibraryId, asset_id: &str) -> Result<Option<Locator>> {
        let conn = self.index().conn();
        let (Some(files), Some(row)) = (
            index::asset_files(conn, lib, asset_id)?,
            index::asset_detail(conn, lib, asset_id)?,
        ) else {
            return Ok(None);
        };
        let primary = row.files.iter().find(|f| f.role == role::PRIMARY);
        let at = primary.and_then(|p| files.blobs.iter().find(|(hash, _)| hash.as_str() == p.content_hash));
        Ok(at.filter(|_| files.asset_id == asset_id).map(|(_, locator)| locator.clone()))
    }

    /// The sidecar of an asset the index knows, made again from its rows and
    /// its photo: the same id, so what was decided about it stays. `read_now`:
    /// what the photo says of itself, read beside the writer.
    fn remake(&self, lib: &LibraryId, key: &SidecarKey, asset_id: &str, read_now: Option<(String, Exif)>) -> Result<bool> {
        let conn = self.index().conn();
        if self.meta().get_sidecar(lib, key)?.is_some() {
            return Ok(false);
        }
        let id = AssetId::parse(asset_id).map_err(rejected)?;
        let Some(files) = index::asset_files(conn, lib, asset_id)? else {
            return Ok(false);
        };
        let file = if files.asset_id != asset_id {
            SidecarFile::Stub(Stub {
                v: SIDECAR_VERSION,
                asset_id: id,
                merged_into: AssetId::parse(&files.asset_id).map_err(rejected)?,
            })
        } else {
            let Some(row) = index::asset_detail(conn, lib, asset_id)? else {
                return Ok(false);
            };
            let mut blobs = Vec::new();
            for f in row.files {
                let (hash, locator) = (files.blobs.iter())
                    .find(|(hash, _)| hash.as_str() == f.content_hash)
                    .cloned()
                    .ok_or_else(|| rejected("the index does not agree with itself"))?;
                if !self.has_length(lib, &locator, f.size)? {
                    return Err(rejected("its photo is missing or damaged"));
                }
                blobs.push(BlobEntry {
                    role: f.role,
                    content_hash: hash,
                    size: f.size,
                    mime: f.mime,
                    locator,
                    original_name: f.original_name,
                });
            }
            if !blobs.iter().any(|b| b.role == role::PRIMARY) {
                return Err(rejected("its photo is not known"));
            }
            let Some(mut exif) = index::sidecar_facts(conn, asset_id)? else {
                return Ok(false);
            };
            // The facts stay as they were, also where this version reads the photo otherwise: such
            // a sidecar says the first extractor wrote it, and `reextract` then decides.
            if let (Some(gps), Some((_, now))) = (&mut exif.gps, &read_now)
                && let Some(now) = now.gps
                && (now.lat, now.lon) == (gps.lat, gps.lon)
            {
                gps.alt = now.alt;
            }
            let extractor = match read_now {
                Some((_, now)) if now == exif => EXTRACTOR_VERSION,
                _ => 1,
            };
            SidecarFile::Asset(Box::new(Sidecar {
                v: SIDECAR_VERSION,
                asset_id: id,
                imported_at: Timestamp::parse(&row.imported_at).ok_or_else(|| rejected("its import time cannot be read"))?,
                extractor,
                exif,
                blobs,
                sources: vec![Source {
                    kind: "adopt".into(),
                    at: self.env.clock.now(),
                }],
                extra: Default::default(),
            }))
        };
        let bytes = match &file {
            SidecarFile::Asset(sidecar) => sidecar.to_bytes(),
            SidecarFile::Stub(stub) => stub.to_bytes(),
        };
        self.put_known(lib, key, &bytes, &file)?;
        Ok(true)
    }

    /// Some of the sidecars the index does not know, assets before stubs.
    /// Their rows are not written: [`Instance::refresh_returned`] follows the
    /// last of them, as only the journal says what was decided about them.
    /// `coming`: the assets put back so far.
    fn put_forgotten(&self, files: &[Forgotten], coming: &mut HashSet<AssetId>) -> Result<Vec<Outcome>> {
        let mut out = Vec::new();
        let mut marked: HashSet<&LibraryId> = HashSet::new();
        for f in files {
            let mut due = self.forgotten_is_due(f, coming).map_err(|e| e.to_string());
            if due == Ok(true) {
                if marked.insert(&f.library) {
                    self.mark_returning(&f.library)?;
                }
                match self.meta().put_sidecar(&f.library, &f.key, &f.bytes) {
                    Ok(()) => {
                        coming.insert(f.file.asset_id().clone());
                    }
                    Err(e) => due = Err(e.to_string()),
                }
            }
            out.push(due);
        }
        Ok(out)
    }

    fn forgotten_is_due(&self, f: &Forgotten, coming: &HashSet<AssetId>) -> Result<bool> {
        let (lib, conn) = (&f.library, self.index().conn());
        if self.meta().get_sidecar(lib, &f.key)?.is_some() {
            return Ok(false);
        }
        let sidecar = match &f.file {
            SidecarFile::Stub(stub) => {
                let into = &stub.merged_into;
                return Ok(coming.contains(into) || index::asset_files(conn, lib, into.as_str())?.is_some());
            }
            SidecarFile::Asset(sidecar) => sidecar,
        };
        for blob in &sidecar.blobs {
            if index::is_purged(conn, lib, &blob.content_hash)? || index::find_blob(conn, lib, &blob.content_hash)?.is_some() {
                return Ok(false);
            }
            if !self.has_length(lib, &blob.locator, blob.size)? {
                return Err(rejected("its photo is missing or damaged"));
            }
        }
        Ok(true)
    }

    fn mark_returning(&self, lib: &LibraryId) -> Result<()> {
        let now = self.env.clock.now().to_string();
        Ok(self
            .meta()
            .put_doc(&DocScope::Library(lib.clone()), RETURNING, now.as_bytes())?)
    }

    fn refresh_returned(&self) -> Result<()> {
        self.refresh_index()?;
        self.unmark_returning()
    }

    fn unmark_returning(&self) -> Result<()> {
        for lib in self.libraries() {
            self.meta()
                .delete_doc(&DocScope::Library(lib.library_id.clone()), RETURNING)?;
        }
        Ok(())
    }
}

enum Found {
    Original(Staged),
    Sidecar(Vec<u8>),
}

/// Compare what the backups and the index say there should be with what is
/// there. With `full` every original is read. Changes nothing. Blocks; not on
/// the writer thread, which only answers two short questions. `progress` is
/// told files: looked at, of how many.
pub fn look(
    writer: &Writer,
    target: &Target,
    full: bool,
    progress: &(dyn Fn(u64, u64) + Sync),
    stop: &AtomicBool,
) -> Result<Look> {
    let (source, ids, scratch, pause) = on_writer(writer, |inst| {
        inst.writable()?;
        let ids: Vec<LibraryId> = inst.own_libraries().map(|l| l.library_id.clone()).collect();
        let pause = Duration::from_millis(inst.tuning().originals_pause_ms);
        Ok((inst.stores().put_back_source()?, ids, inst.cache_dir.join("db"), pause))
    })?;
    // The originals first, the rows after: an import in between is then in
    // the rows and is not taken for a photo without metadata.
    let mut there: HashMap<LibraryId, Vec<Locator>> = HashMap::new();
    let mut lengths: Lengths = HashMap::new();
    for id in &ids {
        let listed = if source.stores().has_storage(id) {
            let found = patiently(pause, stop, || Ok(source.stores().lengths(id)?))?;
            let mut listed: Vec<Locator> = found.keys().cloned().collect();
            listed.sort();
            lengths.insert(id.clone(), found);
            listed
        } else {
            source.blobs().list(id)?.collect::<std::result::Result<_, _>>()?
        };
        there.insert(id.clone(), listed);
    }
    let check = Check {
        source: &source,
        lengths,
        full,
        pause,
        stop,
    };
    // After the list: an upload settled since then is in the rows.
    let mut uploading: HashMap<LibraryId, HashSet<ContentHash>> = HashMap::new();
    for id in &ids {
        uploading.insert(id.clone(), source.uploading(id)?);
    }
    let libraries = on_writer(writer, |inst| {
        // Sidecars came back and the index could not be built again then.
        if inst.returning()? {
            inst.refresh_returned()?;
        }
        inst.put_back_rows()
    })?;

    let total = libraries.iter().map(|l| l.blobs.len() as u64).sum();
    let done = AtomicU64::new(0);
    let looked = || progress(done.fetch_add(1, Ordering::SeqCst) + 1, total);
    let mut wanted = Vec::new();
    for lib in &libraries {
        let mut sidecars: BTreeMap<&str, &SidecarKey> = lib.aliases.iter().map(|(id, key)| (id.as_str(), key)).collect();
        let sought: Vec<Sought> = (lib.blobs.iter())
            .map(|blob| Sought {
                library: &lib.id,
                locator: &blob.locator,
                size: blob.size,
                hash: &blob.content_hash,
            })
            .collect();
        for (blob, wrong) in lib.blobs.iter().zip(check.all(&sought, &looked)?) {
            sidecars.insert(&blob.asset_id, &blob.sidecar_key);
            if let Some(wrong) = wrong {
                wanted.push(Wanted {
                    library: lib.id.clone(),
                    slug: lib.slug.clone(),
                    at: source.original(&lib.id, &blob.locator)?,
                    what: What::Original {
                        locator: blob.locator.clone(),
                        hash: blob.content_hash.clone(),
                        forgotten: false,
                    },
                    size: Some(blob.size),
                    wrong,
                    first: None,
                    remade: false,
                    copy_is_wrong: false,
                });
            }
        }
        for (asset_id, key) in sidecars {
            if !source.has_sidecar(&lib.id, key)? {
                wanted.push(Wanted {
                    library: lib.id.clone(),
                    slug: lib.slug.clone(),
                    at: source.sidecar(&lib.id, key)?,
                    what: What::Sidecar {
                        key: key.clone(),
                        asset_id: asset_id.to_owned(),
                    },
                    size: None,
                    wrong: "missing",
                    first: None,
                    remade: false,
                    copy_is_wrong: false,
                });
            }
        }
    }

    let repo = target.look_only()?;
    let backups = target.backups()?;
    let trouble = |e| tool_error(&target.doc.dir, e);
    // What the index does not know: told by the backups' lists alone.
    let mut seeker = Seeker::new(&source, &libraries, &there)?;
    let newest_complete = backups.iter().position(|b| b.complete).unwrap_or(usize::MAX);
    let room = Scratch::new(&scratch)?;
    for (n, backup) in backups.iter().enumerate() {
        // What was gone before the newest complete one is gone with someone's
        // consent; a photo that is still here is asked about further back.
        let only_loose = n > newest_complete;
        if only_loose && !seeker.any_loose() {
            break;
        }
        let Some(snapshot) = files_of(backup) else { continue };
        let listed = source.sidecars_in(&repo, snapshot, &ids, stop).map_err(trouble)?;
        let new = seeker.unknown(listed, only_loose)?;
        let whole = new.len() > READ_WHOLE;
        if whole {
            let folders: Vec<Candidate> = ids
                .iter()
                .map(|id| source.all_sidecars(id))
                .collect::<std::result::Result<_, _>>()?;
            let names: Vec<&Candidate> = folders.iter().collect();
            bring(&source, &repo, snapshot, &names, &room, stop).map_err(trouble)?;
        }
        for part in new.chunks(READ_FILES) {
            if stop.load(Ordering::SeqCst) {
                return Err(stopped());
            }
            if !whole {
                let names: Vec<&Candidate> = part.iter().map(|(_, _, at)| at).collect();
                bring(&source, &repo, snapshot, &names, &room, stop).map_err(trouble)?;
            }
            for (id, key, at) in part {
                seeker.read(id, key, at, source.read(id, at, &room)?, n);
            }
        }
    }
    let (mut forgotten, again, unread) = seeker.sorted_out();
    wanted.extend(unread);
    for f in &forgotten {
        let SidecarFile::Asset(sidecar) = &f.file else { continue };
        let sought: Vec<Sought> = (sidecar.blobs.iter())
            .map(|blob| Sought {
                library: &f.library,
                locator: &blob.locator,
                size: blob.size,
                hash: &blob.content_hash,
            })
            .collect();
        for (blob, wrong) in sidecar.blobs.iter().zip(check.all(&sought, &|| {})?) {
            if let Some(wrong) = wrong {
                wanted.push(Wanted {
                    library: f.library.clone(),
                    slug: f.slug.clone(),
                    at: source.original(&f.library, &blob.locator)?,
                    what: What::Original {
                        locator: blob.locator.clone(),
                        hash: blob.content_hash.clone(),
                        forgotten: true,
                    },
                    size: Some(blob.size),
                    wrong,
                    first: None,
                    remade: false,
                    copy_is_wrong: false,
                });
            }
        }
    }

    let copies = target.copies();
    let has_copies = Copies::is_there(target.dir())?;
    let mut beside = BTreeSet::new();
    for (n, backup) in backups.iter().enumerate() {
        // Where the folder has copies, an older backup is asked for its list also then: putting
        // back goes on to it when what a newer one holds is damaged.
        if wanted.iter().all(|w| w.first.is_some()) && !(has_copies && wanted.iter().any(Wanted::is_original)) {
            break;
        }
        let cut = part_of(backup, "cut").filter(|_| has_copies);
        let list = match cut.map(|cut| lists::list(&repo, cut, stop)) {
            // One that cannot be read says of no original that it is there.
            None | Some(Err(ToolError::Failed { .. })) => None,
            Some(list) => list.map_err(trouble)?,
        };
        if let Some(list) = list {
            beside.insert(n);
            let named: HashSet<(&LibraryId, &str)> = (list.0.iter())
                .filter(|one| !matches!(one.state, CopyState::Absent))
                .map(|one| (&one.library, one.name.as_str()))
                .collect();
            for w in wanted.iter_mut().filter(|w| w.first.is_none()) {
                let (What::Original { locator, .. }, Some(size)) = (&w.what, w.size) else {
                    continue;
                };
                let name = source.stores().copy_name(locator)?;
                if named.contains(&(&w.library, name.as_str())) && source.has_copy(&copies, &w.library, locator, size)? {
                    w.first = Some(n);
                }
            }
        }
        let Some(snapshot) = files_of(backup) else { continue };
        let in_restic = |w: &&Wanted| w.first.is_none() && !(w.is_original() && beside.contains(&n));
        let open: Vec<&Candidate> = wanted.iter().filter(in_restic).map(|w| &w.at).collect();
        if open.is_empty() {
            continue;
        }
        let held: HashMap<Candidate, u64> = source.held(&repo, snapshot, &open, stop).map_err(trouble)?;
        for w in wanted.iter_mut().filter(|w| w.first.is_none()) {
            if held.get(&w.at).is_some_and(|size| w.size.is_none_or(|s| s == *size)) {
                w.first = Some(n);
            }
        }
    }

    // What has a photo that is in no backup cannot come back whole.
    let hopeless: HashSet<(LibraryId, Locator)> = (wanted.iter())
        .filter(|w| w.first.is_none())
        .filter_map(|w| match &w.what {
            What::Original { locator, .. } => Some((w.library.clone(), locator.clone())),
            What::Sidecar { .. } => None,
        })
        .collect();
    for f in &mut forgotten {
        if let SidecarFile::Asset(sidecar) = &f.file {
            let gone = |b: &BlobEntry| hopeless.contains(&(f.library.clone(), b.locator.clone()));
            f.whole = !sidecar.blobs.iter().any(gone);
        }
    }
    for lib in &libraries {
        let without: HashSet<&str> = (lib.blobs.iter())
            .filter(|b| hopeless.contains(&(lib.id.clone(), b.locator.clone())))
            .map(|b| b.asset_id.as_str())
            .collect();
        let known: HashSet<&str> = lib.known().collect();
        for w in wanted.iter_mut().filter(|w| w.library == lib.id && w.first.is_none()) {
            if let What::Sidecar { asset_id, .. } = &w.what {
                w.remade = known.contains(asset_id.as_str()) && !without.contains(asset_id.as_str());
            }
        }
    }

    // Photos whose metadata is nowhere.
    let mut loose = Vec::new();
    for lib in &libraries {
        let mut known: HashSet<&str> = lib.blobs.iter().map(|b| b.content_hash.as_str()).collect();
        let mut named: HashSet<&str> = lib.blobs.iter().map(|b| b.locator.as_str()).collect();
        for f in forgotten.iter().filter(|f| f.library == lib.id) {
            if let SidecarFile::Asset(sidecar) = &f.file {
                known.extend(sidecar.blobs.iter().map(|b| b.content_hash.as_str()));
                named.extend(sidecar.blobs.iter().map(|b| b.locator.as_str()));
            }
        }
        let mut seen: HashSet<String> = HashSet::new();
        for locator in there[&lib.id].iter().filter(|l| !named.contains(l.as_str())) {
            if stop.load(Ordering::SeqCst) {
                return Err(stopped());
            }
            let orphan = match patiently(pause, stop, || examine(source.blobs(), &lib.id, locator.clone())) {
                Ok(orphan) => orphan,
                Err(e) if e.is_storage_away() => return Err(e),
                Err(_) if stop.load(Ordering::SeqCst) => return Err(stopped()),
                // Gone since it was listed, or unreadable: nothing to say of it here.
                Err(_) => continue,
            };
            let hash = orphan.hash.as_str();
            if orphan.media.is_none()
                || uploading[&lib.id].contains(&orphan.hash)
                || known.contains(hash)
                || lib.purged.contains(hash)
                || !seen.insert(hash.to_owned())
            {
                continue;
            }
            loose.push(Loose {
                library: lib.id.clone(),
                slug: lib.slug.clone(),
                at: source.original(&lib.id, locator)?,
                orphan,
            });
        }
    }
    Ok(Look {
        wanted,
        forgotten,
        loose,
        again,
        backups,
        beside,
        source,
        scratch,
        pause,
    })
}

impl Library {
    /// The ids the index knows, those of merged assets included.
    fn known(&self) -> impl Iterator<Item = &str> {
        (self.blobs.iter().map(|b| b.asset_id.as_str())).chain(self.aliases.iter().map(|(id, _)| id.as_str()))
    }
}

/// What the storage has of each library that has one: from its listing.
type Lengths = HashMap<LibraryId, HashMap<Locator, Option<u64>>>;

/// An original there should be.
struct Sought<'a> {
    library: &'a LibraryId,
    locator: &'a Locator,
    size: u64,
    hash: &'a ContentHash,
}

/// How originals are looked at.
struct Check<'a> {
    source: &'a PutBackSource,
    lengths: Lengths,
    full: bool,
    pause: Duration,
    stop: &'a AtomicBool,
}

impl Check<'_> {
    /// What is wrong with each, if anything. An error when the storage is away: nothing is missing
    /// because nobody could be asked. `looked` is called after each.
    fn all(&self, sought: &[Sought], looked: &(dyn Fn() + Sync)) -> Result<Vec<Option<&'static str>>> {
        let mut out = vec![None; sought.len()];
        let mut to_ask = Vec::new();
        for (n, one) in sought.iter().enumerate() {
            match self.lengths.get(one.library) {
                None => {
                    if self.stop.load(Ordering::SeqCst) {
                        return Err(stopped());
                    }
                    out[n] = self.one(one)?;
                    looked();
                }
                Some(listed) if !self.full && listed.get(one.locator) == Some(&Some(one.size)) => looked(),
                // A listing may be late: whether one is missing is known once it was asked for.
                Some(_) => to_ask.push(n),
            }
        }
        let desk = Desk::new(self.pause, vec![None; to_ask.len()]);
        let away = Mutex::new(None);
        let most = if self.full { READ_AT_ONCE } else { ASKED_AT_ONCE };
        std::thread::scope(|scope| {
            for _ in 0..most.min(to_ask.len()) {
                scope.spawn(|| {
                    while let Some(n) = desk.next() {
                        while !desk.is_over(true) {
                            if self.stop.load(Ordering::SeqCst) {
                                desk.lock().fatal.get_or_insert(stopped());
                                return;
                            }
                            match self.one(&sought[to_ask[n]]) {
                                Ok(wrong) => {
                                    desk.worked();
                                    desk.lock().got[n] = wrong;
                                    looked();
                                    break;
                                }
                                Err(e) if e.is_storage_away() => {
                                    *away.lock().unwrap() = Some(e);
                                    desk.failed();
                                    desk.wait(self.stop);
                                }
                                Err(e) => {
                                    desk.lock().fatal.get_or_insert(e);
                                }
                            }
                        }
                    }
                });
            }
        });
        let is_away = desk.lock().away;
        let found = desk.end()?;
        if let Some(e) = away.into_inner().unwrap().filter(|_| is_away) {
            return Err(e);
        }
        for (n, wrong) in to_ask.into_iter().zip(found) {
            out[n] = wrong;
        }
        Ok(out)
    }

    fn one(&self, one: &Sought) -> Result<Option<&'static str>> {
        wrong(self.source, one, self.full, self.stop)
    }
}

/// Asks again, a few times with a pause, when the storage does not answer.
fn patiently<T>(pause: Duration, stop: &AtomicBool, ask: impl Fn() -> Result<T>) -> Result<T> {
    let desk = Desk::new(pause, vec![()]);
    loop {
        match ask() {
            Err(e) if e.is_storage_away() => {
                desk.failed();
                if desk.is_over(true) {
                    return Err(e);
                }
                desk.wait(stop);
                if stop.load(Ordering::SeqCst) {
                    return Err(stopped());
                }
            }
            got => return got,
        }
    }
}

/// What is wrong with an original, if anything.
fn wrong(source: &PutBackSource, sought: &Sought, full: bool, stop: &AtomicBool) -> Result<Option<&'static str>> {
    let Sought {
        library: lib,
        locator,
        size,
        hash,
    } = *sought;
    let stat = match source.stat(lib, locator) {
        // Of a length no encrypted file has.
        Err(e) if e.is_damage() => {
            source.doubt(lib, locator)?;
            return Ok(Some("damaged"));
        }
        stat => stat?,
    };
    let wrong = match stat {
        None => Some("missing"),
        Some(stat) if stat.len != size => Some("damaged"),
        Some(_) if full => match source.hash(lib, locator, stop) {
            Ok(None) => return Err(stopped()),
            Ok(Some(found)) if found == *hash => None,
            Err(e @ StoreError::Unreachable(_)) => return Err(e.into()),
            // Read or not, these are not its bytes.
            Ok(Some(_)) | Err(_) => Some("damaged"),
        },
        Some(_) => None,
    };
    if wrong.is_some() {
        source.doubt(lib, locator)?;
    }
    Ok(wrong)
}

/// Finds, backup by backup, the sidecars neither the data directory nor the
/// index has.
struct Seeker<'a> {
    source: &'a PutBackSource,
    libraries: HashMap<&'a LibraryId, &'a Library>,
    keys: HashSet<(&'a LibraryId, &'a SidecarKey)>,
    /// Where the sidecars would be of originals the index does not know.
    loose: HashSet<(LibraryId, SidecarKey)>,
    read: Vec<Forgotten>,
    done: HashSet<(LibraryId, SidecarKey)>,
    /// In a backup's list, but not to be read from it.
    unread: BTreeMap<(LibraryId, SidecarKey), Candidate>,
}

impl<'a> Seeker<'a> {
    fn new(source: &'a PutBackSource, libraries: &'a [Library], there: &HashMap<LibraryId, Vec<Locator>>) -> Result<Self> {
        let mut keys = HashSet::new();
        let mut loose = HashSet::new();
        for lib in libraries {
            keys.extend(lib.blobs.iter().map(|b| (&lib.id, &b.sidecar_key)));
            keys.extend(lib.aliases.iter().map(|(_, key)| (&lib.id, key)));
            let named: HashSet<&Locator> = lib.blobs.iter().map(|b| &b.locator).collect();
            for locator in there[&lib.id].iter().filter(|l| !named.contains(l)) {
                loose.insert((lib.id.clone(), source.sidecar_key(&lib.id, locator)?));
            }
        }
        Ok(Seeker {
            source,
            libraries: libraries.iter().map(|l| (&l.id, l)).collect(),
            keys,
            loose,
            read: Vec::new(),
            done: HashSet::new(),
            unread: BTreeMap::new(),
        })
    }

    fn any_loose(&self) -> bool {
        self.loose.iter().any(|one| !self.done.contains(one))
    }

    /// Of a backup's sidecars those to be read.
    fn unknown(
        &self,
        listed: Vec<(LibraryId, SidecarKey, Candidate)>,
        only_loose: bool,
    ) -> Result<Vec<(LibraryId, SidecarKey, Candidate)>> {
        let mut out = Vec::new();
        for (id, key, at) in listed {
            if self.keys.contains(&(&id, &key)) {
                continue;
            }
            let one = (id, key);
            if self.done.contains(&one) || only_loose && !self.loose.contains(&one) || self.source.has_sidecar(&one.0, &one.1)? {
                continue;
            }
            out.push((one.0, one.1, at));
        }
        Ok(out)
    }

    fn read(&mut self, id: &LibraryId, key: &SidecarKey, at: &Candidate, bytes: Option<Vec<u8>>, from: usize) {
        let one = (id.clone(), key.clone());
        let Some((bytes, file)) = bytes.and_then(|b| SidecarFile::parse(&b).ok().map(|file| (b, file))) else {
            self.unread.entry(one).or_insert_with(|| at.clone());
            return;
        };
        self.unread.remove(&one);
        self.done.insert(one);
        self.read.push(Forgotten {
            library: id.clone(),
            slug: self.libraries[id].slug.clone(),
            key: key.clone(),
            at: at.clone(),
            bytes,
            file,
            from,
            whole: true,
        });
    }

    /// Those to put back, assets before stubs; how many photos are in the
    /// library again under another id; and what no backup gave readably.
    fn sorted_out(self) -> (Vec<Forgotten>, usize, Vec<Wanted>) {
        let mut again = 0;
        let mut ids: HashSet<(LibraryId, String)> = HashSet::new();
        let mut contents: HashSet<(LibraryId, String)> = HashSet::new();
        for (id, lib) in &self.libraries {
            ids.extend(lib.known().map(|asset| ((*id).clone(), asset.to_owned())));
            contents.extend(lib.blobs.iter().map(|b| ((*id).clone(), b.content_hash.to_string())));
        }
        let mut out = Vec::new();
        let mut stubs = Vec::new();
        for f in self.read {
            let SidecarFile::Asset(sidecar) = &f.file else {
                stubs.push(f);
                continue;
            };
            let hashes: Vec<(LibraryId, String)> = (sidecar.blobs.iter())
                .map(|b| (f.library.clone(), b.content_hash.to_string()))
                .collect();
            if hashes.iter().any(|(id, hash)| self.libraries[id].purged.contains(hash)) {
                continue;
            }
            let asset = (f.library.clone(), sidecar.asset_id.to_string());
            if ids.contains(&asset) || hashes.iter().any(|hash| contents.contains(hash)) {
                again += 1;
                continue;
            }
            ids.insert(asset);
            contents.extend(hashes);
            out.push(f);
        }
        // A merged asset's stub is worth something only beside what it names.
        out.extend(stubs.into_iter().filter(|f| match &f.file {
            SidecarFile::Stub(stub) => ids.contains(&(f.library.clone(), stub.merged_into.to_string())),
            SidecarFile::Asset(_) => false,
        }));
        let unread = (self.unread.into_iter())
            .map(|((library, key), at)| Wanted {
                slug: self.libraries[&library].slug.clone(),
                library,
                what: What::Sidecar {
                    key,
                    asset_id: String::new(),
                },
                size: None,
                at,
                wrong: "missing",
                first: None,
                remade: false,
                copy_is_wrong: false,
            })
            .collect();
        (out, again, unread)
    }
}

fn files_of(backup: &Listed) -> Option<&str> {
    part_of(backup, "files")
}

fn part_of<'a>(backup: &'a Listed, part: &str) -> Option<&'a str> {
    backup.parts.iter().find(|p| p.part == part).map(|p| p.snapshot.as_str())
}

/// Takes from `wanted` the files that come out together, and the room their originals need among
/// those that wait for the storage. None when there is no room for the first.
fn batch(source: &PutBackSource, wanted: &mut VecDeque<Wanted>) -> Result<Option<(Vec<Wanted>, Vec<Promised>)>> {
    let (mut out, mut room, mut bytes) = (Vec::new(), Vec::new(), 0u64);
    while let Some(w) = wanted.front() {
        let size = w.size.unwrap_or(0);
        if !out.is_empty() && (out.len() == BATCH_FILES || bytes.saturating_add(size) > BATCH_BYTES) {
            break;
        }
        if w.is_original() {
            let Some(promised) = source.stores().promise_last(&w.library, size)? else {
                break;
            };
            room.push(promised);
        }
        bytes = bytes.saturating_add(size);
        out.extend(wanted.pop_front());
    }
    Ok((!out.is_empty()).then_some((out, room)))
}

/// Until there is room again among the originals that wait for the storage.
struct Patience {
    pause: Duration,
    /// What waits, and since when it is the same.
    waits: Option<(Waits, Instant)>,
    away: Option<Instant>,
}

impl Patience {
    /// Waits a little. Says why it is given up.
    fn wait(&mut self, stores: &Stores) -> Result<Option<String>> {
        let (now, waits) = (Instant::now(), stores.waits()?);
        let still = match &self.waits {
            Some((before, since)) if *before == waits => *since,
            _ => now,
        };
        self.waits = Some((waits, still));
        let ill = stores.storage_ill().filter(|ill| !ill.at_times);
        self.away = ill.as_ref().map(|_| self.away.unwrap_or(now));
        if let (Some(ill), Some(since)) = (ill, self.away)
            && now - since >= self.pause * PAUSES_AWAY
        {
            return Ok(Some(format!(
                "no more originals may wait here for the storage, and it does not answer ({})",
                ill.why
            )));
        }
        if now - still >= self.pause * PAUSES_STILL {
            return Ok(Some(
                "no more originals may wait here for the storage, and none of them has moved for a while".into(),
            ));
        }
        stores.stir_mover();
        std::thread::sleep(LOOK_FOR_ROOM.min(self.pause));
        Ok(None)
    }
}

impl Look {
    /// What is missing or damaged.
    pub fn lost(&self) -> Vec<Lost> {
        let time = |n: usize| self.backups[n].time.clone();
        let wanted = self.wanted.iter().map(|w| Lost {
            library: w.slug.clone(),
            file: w.at.shown().to_owned(),
            wrong: w.wrong,
            backup: w.first.map(time),
            remade: (w.first.is_none() && w.remade).then_some("kept"),
        });
        let forgotten = self.forgotten.iter().map(|f| Lost {
            library: f.slug.clone(),
            file: f.at.shown().to_owned(),
            wrong: "missing",
            backup: f.whole.then(|| time(f.from)),
            remade: None,
        });
        let loose = self.loose.iter().map(|l| Lost {
            library: l.slug.clone(),
            file: l.at.shown().to_owned(),
            wrong: "unlisted",
            backup: None,
            remade: Some("bare"),
        });
        wanted.chain(forgotten).chain(loose).collect()
    }

    /// How many files a backup seems to have.
    pub fn held(&self) -> usize {
        let wanted = self.wanted.iter().filter(|w| w.first.is_some()).count();
        wanted + self.forgotten.iter().filter(|f| f.whole).count()
    }

    /// Photos whose old metadata is gone and that are in the library again,
    /// under another id: nothing to put back.
    pub fn again(&self) -> usize {
        self.again
    }

    /// Put back what the look found in a backup, and make the metadata again
    /// of photos that have it nowhere. Blocks; not on the writer thread.
    /// `Err`: the whole of it ended early, and what was put back until then
    /// stays. [`PutBack::ended`]: so it did, and this can be called again for
    /// the rest. `progress` is told files: dealt with, of how many.
    pub fn put_back(
        &mut self,
        target: &Target,
        writer: &Writer,
        progress: &(dyn Fn(u64, u64) + Sync),
        stop: &AtomicBool,
    ) -> Result<PutBack> {
        let mut report = PutBack::default();
        let left = |slug: &str, at: &Candidate, why: &str| Left {
            library: slug.to_owned(),
            file: at.shown().to_owned(),
            why: why.to_owned(),
        };
        let (held, none): (Vec<Wanted>, Vec<Wanted>) =
            std::mem::take(&mut self.wanted).into_iter().partition(|w| w.first.is_some());
        let (mut remade, none): (Vec<Wanted>, Vec<Wanted>) = none.into_iter().partition(|w| w.remade);
        // Originals first: a sidecar never names a file that is not there yet.
        let (originals, sidecars): (Vec<Wanted>, Vec<Wanted>) = held.into_iter().partition(Wanted::is_original);
        let whole = self.forgotten.iter().filter(|f| f.whole).count();
        let total = (originals.len() + sidecars.len() + remade.len() + whole + self.loose.len()) as u64;
        report.left.extend(none.iter().map(|w| left(&w.slug, &w.at, IN_NO_BACKUP)));
        let part = self.forgotten.iter().filter(|f| !f.whole);
        report
            .left
            .extend(part.map(|f| left(&f.slug, &f.at, "its photo is in no backup")));
        if total == 0 {
            return Ok(report);
        }
        let before = report.left.len() as u64;
        let tell = |report: &PutBack| progress((report.done + report.left.len() as u64 - before).min(total), total);
        let mut hand = Hand {
            look: self,
            target,
            writer,
            stop,
            tools: None,
            claim: None,
            failed: Vec::new(),
        };
        let open = hand.bring_back(originals, &mut report, &tell)?;
        // Given back at once: nothing below reads a copy.
        hand.claim = None;
        if report.ended.is_some() {
            // Those that went wrong are tried again with the rest.
            let failed = std::mem::take(&mut hand.failed);
            self.wanted = [open, failed, sidecars, remade, none].into_iter().flatten().collect();
            return Ok(report);
        }
        report.left.extend(open.iter().map(|w| left(&w.slug, &w.at, IN_NO_BACKUP)));
        // No backup had them readable; their photos still say most of it.
        remade.extend(hand.bring_back(sidecars, &mut report, &tell)?);
        let forgotten = std::mem::take(&mut self.forgotten).into_iter().filter(|f| f.whole);
        let loose = std::mem::take(&mut self.loose);
        for w in remade {
            if stop.load(Ordering::SeqCst) {
                return Err(stopped());
            }
            let What::Sidecar { key, asset_id } = w.what else { continue };
            let library = w.library;
            let photo = one(writer, {
                let (library, asset_id) = (library.clone(), asset_id.clone());
                move |inst| inst.photo_of(&library, &asset_id)
            })?;
            let read = photo.and_then(|at| {
                at.map_or(Ok(None), |at| {
                    let read = examine(self.source.blobs(), &library, at);
                    read.map(|photo| photo.media).map_err(|e| e.to_string())
                })
            });
            let made = match read {
                Ok(read) => one(writer, move |inst| inst.remake(&library, &key, &asset_id, read))?,
                Err(why) => Err(why),
            };
            match made {
                Ok(true) => report.done += 1,
                Ok(false) => {}
                Err(why) => report.left.push(left(&w.slug, &w.at, &why)),
            }
            tell(&report);
        }
        if !loose.is_empty() {
            let libraries: HashSet<LibraryId> = loose.iter().map(|l| l.library.clone()).collect();
            // A kill, or a failure, between a sidecar and its row: the index is built again.
            on_writer(writer, move |inst| {
                inst.changeable()?;
                libraries.iter().try_for_each(|lib| inst.mark_returning(lib))
            })?;
            let mut failed = false;
            for l in loose {
                if stop.load(Ordering::SeqCst) {
                    return Err(stopped());
                }
                match one(writer, move |inst| inst.adopt(&l.library, l.orphan))? {
                    Ok(Ok(_)) => {
                        report.done += 1;
                        report.bare += 1;
                    }
                    Ok(Err(why)) => report.left.push(left(&l.slug, &l.at, &why)),
                    Err(why) => {
                        failed = true;
                        report.left.push(left(&l.slug, &l.at, &why));
                    }
                }
                tell(&report);
            }
            if !failed {
                on_writer(writer, Instance::unmark_returning)?;
            }
        }
        let mut coming = HashSet::new();
        let mut forgotten = forgotten.peekable();
        while forgotten.peek().is_some() {
            if stop.load(Ordering::SeqCst) {
                return Err(stopped());
            }
            let batch: Vec<Forgotten> = forgotten.by_ref().take(BATCH_SIDECARS).collect();
            let (batch, put, now) = on_writer(writer, move |inst| {
                inst.changeable()?;
                let put = inst.put_forgotten(&batch, &mut coming)?;
                Ok((batch, put, coming))
            })?;
            coming = now;
            for (f, put) in batch.iter().zip(put) {
                match put {
                    Ok(true) => report.done += 1,
                    Ok(false) => {}
                    Err(why) => report.left.push(left(&f.slug, &f.at, &why)),
                }
            }
            tell(&report);
        }
        if !coming.is_empty() {
            failpoint::hit("backup.sidecars_returned");
            on_writer(writer, Instance::refresh_returned).map_err(|e| {
                rejected(format!(
                    "the files are put back, but the index could not be built again ({e}); the next look or start does it"
                ))
            })?;
        }
        progress(total, total);
        Ok(report)
    }
}

/// Brings files out of the backups and hands them to the writer.
struct Hand<'a> {
    look: &'a Look,
    target: &'a Target,
    writer: &'a Writer,
    stop: &'a AtomicBool,
    tools: Option<(Repo, Scratch)>,
    /// On the folder's copies of originals, from the first that is read to the last.
    claim: Option<Shared>,
    /// Those the writer could not put back.
    failed: Vec<Wanted>,
}

impl Hand<'_> {
    /// Puts back what the backups have of these, the newest first, and returns the others: those
    /// that no backup has right, and once `report` says that it ended, all that were not put back.
    fn bring_back(&mut self, mut open: Vec<Wanted>, report: &mut PutBack, tell: &dyn Fn(&PutBack)) -> Result<Vec<Wanted>> {
        let dir = &self.target.doc.dir;
        let trouble = |e| tool_error(dir, e);
        let look = self.look;
        let reads_copies = |w: &Wanted| w.is_original() && w.first.is_some_and(|n| look.beside.range(n..).next().is_some());
        if open.iter().any(reads_copies) {
            match self.target.claim.take(dir, "put-back")? {
                Ok(busy) => self.claim = Some(busy),
                Err(held) => {
                    report.ended = Some(super::held(dir, &held).to_string());
                    return Ok(open);
                }
            }
        }
        let copies = self.target.copies();
        for (n, backup) in look.backups.iter().enumerate() {
            if open.is_empty() {
                break;
            }
            let from_copies = open[0].is_original() && look.beside.contains(&n);
            let snapshot = files_of(backup).filter(|_| !from_copies);
            if snapshot.is_none() && !from_copies {
                continue;
            }
            let is_due = |w: &Wanted| w.first.is_some_and(|f| f <= n) && !(from_copies && w.copy_is_wrong);
            let (now, later): (Vec<Wanted>, Vec<Wanted>) = open.into_iter().partition(is_due);
            open = later;
            if now.is_empty() {
                continue;
            }
            if self.tools.is_none() {
                self.tools = Some((self.target.look_only()?, Scratch::new(&look.scratch)?));
            }
            let (repo, scratch) = self.tools.as_ref().expect("made above");
            let brought = !now[0].is_original() && now.len() > READ_WHOLE;
            if let Some(snapshot) = snapshot.filter(|_| brought) {
                let libraries: BTreeSet<&LibraryId> = now.iter().map(|w| &w.library).collect();
                let folders = libraries.into_iter().map(|id| look.source.all_sidecars(id));
                let folders: Vec<Candidate> = folders.collect::<std::result::Result<_, _>>()?;
                let names: Vec<&Candidate> = folders.iter().collect();
                bring(&look.source, repo, snapshot, &names, scratch, self.stop).map_err(trouble)?;
            }
            let mut now = VecDeque::from(now);
            let mut patience = Patience {
                pause: look.pause,
                waits: None,
                away: None,
            };
            while !now.is_empty() {
                if self.stop.load(Ordering::SeqCst) {
                    return Err(stopped());
                }
                let next = match self.claim_lost()? {
                    Some(why) => Err(why),
                    None => match batch(&look.source, &mut now)? {
                        Some(next) => Ok(next),
                        None => match patience.wait(look.source.stores())? {
                            Some(why) => Err(why),
                            None => continue,
                        },
                    },
                };
                // The room is kept until the writer has them: then they wait themselves.
                let (batch, _room) = match next {
                    Ok(next) => next,
                    Err(why) => {
                        report.ended = Some(why);
                        open.extend(now);
                        return Ok(open);
                    }
                };
                // There was room: whatever waits and ails from here on is counted anew.
                (patience.waits, patience.away) = (None, None);
                let mut came = match snapshot {
                    Some(snapshot) => fetch(&look.source, repo, snapshot, batch, scratch, brought, self.stop).map_err(trouble)?,
                    None => read_copies(&look.source, &copies, batch)?,
                };
                // A copy that could not be read says nothing when the folder has gone away, which is
                // an error here, or is no longer ours.
                if snapshot.is_none()
                    && came.iter().any(|(_, found)| found.is_none())
                    && let Some(why) = self.claim_lost()?
                {
                    report.ended = Some(why);
                    came.iter_mut().for_each(|(w, _)| w.copy_is_wrong = false);
                    open.extend(came.into_iter().map(|(w, _)| w).chain(now));
                    return Ok(open);
                }
                let mut right = Vec::new();
                for (w, found) in came {
                    match found {
                        Some(found) => right.push((w, found)),
                        // Not there, or not the right bytes: an older one may have it.
                        None => open.push(w),
                    }
                }
                for (w, put) in put(self.writer, right)? {
                    match put {
                        Ok(true) => report.done += 1,
                        Ok(false) => {}
                        Err(why) => {
                            report.left.push(Left {
                                library: w.slug.clone(),
                                file: w.at.shown().to_owned(),
                                why,
                            });
                            self.failed.push(w);
                        }
                    }
                }
                failpoint::hit("backup.put_back_batch");
                tell(report);
            }
        }
        Ok(open)
    }

    /// Why the folder's copies are not this one's any more. An error when the folder is away.
    fn claim_lost(&self) -> Result<Option<String>> {
        let dir = &self.target.doc.dir;
        Ok(match &self.claim {
            Some(claim) if !claim.busy().is_ours()? => Some(format!(
                "backup folder {dir}: this stood still for so long that another program took the originals there over"
            )),
            _ => None,
        })
    }
}

/// Stages a batch of originals from their copies beside restic's files.
fn read_copies(source: &PutBackSource, copies: &Copies, batch: Vec<Wanted>) -> Result<Came> {
    let read = batch.into_iter().map(|mut w| {
        let What::Original { locator, hash, .. } = &w.what else {
            unreachable!("only originals have copies")
        };
        let staged = source.staged_copy(copies, &w.library, locator, hash)?;
        w.copy_is_wrong = staged.is_none();
        Ok((w, staged.map(Found::Original)))
    });
    read.collect()
}

/// One file's work on the writer thread; what goes wrong with it is that file's.
fn one<T: Send + 'static>(
    writer: &Writer,
    work: impl FnOnce(&Instance) -> Result<T> + Send + 'static,
) -> Result<std::result::Result<T, String>> {
    on_writer(writer, move |inst| {
        inst.changeable()?;
        Ok(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| work(inst)))
            .unwrap_or_else(|_| Err(rejected("it could not be put back")))
            .map_err(|e| e.to_string()))
    })
}

/// Bring files out of a snapshot. One it cannot read is that file's trouble,
/// seen by its absence; a folder that is gone is everyone's.
fn bring(
    source: &PutBackSource,
    repo: &Repo,
    snapshot: &str,
    names: &[&Candidate],
    scratch: &Scratch,
    stop: &AtomicBool,
) -> std::result::Result<(), ToolError> {
    match source.fetch(repo, snapshot, names, scratch, stop) {
        Err(e) if !matches!(e, ToolError::Failed { .. }) || repo.id().is_err() => Err(e),
        _ => Ok(()),
    }
}

type Came = Vec<(Wanted, Option<Found>)>;

/// Bring a batch out, and keep what came out right.
fn fetch(
    source: &PutBackSource,
    repo: &Repo,
    snapshot: &str,
    batch: Vec<Wanted>,
    scratch: &Scratch,
    brought: bool,
    stop: &AtomicBool,
) -> std::result::Result<Came, ToolError> {
    if !brought {
        let names: Vec<&Candidate> = batch.iter().map(|w| &w.at).collect();
        bring(source, repo, snapshot, &names, scratch, stop)?;
    }
    let trouble = |e: fotela_store::StoreError| ToolError::Failed {
        what: "restore",
        message: e.to_string(),
    };
    batch
        .into_iter()
        .map(|w| {
            let found = match &w.what {
                What::Original { hash, .. } => source
                    .staged(&w.library, &w.at, scratch)
                    .map_err(trouble)?
                    .filter(|staged| staged.content_hash() == hash)
                    .map(Found::Original),
                What::Sidecar { asset_id, .. } => source
                    .read(&w.library, &w.at, scratch)
                    .map_err(trouble)?
                    .filter(|bytes| SidecarFile::parse(bytes).is_ok_and(|f| f.asset_id().as_str() == asset_id))
                    .map(Found::Sidecar),
            };
            Ok((w, found))
        })
        .collect()
}

type Outcome = std::result::Result<bool, String>;

/// One writer job for a batch. Whatever goes wrong with a file is that
/// file's; nothing here stops the writer.
fn put(writer: &Writer, batch: Vec<(Wanted, Found)>) -> Result<Vec<(Wanted, Outcome)>> {
    if batch.is_empty() {
        return Ok(Vec::new());
    }
    writer.run(move |inst| {
        inst.changeable()?;
        Ok(batch
            .into_iter()
            .map(|(w, found)| {
                let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| inst.put_one(&w, found)))
                    .unwrap_or_else(|_| Err(Error::Rejected("it could not be put back".into())))
                    .map_err(|e| e.to_string());
                (w, done)
            })
            .collect())
    })
}

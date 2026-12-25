//! The import pipeline (design doc §6.2).
//!
//! Per batch, in this order and no other:
//!
//! 1. stage every file (hashing as it is copied), sniff and extract — in parallel;
//! 2. drop what the library already has; heal blobs that went missing;
//! 3. flush the staged contents;
//! 4. rename into place, flush the directories;
//! 5. write the sidecars — **the commit point**;
//! 6. one index transaction.
//!
//! A crash anywhere leaves either nothing, or complete originals without a
//! sidecar (picked up when the import is run again), or sidecars the index
//! has not seen (picked up at the next start).

use crate::instance::IMPORTING;
use crate::rebuild::read_sidecar;
use crate::{Error, Instance, Result, failpoint, io_err};
use fotela_index as index;
use fotela_media::{Class, Kind, LIVE_VIDEO_MAX_MS, Sniff};
use fotela_protocol::sidecar::{SIDECAR_VERSION, role};
use fotela_protocol::{
    AssetId, BlobEntry, ContentHash, EXTRACTOR_VERSION, Exif, LibraryDoc, LibraryId, Locator, Op, Sidecar, SidecarFile,
    SidecarKey, Source,
};
use fotela_store::{DocScope, NameHint, Staged, Stores, UploadArea, UploadId, UploadState};
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Skipped {
    pub path: String,
    pub reason: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize)]
pub struct ImportReport {
    /// Files looked at.
    pub scanned: u64,
    /// New assets created.
    pub assets: u64,
    /// New blobs stored (a Live Photo is one asset, two blobs).
    pub blobs: u64,
    pub bytes: u64,
    /// Files whose content the library already had.
    pub duplicates: u64,
    /// Blobs that had gone missing or been damaged and were put back.
    pub healed: u64,
    /// Assets that were in the trash and came out of it, because a file with
    /// their content was imported.
    pub restored: u64,
    /// Files that are not photos or videos, or not supported yet.
    pub skipped: Vec<Skipped>,
    /// Files that could not be read.
    pub failed: Vec<Skipped>,
}

/// What became of one file handed to [`Instance::import_units`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileOutcome {
    /// Its content is new to the library and is now part of an asset.
    Imported,
    /// The library already had its content (a blob put back counts as this).
    Duplicate,
    /// Not a photo or video, or not supported yet; with why.
    Skipped(String),
    /// It could not be read; with why.
    Failed(String),
}

/// One file handed to [`Instance::import_units`], after the import.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnitFile {
    pub path: PathBuf,
    pub outcome: FileOutcome,
    /// The hash of what was read; known for `Imported` and `Duplicate`.
    pub content_hash: Option<ContentHash>,
    /// The asset that holds this content; known for `Imported` and `Duplicate`.
    pub asset_id: Option<String>,
    /// That asset was in the trash, and this import took it out.
    pub restored: bool,
}

/// Why [`Instance::import_units`] skips a file whose content was purged.
pub const PURGED: &str = "this content was purged; delete the file by hand if it should be gone";

/// Why an upload fails whose bytes do not match the hash its client stated.
pub(crate) const HASH_MISMATCH: &str = "the bytes do not match the stated content hash";

/// A file whose bytes are in the library's staging folder already, for
/// [`Instance::import_staged`].
#[derive(Debug)]
pub struct StagedFile {
    /// The name it had where it comes from.
    pub name: String,
    pub staged: Staged,
}

/// Where a file to import comes from.
pub(crate) enum ImportSource {
    /// A file outside the data directory: copied into staging.
    Path(PathBuf),
    /// A complete upload, already in the library's staging folder: used where
    /// it is, without a copy. Its content hash is written into its state
    /// before anything is committed, so that a crash after the commit can be
    /// resolved (`Instance::adopt_upload`).
    Upload {
        id: UploadId,
        state: Box<UploadState>,
        area: UploadArea,
    },
    /// Staged by an importer beside the writer: used where it is. Taken out
    /// by the one worker that prepares it.
    Staged { name: String, staged: Mutex<Option<Staged>> },
}

impl ImportSource {
    /// How the file is named in reports and outcomes.
    fn path(&self) -> PathBuf {
        match self {
            ImportSource::Path(path) => path.clone(),
            ImportSource::Upload { state, .. } => PathBuf::from(&state.name),
            ImportSource::Staged { name, .. } => PathBuf::from(name),
        }
    }

    fn original_name(&self) -> Option<String> {
        match self {
            ImportSource::Path(path) => file_name(path),
            ImportSource::Upload { state, .. } => Some(state.name.clone()),
            ImportSource::Staged { name, .. } => Some(name.clone()),
        }
    }
}

/// A source file after stage one.
struct Prepared {
    path: PathBuf,
    original_name: Option<String>,
    outcome: Outcome,
}

enum Outcome {
    Ready { staged: Staged, kind: Kind, exif: Box<Exif> },
    Skipped(String),
    Failed(String),
}

/// A blob that will be written.
struct NewBlob {
    staged: Staged,
    kind: Kind,
    exif: Exif,
    original_name: Option<String>,
}

/// An asset that will be created: a primary blob and, for a Live Photo, its
/// video.
struct NewAsset {
    primary: NewBlob,
    live_video: Option<NewBlob>,
}

struct Written {
    role: &'static str,
    hash: ContentHash,
    size: u64,
    kind: Kind,
    locator: Locator,
    original_name: Option<String>,
}

fn file_name(path: &Path) -> Option<String> {
    path.file_name().and_then(|n| n.to_str()).map(str::to_owned)
}

/// Files to import below `root`, grouped into units: files in one directory
/// that share a stem (`IMG_1234.HEIC` + `IMG_1234.MOV`) stay together so they
/// can be considered for pairing.
fn collect(root: &Path, skipped: &mut Vec<Skipped>) -> Result<Vec<Vec<(PathBuf, u64)>>> {
    let meta = std::fs::metadata(root).map_err(io_err(root))?;
    if meta.is_file() {
        return Ok(vec![vec![(root.to_owned(), meta.len())]]);
    }
    let mut units: BTreeMap<(PathBuf, String), Vec<(PathBuf, u64)>> = BTreeMap::new();
    let hidden = |e: &walkdir::DirEntry| e.depth() > 0 && e.file_name().to_str().is_some_and(|n| n.starts_with('.'));
    for entry in walkdir::WalkDir::new(root)
        .sort_by_file_name()
        .into_iter()
        .filter_entry(|e| !hidden(e))
    {
        let entry = match entry {
            Ok(e) => e,
            Err(e) => {
                let path = e.path().map(|p| p.display().to_string()).unwrap_or_default();
                skipped.push(Skipped {
                    path,
                    reason: format!("cannot be read: {e}"),
                });
                continue;
            }
        };
        // Symbolic links are not followed: the library holds files, not
        // pointers to somewhere else.
        if !entry.file_type().is_file() {
            continue;
        }
        let path = entry.path().to_owned();
        let len = entry.metadata().map(|m| m.len()).unwrap_or(0);
        let dir = path.parent().unwrap_or(root).to_owned();
        let stem = path
            .file_stem()
            .map(|s| s.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        units.entry((dir, stem)).or_default().push((path, len));
    }
    Ok(units.into_values().collect())
}

impl Instance {
    /// Import a file, or every file below a directory, into a library.
    /// Running the same import again changes nothing.
    pub fn import(&self, slug: &str, source: &Path) -> Result<ImportReport> {
        self.changeable()?;
        let lib = self.library(slug)?.clone();
        if !self.blobs().capabilities(&lib.library_id).writable {
            return Err(Error::Rejected(format!(
                "library {slug} is an external library: its files stay where they are; index them with `fotela scan --library {slug}`"
            )));
        }
        let source = std::fs::canonicalize(source).map_err(io_err(source))?;
        let data_dir = std::fs::canonicalize(&self.root).map_err(io_err(&self.root))?;
        if source.starts_with(&data_dir) || data_dir.starts_with(&source) {
            return Err(Error::Rejected(
                "the import source and the data directory must not contain one another".into(),
            ));
        }

        let mut report = ImportReport::default();
        let units = collect(&source, &mut report.failed)?
            .into_iter()
            .map(|unit| unit.into_iter().map(|(p, len)| (ImportSource::Path(p), len)).collect())
            .collect();

        self.import_all(&lib, units, &mut report, None, "dir", Some("import"))?;
        Ok(report)
    }

    /// Import exactly these files, through the same batches as [`Instance::import`].
    /// The files of one inner list are one unit: they are considered together
    /// for pairing a picture with its video. One [`UnitFile`] comes back per
    /// path, in the order given. What is in the trash stays there.
    pub fn import_units(&self, lib: &LibraryId, units: Vec<Vec<PathBuf>>) -> Result<Vec<UnitFile>> {
        self.import_chosen(lib, units, None)
    }

    /// Like [`Instance::import_units`]; with an actor, an asset in the trash
    /// whose content is among the files is restored in that actor's name.
    pub(crate) fn import_chosen(
        &self,
        lib: &LibraryId,
        units: Vec<Vec<PathBuf>>,
        restore_as: Option<&'static str>,
    ) -> Result<Vec<UnitFile>> {
        let lib = self.library_to_import_into(lib)?;
        let units: Vec<Vec<(ImportSource, u64)>> = units
            .into_iter()
            .filter(|unit| !unit.is_empty())
            .map(|unit| {
                unit.into_iter()
                    .map(|path| {
                        let len = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
                        (ImportSource::Path(path), len)
                    })
                    .collect()
            })
            .collect();
        let mut files = Vec::new();
        if !units.is_empty() {
            self.import_all(&lib, units, &mut ImportReport::default(), Some(&mut files), "dir", restore_as)?;
        }
        Ok(files)
    }

    /// The library with this id, unless nothing can be imported into it.
    fn library_to_import_into(&self, lib: &LibraryId) -> Result<LibraryDoc> {
        self.changeable()?;
        let lib = self
            .libraries()
            .iter()
            .find(|l| &l.library_id == lib)
            .ok_or_else(|| Error::Rejected(format!("no library with the id {lib}")))?
            .clone();
        if !self.blobs().capabilities(&lib.library_id).writable {
            return Err(Error::Rejected(format!(
                "library {} is an external library: its files stay where they are",
                lib.slug
            )));
        }
        Ok(lib)
    }

    /// Import files an importer staged beside the writer (`UploadArea::stage`),
    /// through the same batches and with the same answers as
    /// [`Instance::import_units`]: purged content is skipped, and what is in
    /// the trash stays there. The `path` of an answer is the file's name. A
    /// file that is not imported is gone from staging afterwards.
    pub fn import_staged(&self, lib: &LibraryId, units: Vec<Vec<StagedFile>>) -> Result<Vec<UnitFile>> {
        let lib = self.library_to_import_into(lib)?;
        let units: Vec<Vec<(ImportSource, u64)>> = units
            .into_iter()
            .filter(|unit| !unit.is_empty())
            .map(|unit| {
                unit.into_iter()
                    .map(|StagedFile { name, staged }| {
                        let len = staged.len();
                        let staged = Mutex::new(Some(staged));
                        (ImportSource::Staged { name, staged }, len)
                    })
                    .collect()
            })
            .collect();
        let mut files = Vec::new();
        if !units.is_empty() {
            self.import_all(&lib, units, &mut ImportReport::default(), Some(&mut files), "dir", None)?;
        }
        Ok(files)
    }

    /// Import complete uploads of an internal library, through the same
    /// batches. One [`UnitFile`] per upload, in the order given; its `path`
    /// is the upload's name. The caller removes the uploads' state files.
    /// With `restore`, an asset in the trash whose content is among the files is
    /// restored in the uploader's name; a guest's upload never restores.
    pub(crate) fn import_sources(
        &self,
        lib: &LibraryDoc,
        units: Vec<Vec<(ImportSource, u64)>>,
        restore: bool,
    ) -> Result<Vec<UnitFile>> {
        let mut files = Vec::new();
        if !units.is_empty() {
            self.import_all(
                lib,
                units,
                &mut ImportReport::default(),
                Some(&mut files),
                "upload",
                restore.then_some("upload"),
            )?;
        }
        Ok(files)
    }

    /// Batch by batch, under the import-in-progress marker.
    fn import_all(
        &self,
        lib: &LibraryDoc,
        units: Vec<Vec<(ImportSource, u64)>>,
        report: &mut ImportReport,
        mut files: Option<&mut Vec<UnitFile>>,
        sources_kind: &'static str,
        restore_as: Option<&'static str>,
    ) -> Result<()> {
        let scope = DocScope::Library(lib.library_id.clone());
        self.meta()
            .put_doc(&scope, IMPORTING, self.env.clock.now().to_string().as_bytes())?;

        let tuning = &self.env.tuning;
        let mut batch: Vec<Vec<(ImportSource, u64)>> = Vec::new();
        let (mut count, mut bytes) = (0usize, 0u64);
        for unit in units {
            count += unit.len();
            bytes += unit.iter().map(|(_, len)| len).sum::<u64>();
            batch.push(unit);
            if count >= tuning.batch_files || bytes >= tuning.batch_bytes {
                self.import_batch(
                    lib,
                    std::mem::take(&mut batch),
                    report,
                    files.as_deref_mut(),
                    sources_kind,
                    restore_as,
                )?;
                (count, bytes) = (0, 0);
            }
        }
        if !batch.is_empty() {
            self.import_batch(lib, batch, report, files, sources_kind, restore_as)?;
        }

        self.meta().delete_doc(&scope, IMPORTING)?;
        Ok(())
    }

    fn prepare_all(&self, lib: &LibraryDoc, paths: &[ImportSource]) -> Vec<Prepared> {
        let slots: Vec<Mutex<Option<Prepared>>> = paths.iter().map(|_| Mutex::new(None)).collect();
        let next = AtomicUsize::new(0);
        let workers = self.env.tuning.workers.clamp(1, paths.len().max(1));
        // `Instance` holds a database connection and is not `Sync`; the
        // workers only need the store, which is.
        let store = self.stores();
        std::thread::scope(|scope| {
            for _ in 0..workers {
                scope.spawn(|| {
                    loop {
                        let i = next.fetch_add(1, Ordering::Relaxed);
                        let Some(path) = paths.get(i) else { break };
                        *slots[i].lock().unwrap() = Some(prepare_with(store, lib, path));
                    }
                });
            }
        });
        slots
            .into_iter()
            .map(|s| s.into_inner().unwrap().expect("every slot is filled"))
            .collect()
    }

    fn import_batch(
        &self,
        lib: &LibraryDoc,
        units: Vec<Vec<(ImportSource, u64)>>,
        report: &mut ImportReport,
        files: Option<&mut Vec<UnitFile>>,
        sources_kind: &'static str,
        restore_as: Option<&'static str>,
    ) -> Result<()> {
        let id = &lib.library_id;
        let conn = self.index().conn();
        let sizes: Vec<usize> = units.iter().map(Vec::len).collect();
        let sources: Vec<ImportSource> = units.into_iter().flatten().map(|(s, _)| s).collect();
        report.scanned += sources.len() as u64;
        let mut prepared = self.prepare_all(lib, &sources).into_iter();
        drop(sources);
        failpoint::hit("import.staged");

        // ---- decide what is new -------------------------------------------
        let per_file = files.is_some();
        let mut seen_in_batch: HashSet<ContentHash> = HashSet::new();
        let mut to_heal: Vec<(Staged, Locator)> = Vec::new();
        let mut assets: Vec<NewAsset> = Vec::new();
        // Assets that already have content of this batch: some may be in the trash.
        let mut known: Vec<String> = Vec::new();
        // What became of each file, in the order of `paths`.
        let mut told: Vec<UnitFile> = Vec::new();
        let mut tell = |path: &Path, outcome: FileOutcome, hash: Option<ContentHash>, asset: Option<String>| {
            told.push(UnitFile {
                path: path.to_owned(),
                outcome,
                content_hash: hash,
                asset_id: asset,
                restored: false,
            })
        };
        for size in sizes {
            let mut fresh: Vec<NewBlob> = Vec::new();
            for _ in 0..size {
                let Prepared {
                    path,
                    original_name,
                    outcome,
                } = prepared.next().expect("one result per path");
                let shown = path.display().to_string();
                match outcome {
                    Outcome::Skipped(reason) => {
                        tell(&path, FileOutcome::Skipped(reason.clone()), None, None);
                        report.skipped.push(Skipped { path: shown, reason })
                    }
                    Outcome::Failed(reason) => {
                        tell(&path, FileOutcome::Failed(reason.clone()), None, None);
                        report.failed.push(Skipped { path: shown, reason })
                    }
                    Outcome::Ready { staged, kind, exif } => {
                        let hash = staged.content_hash().clone();
                        // The index does not know the earlier files of this
                        // very batch yet, hence the second set.
                        // Importing chosen files is what the watcher does,
                        // with nobody asking: like a scan, it must not bring
                        // back what a person purged. `fotela import`, a
                        // deliberate act, still may (§6.5).
                        if per_file && index::is_purged(conn, id, &hash)? {
                            tell(&path, FileOutcome::Skipped(PURGED.into()), None, None);
                            continue;
                        }
                        if !seen_in_batch.insert(hash.clone()) {
                            // Its asset is known once the batch's sidecars are.
                            tell(&path, FileOutcome::Duplicate, Some(hash), None);
                            report.duplicates += 1;
                            continue;
                        }
                        match index::find_blob(conn, id, &hash)? {
                            Some(row) => {
                                known.push(row.asset_id.clone());
                                tell(&path, FileOutcome::Duplicate, Some(hash.clone()), Some(row.asset_id.clone()));
                                let intact = match self.blobs().stat(id, &row.locator) {
                                    // Of a length no encrypted file has.
                                    Err(e) if e.is_damage() => false,
                                    stat => stat?.is_some_and(|s| s.len == row.size),
                                };
                                if intact {
                                    report.duplicates += 1;
                                } else {
                                    to_heal.push((staged, row.locator));
                                }
                            }
                            None => {
                                tell(&path, FileOutcome::Imported, Some(hash.clone()), None);
                                fresh.push(NewBlob {
                                    staged,
                                    kind,
                                    exif: *exif,
                                    original_name,
                                })
                            }
                        }
                    }
                }
            }
            assets.extend(pair(fresh));
        }

        // ---- contents to stable storage, then names ------------------------
        let staged: Vec<&Staged> = assets
            .iter()
            .flat_map(|a| std::iter::once(&a.primary.staged).chain(a.live_video.as_ref().map(|v| &v.staged)))
            .chain(to_heal.iter().map(|(s, _)| s))
            .collect();
        self.blobs().sync_staged(&staged)?;
        failpoint::hit("import.synced");

        for (staged, locator) in to_heal {
            self.blobs().restore(id, staged, &locator)?;
            report.healed += 1;
        }

        let mut written: Vec<(Vec<Written>, Exif)> = Vec::new();
        for asset in assets {
            let mut blobs = Vec::new();
            let NewBlob {
                staged,
                kind,
                exif,
                original_name,
            } = asset.primary;
            let (hash, size) = (staged.content_hash().clone(), staged.len());
            let hint = NameHint {
                captured: exif.captured_local,
                ext: kind.ext,
                stem_of: None,
                purged: index::times_purged(conn, id, &hash)?,
            };
            let primary = self.blobs().commit(id, staged, &hint)?;
            failpoint::hit("import.committed_one");
            if let Some(video) = asset.live_video {
                let (vhash, vsize) = (video.staged.content_hash().clone(), video.staged.len());
                let hint = NameHint {
                    captured: None,
                    ext: video.kind.ext,
                    stem_of: Some(primary.locator.clone()),
                    purged: index::times_purged(conn, id, &vhash)?,
                };
                let committed = self.blobs().commit(id, video.staged, &hint)?;
                failpoint::hit("import.committed_one");
                blobs.push(Written {
                    role: role::LIVE_VIDEO,
                    hash: vhash,
                    size: vsize,
                    kind: video.kind,
                    locator: committed.locator,
                    original_name: video.original_name,
                });
            }
            blobs.insert(
                0,
                Written {
                    role: role::PRIMARY,
                    hash,
                    size,
                    kind,
                    locator: primary.locator,
                    original_name,
                },
            );
            written.push((blobs, exif));
        }
        self.blobs().sync_dirs(id)?;
        failpoint::hit("import.committed");

        // ---- sidecars: the commit point -------------------------------------
        let mut sidecars: Vec<(SidecarKey, SidecarFile)> = Vec::new();
        for (blobs, exif) in written {
            let asset_id = AssetId::from_u128(self.env.new_id());
            let key = self.meta().sidecar_key(id, &blobs[0].locator, &asset_id)?;
            // The index had no row for this content, yet a sidecar may sit at
            // its key: an index restored from an older copy, say. That
            // sidecar is the truth; replacing it would change the asset's id
            // and orphan every album and tag that refers to it.
            if let Some(Ok(file @ SidecarFile::Asset(_))) = read_sidecar(self.meta(), id, &key)? {
                report.duplicates += blobs.len() as u64;
                // The files were new to the index, not to the library.
                let existing_id = match &file {
                    SidecarFile::Asset(sidecar) => sidecar.asset_id.to_string(),
                    _ => unreachable!("matched as an asset"),
                };
                for told in told.iter_mut() {
                    if blobs.iter().any(|b| Some(&b.hash) == told.content_hash.as_ref()) {
                        told.outcome = FileOutcome::Duplicate;
                        told.asset_id = Some(existing_id.clone());
                    }
                }
                sidecars.push((key, file));
                continue;
            }
            let now = self.env.clock.now();
            for told in told.iter_mut() {
                if told.asset_id.is_none() && blobs.iter().any(|b| Some(&b.hash) == told.content_hash.as_ref()) {
                    told.asset_id = Some(asset_id.to_string());
                }
            }
            report.assets += 1;
            report.blobs += blobs.len() as u64;
            report.bytes += blobs.iter().map(|b| b.size).sum::<u64>();
            let sidecar = Sidecar {
                v: SIDECAR_VERSION,
                asset_id,
                imported_at: now,
                extractor: EXTRACTOR_VERSION,
                blobs: blobs
                    .into_iter()
                    .map(|b| BlobEntry {
                        role: b.role.to_owned(),
                        content_hash: b.hash,
                        size: b.size,
                        mime: b.kind.mime.to_owned(),
                        locator: b.locator,
                        original_name: b.original_name,
                    })
                    .collect(),
                exif,
                sources: vec![Source {
                    kind: sources_kind.into(),
                    at: now,
                }],
                extra: Default::default(),
            };
            self.meta().put_sidecar(id, &key, &sidecar.to_bytes())?;
            failpoint::hit("import.sidecar_one");
            sidecars.push((key, SidecarFile::Asset(Box::new(sidecar))));
        }
        failpoint::hit("import.sidecars");

        // ---- index ---------------------------------------------------------
        self.index().tx(|conn| -> Result<()> {
            for (key, file) in &sidecars {
                index::put_sidecar(conn, id, key, file)?;
            }
            Ok(())
        })?;

        // ---- out of the trash -----------------------------------------------
        // Last: a crash before this leaves the asset in the trash, and
        // importing again restores it.
        if let Some(actor) = restore_as {
            let trashed = index::trashed_among(conn, id, &known)?;
            if !trashed.is_empty() {
                let op = Op::AssetRestore { assets: trashed.clone() };
                self.submit(lib.slug.as_str(), op, None, actor)?;
                report.restored += trashed.len() as u64;
                for told in told.iter_mut() {
                    told.restored = told.asset_id.as_ref().is_some_and(|a| trashed.contains(a));
                }
            }
        }
        if let Some(files) = files {
            files.append(&mut told);
        }
        Ok(())
    }
}

/// Stage one: copy into staging while hashing, then look at the copy.
/// Looking at the staged copy rather than the source means the facts
/// extracted are facts about the bytes that were hashed.
fn prepare_with(store: &Stores, lib: &LibraryDoc, source: &ImportSource) -> Prepared {
    let blobs: &dyn fotela_store::BlobStore = store;
    let outcome = (|| {
        let staged = match source {
            ImportSource::Path(path) => {
                let mut file = match std::fs::File::open(path) {
                    Ok(f) => f,
                    Err(e) => return Outcome::Failed(format!("cannot be opened: {e}")),
                };
                match blobs.stage(&lib.library_id, &mut file) {
                    Ok(s) => s,
                    Err(e) => return Outcome::Failed(format!("cannot be copied: {e}")),
                }
            }
            ImportSource::Upload { id, state, area } => {
                let staged = match store.stage_upload(&lib.library_id, id) {
                    Ok(s) => s,
                    Err(e) => return Outcome::Failed(format!("cannot be read: {e}")),
                };
                if state.stated_hash.as_ref().is_some_and(|h| h != staged.content_hash()) {
                    // Dropping `staged` removes the bytes.
                    return Outcome::Failed(HASH_MISMATCH.into());
                }
                // The hash goes into the state before the bytes can move.
                let mut state = (**state).clone();
                state.hash = Some(staged.content_hash().clone());
                if let Err(e) = area.put_state(&lib.library_id, id, &state) {
                    // Keep the bytes: without the hash recorded, they must not move yet.
                    std::mem::forget(staged);
                    return Outcome::Failed(format!("its state cannot be written: {e}"));
                }
                staged
            }
            ImportSource::Staged { staged, .. } => staged
                .lock()
                .expect("no worker panics holding it")
                .take()
                .expect("a source is prepared once"),
        };
        if staged.is_empty() {
            return Outcome::Skipped("empty file".into());
        }
        // An upload that cannot be read back keeps its bytes: dropping `staged`
        // would delete them while its state stays, and a retry or the sweep
        // could not recover them.
        let keep_upload = |staged: Staged| {
            if matches!(source, ImportSource::Upload { .. }) {
                std::mem::forget(staged);
            }
        };
        let mut reader = match blobs.open_staged(&staged) {
            Ok(r) => r,
            Err(e) => {
                keep_upload(staged);
                return Outcome::Failed(e.to_string());
            }
        };
        match fotela_media::sniff(&mut reader) {
            Ok(Sniff::Supported(kind)) => {
                let exif = Box::new(fotela_media::extract(&mut reader, &kind));
                Outcome::Ready { staged, kind, exif }
            }
            Ok(Sniff::Deferred(what)) => Outcome::Skipped(format!("{what}: not supported yet")),
            Ok(Sniff::Unknown) => Outcome::Skipped("not a photo or video".into()),
            Err(e) => {
                drop(reader);
                keep_upload(staged);
                Outcome::Failed(format!("cannot be read back: {e}"))
            }
        }
    })();
    Prepared {
        path: source.path(),
        original_name: source.original_name(),
        outcome,
    }
}

/// P0 pairing rule: within one unit (same directory, same file stem), exactly
/// one still image and exactly one short video make a Live Photo. Anything
/// else stays separate. Pairing by Apple's content identifier comes in P1.
fn pair(mut fresh: Vec<NewBlob>) -> Vec<NewAsset> {
    let is_live_video = |b: &NewBlob| b.kind.class == Class::Video && b.exif.duration_ms.is_some_and(|d| d <= LIVE_VIDEO_MAX_MS);
    let images = fresh.iter().filter(|b| b.kind.class == Class::Image).count();
    let videos = fresh.iter().filter(|b| b.kind.class == Class::Video).count();
    if fresh.len() == 2 && images == 1 && videos == 1 && fresh.iter().any(is_live_video) {
        let video_at = fresh.iter().position(|b| b.kind.class == Class::Video).expect("one video");
        let video = fresh.remove(video_at);
        let primary = fresh.remove(0);
        return vec![NewAsset {
            primary,
            live_video: Some(video),
        }];
    }
    fresh
        .into_iter()
        .map(|primary| NewAsset {
            primary,
            live_video: None,
        })
        .collect()
}
